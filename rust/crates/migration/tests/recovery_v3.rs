//! Synthetic Swift 18 and Windows 2 migrations exercised through the same
//! rollback and private-copy APIs that the desktop calls.
use coderim_domain::periods::{Bounds, WeekStart};
use coderim_ingest::{Platform, Source};
use coderim_migration::{
    ACTIVE, Error, Input, prepare, prune, recoveries, rollback, rollback_with,
};
use coderim_storage::{Collector, DirectoryLock, Store};
use jiff::{Timestamp, Zoned, tz::TimeZone};
use rusqlite::Connection;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const NOW: i64 = 1_768_478_400_000;
const ACTIVITY: &str = r#"{"type":"response_item","timestamp":"2026-01-15T11:59:59Z","payload":{"type":"function_call","name":"Read","call_id":"sample","arguments":"{}"}}
"#;
fn now() -> Zoned {
    Timestamp::from_millisecond(NOW)
        .unwrap()
        .to_zoned(TimeZone::UTC)
}
fn bounds() -> Bounds {
    Bounds::at(NOW, TimeZone::UTC, WeekStart::Monday).unwrap()
}
fn contents(path: &Path) -> BTreeMap<std::ffi::OsString, Vec<u8>> {
    fs::read_dir(path)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (entry.file_name(), fs::read(entry.path()).unwrap())
        })
        .collect()
}
fn activate(dir: &Path, platform: Platform) -> PathBuf {
    let old = dir.join("legacy");
    fs::create_dir(&old).unwrap();
    if platform == Platform::Mac {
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
            let db = Connection::open(old.join(name)).unwrap();
            db.execute_batch(include_str!("../../../compat/baseline/macos/schema.sql"))
                .unwrap();
            db.execute_batch(sql).unwrap();
        }
    } else {
        let db = Connection::open(old.join("usage.sqlite")).unwrap();
        db.execute_batch(include_str!("../../../compat/baseline/windows/usage.sql"))
            .unwrap();
    }
    let original = contents(&old);
    let root = dir.join("preview");
    let inputs = Input::from_directory(&old).unwrap();
    let preview = prepare(&inputs, &root, bounds()).unwrap();
    for source in [Source::Codex, Source::Claude] {
        let db = preview.open(source).unwrap();
        db.integrity_check().unwrap();
        assert_eq!(db.conversation(&now(), 7, true).unwrap().tools.all.total, 0);
    }
    preview.activate().unwrap();
    assert_eq!(contents(&old), original);
    root
}
fn collector(platform: Platform) -> Collector<'static> {
    let mut c = Collector::new(b"synthetic");
    c.platform = platform;
    c
}

#[test]
fn cursor_inventory_and_empty_replacement_allow_verified_private_recovery() {
    for platform in [Platform::Mac, Platform::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let root = activate(dir.path(), platform);
        let db = root.join(ACTIVE).join("codex.sqlite");
        let log = dir.path().join("no-activity.jsonl");
        let mut store = Store::open(&db, Source::Codex).unwrap();
        let initial = store.history_revision().unwrap();
        let epoch = store.version().unwrap().epoch;
        let c = collector(platform);
        fs::write(
            &log,
            r#"{"type":"session_meta","payload":{"id":"empty-session"}}
"#,
        )
        .unwrap();
        c.collect(&mut store, &log, NOW).unwrap();
        assert_eq!(store.history_revision().unwrap(), initial);
        fs::write(&log, "").unwrap();
        assert!(c.collect(&mut store, &log, NOW).unwrap().replaced);
        c.rebuild_with(&mut store, std::slice::from_ref(&log), NOW, |_| Ok(()))
            .unwrap();
        store.record_sources(epoch, 7, 1).unwrap();
        assert!(store.version().unwrap().revision > initial);
        assert_eq!(store.history_revision().unwrap(), initial);
        let summary = store.summary(bounds()).unwrap();
        let count = store.event_count().unwrap();
        let version = store.version().unwrap();
        drop(store);
        let lock = DirectoryLock::acquire(&root).unwrap();
        let retained = rollback_with(&lock, true, || Ok(())).unwrap();
        assert!(!root.join(ACTIVE).exists());
        let mut entry = recoveries(&lock).unwrap().pop().unwrap();
        assert!(entry.pending);
        assert_eq!(prune(&lock, i64::MAX, true).unwrap(), 0);
        let archived = retained.join(ACTIVE);
        let before = contents(&archived);
        {
            let copy = entry.pending_copy(&lock).unwrap();
            let data = copy.path().join(ACTIVE);
            assert!(!data.join("migration.json").exists());
            let reader = Store::read_only(&data.join("codex.sqlite"), Source::Codex).unwrap();
            reader.integrity_check().unwrap();
            assert_eq!(reader.version().unwrap(), version);
            assert_eq!(
                reader
                    .conversation(&now(), 7, true)
                    .unwrap()
                    .tools
                    .all
                    .total,
                0
            );
            assert_eq!(reader.event_count().unwrap(), count);
            assert_eq!(reader.summary(bounds()).unwrap(), summary);
            let stats = reader.statistics().unwrap();
            assert_eq!((stats.files, stats.unavailable), (7, 1));
        }
        assert_eq!(contents(&archived), before);
        assert!(entry.previous_settings(&lock).unwrap().is_none());
        entry.complete(&lock).unwrap();
        assert!(entry.pending_copy(&lock).is_err());
        assert_eq!(prune(&lock, i64::MAX, true).unwrap(), 1);
    }
}

#[test]
fn new_conversations_without_new_tokens_and_later_clear_both_prevent_rollback() {
    for platform in [Platform::Mac, Platform::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let root = activate(dir.path(), platform);
        let db = root.join(ACTIVE).join("codex.sqlite");
        let log = dir.path().join("activity.jsonl");
        let mut store = Store::open(&db, Source::Codex).unwrap();
        let initial = store.history_revision().unwrap();
        let count = store.event_count().unwrap();
        fs::write(&log, ACTIVITY).unwrap();
        let c = collector(platform);
        c.collect(&mut store, &log, NOW).unwrap();
        assert_eq!(store.event_count().unwrap(), count);
        assert!(store.history_revision().unwrap() > initial);
        drop(store);
        assert!(matches!(rollback(&root), Err(Error::RecoveryRequired)));
        let reader = Store::read_only(&db, Source::Codex).unwrap();
        assert_eq!(
            reader
                .conversation(&now(), 7, true)
                .unwrap()
                .tools
                .all
                .total,
            1
        );
        drop(reader);
        let mut store = Store::open(&db, Source::Codex).unwrap();
        let next = store.clear(NOW).unwrap();
        c.collect(&mut store, &log, NOW).unwrap();
        store.record_sources(next.epoch, 1, 0).unwrap();
        drop(store);
        assert!(matches!(rollback(&root), Err(Error::RecoveryRequired)));
        let reader = Store::read_only(&db, Source::Codex).unwrap();
        assert_eq!(reader.event_count().unwrap(), 0);
        assert_eq!(
            reader
                .conversation(&now(), 7, true)
                .unwrap()
                .tools
                .all
                .total,
            0
        );
        assert_eq!(reader.version().unwrap().epoch, next.epoch);
        assert_eq!(reader.statistics().unwrap().files, 1);
    }
}

#[test]
fn a_changed_retained_database_must_not_advance_publication_or_complete() {
    let dir = tempfile::tempdir().unwrap();
    let root = activate(dir.path(), Platform::Mac);
    let lock = DirectoryLock::acquire(&root).unwrap();
    let retained = rollback_with(&lock, true, || Ok(())).unwrap();
    let mut entry = recoveries(&lock).unwrap().pop().unwrap();
    let db = retained.join(ACTIVE).join("codex.sqlite");
    let original = fs::read(&db).unwrap();
    fs::write(&db, b"changed").unwrap();
    assert!(matches!(entry.pending_copy(&lock), Err(Error::Changed)));
    assert!(matches!(
        entry.previous_settings(&lock),
        Err(Error::Changed)
    ));
    assert!(matches!(entry.complete(&lock), Err(Error::Changed)));
    assert!(entry.pending);
    fs::write(&db, original).unwrap();
    assert!(entry.previous_settings(&lock).unwrap().is_none());
    fs::create_dir(root.join(ACTIVE)).unwrap();
    assert!(matches!(entry.complete(&lock), Err(Error::Changed)));
    assert!(entry.pending);
    fs::remove_dir(root.join(ACTIVE)).unwrap();
    entry.complete(&lock).unwrap();
    assert!(!entry.pending);
}

#[test]
fn an_untracked_sqlite_journal_prevents_reading_or_discarding_a_stale_database() {
    let dir = tempfile::tempdir().unwrap();
    let root = activate(dir.path(), Platform::Windows);
    let lock = DirectoryLock::acquire(&root).unwrap();
    let retained = rollback_with(&lock, true, || Ok(())).unwrap();
    let mut entry = recoveries(&lock).unwrap().pop().unwrap();
    let extra = retained.join(ACTIVE).join("codex.sqlite-journal");
    assert!(!extra.exists());
    fs::write(&extra, b"unrecorded database sidecar").unwrap();
    assert!(matches!(entry.pending_copy(&lock), Err(Error::Changed)));
    assert!(matches!(
        entry.previous_settings(&lock),
        Err(Error::Changed)
    ));
    fs::remove_file(&extra).unwrap();
    entry.complete(&lock).unwrap();
    fs::write(&extra, b"unrecorded database sidecar").unwrap();
    assert!(matches!(prune(&lock, i64::MAX, true), Err(Error::Changed)));
    assert!(retained.join(ACTIVE).join("codex.sqlite").is_file());
    fs::remove_file(extra).unwrap();
    assert_eq!(prune(&lock, i64::MAX, true).unwrap(), 1);
}

#[test]
fn expired_pending_records_are_neither_readable_nor_pruned_before_acknowledgement() {
    let dir = tempfile::tempdir().unwrap();
    let root = activate(dir.path(), Platform::Mac);
    let lock = DirectoryLock::acquire(&root).unwrap();
    let retained = rollback_with(&lock, true, || Ok(())).unwrap();
    let path = retained.join(".coderim-reversion-v1.json");
    let mut marker: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    marker["entry"]["createdAt"] = 0.into();
    marker["entry"]["expiresAt"] = (7 * 86_400).into();
    fs::write(&path, serde_json::to_vec(&marker).unwrap()).unwrap();
    let mut entry = recoveries(&lock).unwrap().pop().unwrap();
    assert!(matches!(entry.pending_copy(&lock), Err(Error::Changed)));
    assert_eq!(prune(&lock, i64::MAX, true).unwrap(), 0);
    entry.complete(&lock).unwrap();
    assert_eq!(prune(&lock, i64::MAX, false).unwrap(), 1);
}
