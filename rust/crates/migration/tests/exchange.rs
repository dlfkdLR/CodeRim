use coderim_domain::{
    Usage,
    periods::{Bounds, WeekStart},
};
use coderim_ingest::{Platform, Source};
use coderim_migration::{
    ACTIVE, Error, Input,
    exchange::{self, Selection, Step},
};
use coderim_storage::{Collector, DirectoryLock, Store};
use jiff::tz::TimeZone;
use rusqlite::Connection;
use std::{fs, sync::Arc};

const NOW: i64 = 1_768_478_400_000;
fn bounds() -> Bounds {
    Bounds::at(NOW, TimeZone::UTC, WeekStart::Monday).unwrap()
}

struct Sample {
    dir: tempfile::TempDir,
    lock: Arc<DirectoryLock>,
    inputs: Vec<Input>,
}
impl Sample {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("preview");
        fs::create_dir_all(root.join(ACTIVE)).unwrap();
        for (name, sql) in [
            (
                "CodexMeter.sqlite",
                include_str!("../../../compat/baseline/macos/codex.sql"),
            ),
            (
                "Claude.sqlite",
                include_str!("../../../compat/baseline/macos/claude.sql"),
            ),
        ] {
            let db = Connection::open(dir.path().join(name)).unwrap();
            db.execute_batch(include_str!("../../../compat/baseline/macos/schema.sql"))
                .unwrap();
            db.execute_batch(sql).unwrap();
        }
        let inputs = Input::from_directory(dir.path()).unwrap();
        let lock = Arc::new(DirectoryLock::acquire(&root).unwrap());
        let sample = Self { dir, lock, inputs };
        sample.import("A", 432);
        sample
    }
    fn db(&self) -> Store {
        Store::open(
            &self.lock.root().join("records/codex.sqlite"),
            Source::Codex,
        )
        .unwrap()
    }
    fn import(&self, id: &str, tokens: i64) {
        let file = self.dir.path().join(format!("{id}.jsonl"));
        let usage =
            serde_json::json!({"input_tokens":tokens,"output_tokens":0,"cached_input_tokens":0});
        let m = serde_json::json!({"type":"session_meta","payload":{"id":id,"model":"gpt-5.5"}});
        let t = serde_json::json!({"type":"event_msg","timestamp":"2026-01-15T11:40:00Z","payload":{"type":"token_count","info":{"total_token_usage":usage,"last_token_usage":usage}}});
        fs::write(&file, format!("{m}\n{t}\n")).unwrap();
        let mut loader = Collector::new(&[22; 32]);
        loader.platform = Platform::Mac;
        loader.collect(&mut self.db(), &file, NOW).unwrap();
    }
    fn total(&self) -> i64 {
        self.db().summary(bounds()).unwrap().totals[3].total()
    }
    fn preview(&self) -> exchange::Review {
        exchange::prepare(&self.inputs, self.lock.clone(), bounds(), u64::MAX, |_| {
            Ok(())
        })
        .unwrap()
    }
    fn finish(&self) {
        let done = exchange::resume(&self.lock, |_| Ok(())).unwrap();
        assert_eq!(done.handoff().unwrap(), b"{}");
        done.complete(&self.lock).unwrap();
        assert!(!exchange::pending(&self.lock).unwrap());
    }
}

#[test]
fn two_way_switch_survives_each_rename_without_merging_or_expiring() {
    for stop in [Step::Archived, Step::Installed] {
        let sample = Sample::new();
        let original = fs::read(sample.dir.path().join("CodexMeter.sqlite")).unwrap();
        assert_eq!(sample.total(), 432);
        let review = sample.preview();
        assert_eq!(review.active[0].after.summary.totals[3].total(), 432);
        assert_eq!(
            review.report().comparisons[0]
                .after
                .summary
                .totals
                .map(Usage::total),
            [1200, 1255, 1365, 1577]
        );
        assert_eq!(
            review.report().comparisons[1]
                .after
                .summary
                .totals
                .map(Usage::total),
            [189, 324, 324, 324]
        );
        review
            .commit(Selection::default(), b"{}", || Ok(()))
            .unwrap();
        assert!(exchange::pending(&sample.lock).unwrap());
        assert!(
            exchange::resume(&sample.lock, |step| if step == stop {
                Err(Error::Cancelled)
            } else {
                Ok(())
            })
            .is_err()
        );
        assert!(coderim_migration::discard_incomplete(&sample.lock).is_err());
        if stop == Step::Archived {
            let copy = exchange::pending_copy(&sample.lock).unwrap();
            let old =
                Store::read_only(&copy.path().join("records/codex.sqlite"), Source::Codex).unwrap();
            assert_eq!(old.summary(bounds()).unwrap().totals[3].total(), 432);
            assert!(!sample.lock.root().join(ACTIVE).exists());
            assert!(exchange::pending(&sample.lock).unwrap());
        }
        sample.finish();
        assert_eq!(sample.total(), 1577);
        sample.import("new", 100);
        assert_eq!(sample.total(), 1677);
        assert_eq!(
            coderim_migration::prune(&sample.lock, i64::MAX, true).unwrap(),
            0
        );
        let kept = exchange::kept(&sample.lock).unwrap();
        assert_eq!(kept.len(), 1);
        let restore =
            exchange::restore(
                sample.lock.clone(),
                &kept[0],
                bounds(),
                u64::MAX,
                |_| Ok(()),
            )
            .unwrap();
        assert!(!restore.blocked);
        restore
            .commit(Selection::default(), b"{}", || Ok(()))
            .unwrap();
        sample.finish();
        assert_eq!(sample.total(), 432);
        assert!(sample.db().version().unwrap().cutoff_ms.is_some());
        let copies = exchange::kept(&sample.lock).unwrap();
        assert_eq!(copies.len(), 1);
        assert!(copies[0].imported());
        let back = exchange::restore(sample.lock.clone(), &copies[0], bounds(), u64::MAX, |_| {
            Ok(())
        })
        .unwrap();
        assert_eq!(
            back.report().comparisons[0].after.summary.totals[3].total(),
            1677
        );
        back.cancel().unwrap();
        assert_eq!(
            fs::read(sample.dir.path().join("CodexMeter.sqlite")).unwrap(),
            original
        );
    }
}

#[test]
fn cancellation_space_changes_and_deletion_conflicts_leave_the_active_side_intact() {
    let sample = Sample::new();
    assert!(matches!(
        coderim_migration::prepare_locked(
            &sample.inputs,
            sample.lock.clone(),
            bounds(),
            u64::MAX,
            |_| Ok(())
        ),
        Err(Error::Occupied)
    ));
    assert!(matches!(
        exchange::prepare(&sample.inputs, sample.lock.clone(), bounds(), 0, |_| Ok(())),
        Err(Error::Space)
    ));
    sample.preview().cancel().unwrap();
    assert_eq!(sample.total(), 432);
    assert!(matches!(
        sample
            .preview()
            .commit(Selection::default(), b"{}", || Err(Error::Changed)),
        Err(Error::Changed)
    ));
    let review = sample.preview();
    sample.import("race", 111);
    assert!(matches!(
        review.commit(Selection::default(), b"{}", || Ok(())),
        Err(Error::Changed)
    ));
    assert_eq!(sample.total(), 543);
    let review = sample.preview();
    Connection::open(sample.dir.path().join("CodexMeter.sqlite"))
        .unwrap()
        .execute_batch("UPDATE app_metadata SET value='6' WHERE key='data_epoch'")
        .unwrap();
    assert!(matches!(
        review.commit(Selection::default(), b"{}", || Ok(())),
        Err(Error::Changed)
    ));
    sample.db().clear(NOW).unwrap();
    let review = sample.preview();
    assert!(review.blocked);
    assert!(matches!(
        review.commit(Selection::default(), b"{}", || Ok(())),
        Err(Error::Deletions)
    ));
    assert_eq!(sample.total(), 0);
    assert!(exchange::kept(&sample.lock).unwrap().is_empty());
}

#[test]
fn clear_propagates_to_retained_histories_and_corruption_never_overwrites_the_active_copy() {
    let sample = Sample::new();
    sample
        .preview()
        .commit(Selection::default(), b"{}", || Ok(()))
        .unwrap();
    sample.finish();
    exchange::clear_kept(&sample.lock, Source::Codex, NOW).unwrap();
    sample.db().clear(NOW).unwrap();
    let copies = exchange::kept(&sample.lock).unwrap();
    let restore = exchange::restore(sample.lock.clone(), &copies[0], bounds(), u64::MAX, |_| {
        Ok(())
    })
    .unwrap();
    assert_eq!(restore.report().comparisons[0].after.events, 0);
    let dir = sample.lock.root().join(&copies[0].id);
    fs::write(dir.join("records/codex.sqlite"), b"changed").unwrap();
    assert!(matches!(
        restore.commit(Selection::default(), b"{}", || Ok(())),
        Err(Error::Changed)
    ));
    assert!(
        exchange::restore(sample.lock.clone(), &copies[0], bounds(), u64::MAX, |_| Ok(
            ()
        ))
        .is_err()
    );
    assert_eq!(sample.total(), 0);
}

#[test]
fn occupied_store_with_an_uncommitted_writer_is_never_moved() {
    let sample = Sample::new();
    let review = sample.preview();
    let busy = Connection::open(sample.lock.root().join("records/codex.sqlite")).unwrap();
    busy.execute_batch("BEGIN IMMEDIATE; UPDATE metadata SET revision=revision+1")
        .unwrap();
    assert!(matches!(
        review.commit(Selection::default(), b"{}", || Ok(())),
        Err(Error::Busy)
    ));
    busy.execute_batch("ROLLBACK").unwrap();
    assert_eq!(sample.total(), 432);
    assert!(!exchange::pending(&sample.lock).unwrap());
    assert!(exchange::kept(&sample.lock).unwrap().is_empty());
}

#[test]
fn resume_rechecks_writers_and_the_moved_inventory_before_installing() {
    let sample = Sample::new();
    sample
        .preview()
        .commit(Selection::default(), b"{}", || Ok(()))
        .unwrap();
    let active = sample.lock.root().join(ACTIVE);
    let original = fs::read(active.join("codex.sqlite")).unwrap();
    let busy = Connection::open(active.join("codex.sqlite")).unwrap();
    busy.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(matches!(
        exchange::resume(&sample.lock, |_| panic!("moved a busy store")),
        Err(Error::Busy)
    ));
    assert!(active.is_dir());
    busy.execute_batch("ROLLBACK").unwrap();
    drop(busy);

    // Model a writer that finished between releasing the Windows handles
    // and moving the directory. The retained bytes must still match.
    let archived = || {
        let item = exchange::kept(&sample.lock).unwrap().remove(0);
        sample
            .lock
            .root()
            .join(item.id)
            .join("records/codex.sqlite")
    };
    let result = exchange::resume(&sample.lock, |step| {
        assert_eq!(step, Step::Archived);
        Connection::open(archived())?.execute_batch("UPDATE metadata SET revision=revision+1")?;
        Ok(())
    });
    assert!(matches!(result, Err(Error::Changed)));
    assert!(exchange::pending(&sample.lock).unwrap());
    assert!(matches!(
        exchange::pending_copy(&sample.lock),
        Err(Error::Changed)
    ));
    assert!(matches!(
        exchange::resume(&sample.lock, |_| panic!("installed over a changed archive")),
        Err(Error::Changed)
    ));
    assert!(!active.exists());
    fs::write(archived(), original).unwrap();
    sample.finish();
    assert_eq!(sample.total(), 1577);
}

#[test]
fn a_damaged_archive_is_blocked_before_the_active_clear_and_discarded_only_by_request() {
    let sample = Sample::new();
    sample
        .preview()
        .commit(Selection::default(), b"{}", || Ok(()))
        .unwrap();
    sample.finish();
    let original = exchange::kept(&sample.lock).unwrap().remove(0);
    let db = sample
        .lock
        .root()
        .join(&original.id)
        .join("records/codex.sqlite");
    fs::write(&db, b"damaged").unwrap();
    exchange::clear_kept(&sample.lock, Source::Codex, NOW).unwrap();
    sample.db().clear(NOW).unwrap();
    let blocked = exchange::kept(&sample.lock).unwrap().remove(0);
    assert!(blocked.blocked);
    assert!(matches!(
        exchange::restore(
            sample.lock.clone(),
            &blocked,
            bounds(),
            u64::MAX,
            |_| Ok(())
        ),
        Err(Error::Deletions)
    ));
    assert!(original.discard(&sample.lock).is_err());
    assert!(db.is_file());
    blocked.discard(&sample.lock).unwrap();
    assert!(exchange::kept(&sample.lock).unwrap().is_empty());
    assert_eq!(sample.total(), 0);
}
