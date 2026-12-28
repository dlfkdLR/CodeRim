use coderim_domain::{
    Usage,
    periods::{Bounds, WeekStart},
};
use coderim_ingest::Source;
use coderim_migration::{ACTIVE, Error, Input, Stage, prepare, prepare_with, rollback};
use coderim_storage::{Query, Store};
use jiff::tz::TimeZone;
use rusqlite::Connection;
use std::{fs, path::Path};

const NOW: i64 = 1_768_478_400_000;
fn bounds() -> Bounds {
    Bounds::at(NOW, TimeZone::UTC, WeekStart::Monday).unwrap()
}
fn make(dir: &Path, win: bool) -> Vec<Input> {
    if win {
        let db = Connection::open(dir.join("usage.sqlite")).unwrap();
        db.execute_batch(include_str!("../../../compat/baseline/windows/usage.sql"))
            .unwrap();
    } else {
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
            let db = Connection::open(dir.join(name)).unwrap();
            db.execute_batch(include_str!("../../../compat/baseline/macos/schema.sql"))
                .unwrap();
            db.execute_batch(sql).unwrap();
        }
    }
    Input::from_directory(dir).unwrap()
}

#[test]
fn both_legacy_shapes_compare_and_cancel_without_touching_sources() {
    for win in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let root = dir.join("preview");
        let inputs = make(dir, win);
        let original = if win {
            "usage.sqlite"
        } else {
            "CodexMeter.sqlite"
        };
        let old = fs::read(dir.join(original)).unwrap();
        let preview = prepare(&inputs, &root, bounds()).unwrap();
        let report = preview.report().clone();
        let sums = if win {
            [[1200, 1350, 1760, 1780], [206; 4]]
        } else {
            [[1200, 1255, 1365, 1577], [189, 324, 324, 324]]
        };
        assert_eq!(report.comparisons.len(), 2);
        for (comparison, expected) in report.comparisons.iter().zip(sums) {
            assert_eq!(comparison.before, comparison.after);
            assert_eq!(comparison.before.summary.totals.map(Usage::total), expected);
            assert_eq!(comparison.checkpoints, if win { 0 } else { 2 });
            let db = preview.open(comparison.source).unwrap();
            assert_eq!(
                db.analyze(&Query::all(NOW)).unwrap().images,
                comparison.images
            );
            if win {
                assert!(comparison.uncertain_ids > 0);
                assert_eq!(comparison.history_without_source, comparison.before.events);
                assert!(comparison.before.summary.has_evidence);
            } else {
                assert_eq!(comparison.uncertain_ids, 0);
                assert_eq!(db.version().unwrap().epoch, 5);
            }
        }
        assert_eq!(report.comparisons[0].excluded, if win { 2 } else { 0 });
        assert_eq!(report.comparisons[1].excluded, u64::from(!win));
        assert_eq!(
            report.comparisons[1].before.summary.totals[3].cache_write,
            Some(if win { 14 } else { 45 })
        );
        assert!(report.reconnect_accounts);
        assert!(!root.join(ACTIVE).exists());
        assert!(matches!(
            prepare(&inputs, &root, bounds()),
            Err(Error::Busy)
        ));
        preview.cancel().unwrap();
        assert_eq!(fs::read(dir.join(original)).unwrap(), old);
        assert!(!root.join(ACTIVE).exists());
        let retry = prepare(&inputs, &root, bounds()).unwrap();
        assert_eq!(report, retry.activate().unwrap());
        assert!(matches!(
            prepare(&inputs, &root, bounds()),
            Err(Error::Occupied)
        ));
        assert_eq!(fs::read(dir.join(original)).unwrap(), old);
        let inactive = rollback(&root).unwrap();
        assert!(inactive.join(ACTIVE).join("claude.sqlite").exists());
        assert!(!root.join(ACTIVE).exists());
    }
}

#[test]
fn wal_visible_and_preview_changes_prevent_activation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("preview");
    let inputs = make(tmp.path(), true);
    let writer = Connection::open(tmp.path().join("usage.sqlite")).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode=WAL;UPDATE events SET output=201 WHERE id='turn.a'")
        .unwrap();
    let preview = prepare(&inputs, &root, bounds()).unwrap();
    assert_eq!(
        preview.report().comparisons[0].after.summary.totals[0].total(),
        1201
    );
    writer
        .execute_batch("UPDATE events SET output=202 WHERE id='turn.a'")
        .unwrap();
    assert!(matches!(preview.activate(), Err(Error::Changed)));
    assert!(!root.join(ACTIVE).exists());
    let report = prepare(&inputs, &root, bounds())
        .unwrap()
        .activate()
        .unwrap();
    assert_eq!(report.comparisons[0].after.summary.totals[0].total(), 1202);
    Store::open(&root.join(ACTIVE).join("codex.sqlite"), Source::Codex)
        .unwrap()
        .clear(NOW)
        .unwrap();
    assert!(matches!(rollback(&root), Err(Error::RecoveryRequired)));
    assert_eq!(
        Store::read_only(&root.join(ACTIVE).join("codex.sqlite"), Source::Codex)
            .unwrap()
            .event_count()
            .unwrap(),
        0
    );
}

#[test]
fn cancel_space_failure_and_interrupt_are_retryable() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("preview");
    let inputs = make(tmp.path(), false);
    assert!(matches!(
        prepare_with(&inputs, &root, bounds(), 1, |_| Ok(())),
        Err(Error::Space)
    ));
    for fail in [Stage::Copy, Stage::Convert, Stage::Compare, Stage::Activate] {
        let mut signal = |stage| {
            if stage == fail {
                Err(Error::Cancelled)
            } else {
                Ok(())
            }
        };
        let result = prepare_with(&inputs, &root, bounds(), u64::MAX, &mut signal)
            .and_then(|preview| preview.activate_with(signal));
        assert!(
            matches!(result, Err(Error::Cancelled)),
            "expected interruption at {fail:?}, got {result:?}"
        );
        assert!(!root.join(ACTIVE).exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    }
    prepare(&inputs, &root, bounds())
        .unwrap()
        .activate()
        .unwrap();
}

#[test]
fn unsupported_locked_or_damaged_does_not_create_empty_history() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("preview");
    let inputs = make(tmp.path(), true);
    let path = tmp.path().join("usage.sqlite");
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch("BEGIN EXCLUSIVE; UPDATE events SET output=2")
        .unwrap();
    assert!(prepare(&inputs, &root, bounds()).is_err());
    writer
        .execute_batch("ROLLBACK; PRAGMA user_version=999")
        .unwrap();
    drop(writer);
    assert!(matches!(
        prepare(&inputs, &root, bounds()),
        Err(Error::Schema(999))
    ));
    fs::write(&path, b"invalid sqlite").unwrap();
    assert!(prepare(&inputs, &root, bounds()).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"invalid sqlite");
    assert!(!root.join(ACTIVE).exists());
}

#[test]
fn interrupted_copy_is_discarded_on_retry_without_deleting_other_data() {
    const VAR: &str = "CODERIM_CRASH_MIGRATION_FIXTURE";
    if let Some(root) = std::env::var_os(VAR) {
        let root = Path::new(&root);
        let inputs = Input::from_directory(root).unwrap();
        let _preview = prepare_with(
            &inputs,
            &root.join("preview"),
            bounds(),
            u64::MAX,
            |stage| {
                if stage == Stage::Compare {
                    std::process::exit(74)
                }
                Ok(())
            },
        )
        .unwrap();
        panic!("worker failed to interrupt conversion")
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("preview");
    let inputs = make(dir.path(), false);
    let other = root.join(".history-preview-other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("user.txt"), "keep").unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "interrupted_copy_is_discarded_on_retry_without_deleting_other_data",
        ])
        .env(VAR, dir.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(74));
    assert!(!root.join(ACTIVE).exists());
    prepare(&inputs, &root, bounds())
        .unwrap()
        .activate()
        .unwrap();
    assert_eq!(fs::read_to_string(other.join("user.txt")).unwrap(), "keep");
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}

#[test]
fn project_identity_survives_mac_import_and_sidecar_changes_abort_activation() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = dir.join("preview");
    let inputs = make(dir, false);
    let file = dir.join("CodexMeter.sqlite.fingerprint-key");
    fs::write(&file, [42u8; 32]).unwrap();
    let first = prepare(&inputs, &root, bounds()).unwrap();
    let digest = first.confirmation();
    fs::write(&file, [48u8; 32]).unwrap();
    assert!(matches!(first.activate(), Err(Error::Changed)));
    assert!(!root.join(ACTIVE).exists());
    let second = prepare(&inputs, &root, bounds()).unwrap();
    assert_ne!(digest, second.confirmation());
    second.activate().unwrap();
    assert_eq!(
        fs::read(root.join(ACTIVE).join("codex.project-key")).unwrap(),
        [48u8; 32]
    );
    assert_eq!(fs::read(&file).unwrap(), [48u8; 32]);
}

#[test]
fn retention_only_discards_intact_owned_files_after_seven_days() {
    use coderim_migration::{prune, recoveries};
    use coderim_storage::DirectoryLock;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = dir.join("preview");
    let inputs = make(dir, true);
    prepare(&inputs, &root, bounds())
        .unwrap()
        .activate()
        .unwrap();
    let backup = rollback(&root).unwrap();
    let lock = DirectoryLock::acquire(&root).unwrap();
    let other = root.join(".reverted-user");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("data"), "mine").unwrap();
    let mut items = recoveries(&lock).unwrap();
    assert_eq!(items.len(), 1);
    let entry = items.pop().unwrap();
    assert_eq!(entry.expires_at - entry.created_at, 7 * 86_400);
    assert!(entry.bytes > 0 && !entry.pending);
    assert_eq!(prune(&lock, entry.expires_at - 1, false).unwrap(), 0);
    let records = backup.join(ACTIVE);
    let backup_db = records.join("claude.sqlite");
    let user = records.join("notes.txt");
    fs::write(&user, b"preserve").unwrap();
    let owned = fs::read(&backup_db).unwrap();
    fs::write(&backup_db, b"changed").unwrap();
    assert!(matches!(
        prune(&lock, entry.expires_at, false),
        Err(Error::Changed)
    ));
    assert_eq!(fs::read(&backup_db).unwrap(), b"changed");
    assert!(records.join("codex.sqlite").exists());
    fs::write(&backup_db, &owned).unwrap();
    assert_eq!(prune(&lock, entry.expires_at, false).unwrap(), 1);
    assert!(recoveries(&lock).unwrap().is_empty());
    assert!(!backup_db.exists());
    assert!(!records.join("codex.sqlite").exists());
    assert_eq!(fs::read(&user).unwrap(), b"preserve");
    assert_eq!(fs::read(other.join("data")).unwrap(), b"mine");
}

#[test]
fn interrupted_publication_does_not_replace_active_history() {
    use coderim_migration::{recoveries, rollback_with};
    use coderim_storage::DirectoryLock;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let root = dir.join("preview");
    let inputs = make(dir, false);
    prepare(&inputs, &root, bounds())
        .unwrap()
        .activate()
        .unwrap();
    let lock = DirectoryLock::acquire(&root).unwrap();
    let result = rollback_with(&lock, true, || Err(Error::Cancelled));
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(root.join(ACTIVE).join("codex.sqlite").is_file());
    assert!(recoveries(&lock).unwrap().is_empty());
}

#[test]
fn inspection_during_the_move_cannot_discard_an_in_progress_revert() {
    use coderim_migration::{discard_incomplete, recoveries, rollback_with};
    use coderim_storage::DirectoryLock;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("preview");
    let inputs = make(tmp.path(), false);
    prepare(&inputs, &root, bounds())
        .unwrap()
        .activate()
        .unwrap();
    let lock = DirectoryLock::acquire(&root).unwrap();
    let abandoned = root.join(".history-preview-truncated");
    fs::create_dir_all(abandoned.join(ACTIVE)).unwrap();
    fs::write(abandoned.join(".owner"), "coderim-preview-v1").unwrap();
    fs::write(abandoned.join(ACTIVE).join("codex.sqlite"), "partial").unwrap();
    let other = root.join(".history-preview-other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("mine"), "retain").unwrap();
    discard_incomplete(&lock).unwrap();
    assert!(!abandoned.exists());
    assert_eq!(fs::read(other.join("mine")).unwrap(), b"retain");
    let moved = rollback_with(&lock, true, || {
        assert!(recoveries(&lock)?.is_empty());
        Ok(())
    })
    .unwrap();
    assert!(moved.join(ACTIVE).is_dir());
    assert!(recoveries(&lock).unwrap()[0].pending);
}
