use coderim_domain::periods::{Bounds, WeekStart};
use coderim_ingest::{Platform, Source, session_key};
use coderim_migration::{ACTIVE, Error, Input, prepare, rollback};
use coderim_storage::{Collector, Dimension, Error as StorageError, Query, Store};
use jiff::tz::TimeZone;
use rusqlite::{Connection, params};
use std::{fs, path::Path};

const NOW: i64 = 1_768_478_400_000;
const WINDOWS_PROJECT: &str = "7E777AA08C56CF6088541DB2FBCF5B4A88ED97BACB445C88C8131FF253CA56EB";
fn bounds() -> Bounds {
    Bounds::at(NOW, TimeZone::UTC, WeekStart::Monday).unwrap()
}
fn windows(path: &Path) -> Vec<Input> {
    let db = Connection::open(path.join("usage.sqlite")).unwrap();
    db.execute_batch(include_str!("../../../compat/baseline/windows/usage.sql"))
        .unwrap();
    db.execute("DELETE FROM events WHERE id!='turn.a'", [])
        .unwrap();
    let session = session_key(Source::Codex, "synthetic-session", Platform::Windows);
    db.execute(
        "UPDATE events SET id=?1,projectId=?2,project='alfa',session=?3",
        params!["A".repeat(64), WINDOWS_PROJECT, session],
    )
    .unwrap();
    Input::from_directory(path).unwrap()
}

#[test]
fn windows_shared_identity_key_is_bound_to_review_and_both_stores() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let root = path.join("preview");
    let inputs = windows(path);
    let key: Vec<u8> = (0..32).collect();
    let sidecar = path.join("project-key.bin");
    let missing = prepare(&inputs, &root, bounds()).unwrap();
    let absent = missing.confirmation();
    fs::write(&sidecar, &key).unwrap();
    assert!(matches!(missing.activate(), Err(Error::Changed)));
    let first = prepare(&inputs, &root, bounds()).unwrap();
    let tag = first.confirmation();
    assert_ne!(absent, tag);
    fs::write(&sidecar, [1; 32]).unwrap();
    assert!(matches!(first.activate(), Err(Error::Changed)));
    assert!(!root.join(ACTIVE).exists());
    let second = prepare(&inputs, &root, bounds()).unwrap();
    assert_ne!(tag, second.confirmation());
    second.cancel().unwrap();
    fs::write(&sidecar, [1; 31]).unwrap();
    assert!(matches!(
        prepare(&inputs, &root, bounds()),
        Err(Error::Invalid)
    ));
    fs::write(&sidecar, &key).unwrap();
    let ready = prepare(&inputs, &root, bounds()).unwrap();
    assert_eq!(tag, ready.confirmation());
    ready.activate().unwrap();
    for source in ["codex", "claude"] {
        assert_eq!(
            fs::read(root.join(ACTIVE).join(format!("{source}.project-key"))).unwrap(),
            key
        );
    }
    let mut store = Store::open(&root.join("records/codex.sqlite"), Source::Codex).unwrap();
    let mut query = Query::all(NOW);
    query.dimension = Dimension::Project;
    let next = path.join("next.jsonl");
    fs::write(&next, r#"{"type":"session_meta","timestamp":"2026-01-15T11:59:58Z","payload":{"id":"synthetic-session","cwd":"/synthetic/alfa","model":"gpt-5.5"}}
{"type":"event_msg","timestamp":"2026-01-15T11:59:59Z","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":30,"output_tokens":5},"total_token_usage":{"input_tokens":100,"cached_input_tokens":30,"output_tokens":5}}}}
"#).unwrap();
    let mut collector = Collector::new(&key);
    collector.platform = Platform::Mac;
    assert!(matches!(
        collector.collect(&mut store, &next, NOW),
        Err(StorageError::PlatformMismatch)
    ));
    collector.platform = Platform::Windows;
    assert_eq!(
        collector.collect(&mut store, &next, NOW).unwrap().changed,
        1
    );
    let analysis = store.analyze(&query).unwrap();
    assert_eq!(analysis.groups.len(), 1);
    assert_eq!(analysis.groups[0].key, WINDOWS_PROJECT);
    assert_eq!(analysis.groups[0].sessions, 1);
    assert_eq!(analysis.usage.total(), 1305);
    drop(store);
    assert!(matches!(rollback(&root), Err(Error::RecoveryRequired)));
}

#[test]
fn imported_mac_ids_and_deletions_do_not_cross_platform_or_block_noop_rollback() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let root = path.join("preview");
    let db = Connection::open(path.join("Claude.sqlite")).unwrap();
    db.execute_batch(include_str!("../../../compat/baseline/macos/schema.sql"))
        .unwrap();
    db.execute_batch(include_str!("../../../compat/baseline/macos/claude.sql"))
        .unwrap();
    drop(db);
    let inputs = Input::from_directory(path).unwrap();
    let preview = prepare(&inputs, &root, bounds()).unwrap();
    let initial = preview.report().comparisons[0].revision;
    preview.activate().unwrap();
    let projected = root.join("records/claude.sqlite");
    let response = path.join("tail.jsonl");
    fs::write(&response, r#"{"type":"assistant","timestamp":"2026-01-15T11:30:00Z","sessionId":"parent","message":{"id":"excluded","model":"claude-sonnet-4-6","role":"assistant","usage":{"input_tokens":1200,"output_tokens":105}}}
"#).unwrap();
    let mut collector = Collector::new(&[1; 32]);
    let mut store = Store::open(&projected, Source::Claude).unwrap();
    collector.platform = Platform::Windows;
    assert!(matches!(
        collector.collect(&mut store, &response, NOW),
        Err(StorageError::PlatformMismatch)
    ));
    assert_eq!(store.version().unwrap().revision, initial);
    collector.platform = Platform::Mac;
    assert_eq!(
        collector
            .collect(&mut store, &response, NOW)
            .unwrap()
            .changed,
        0
    );
    assert!(store.version().unwrap().revision > initial);
    assert_eq!(store.history_revision().unwrap(), initial);
    drop(store);
    let reader = Store::read_only(&projected, Source::Claude).unwrap();
    assert_eq!(reader.summary(bounds()).unwrap().totals[3].total(), 324);
    assert_eq!(reader.event_count().unwrap(), 2);
    drop(reader);
    rollback(&root).unwrap();
}

#[test]
fn exclusion_only_changes_still_require_read_only_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let root = path.join("preview");
    let db = Connection::open(path.join("Claude.sqlite")).unwrap();
    db.execute_batch(include_str!("../../../compat/baseline/macos/schema.sql"))
        .unwrap();
    db.execute_batch(include_str!("../../../compat/baseline/macos/claude.sql"))
        .unwrap();
    drop(db);
    let inputs = Input::from_directory(path).unwrap();
    let preview = prepare(&inputs, &root, bounds()).unwrap();
    let initial = preview.report().comparisons[0].revision;
    preview.activate().unwrap();
    let mut store = Store::open(&root.join("records/claude.sqlite"), Source::Claude).unwrap();
    let response = path.join("tail.jsonl");
    fs::write(&response, r#"{"type":"assistant","timestamp":"2025-12-19T01:59:59Z","sessionId":"parent","message":{"id":"earlier","model":"claude-sonnet-4-6","role":"assistant"}}
"#).unwrap();
    let mut collector = Collector::new(&[1; 32]);
    collector.platform = Platform::Mac;
    assert_eq!(
        collector
            .collect(&mut store, &response, NOW)
            .unwrap()
            .changed,
        0
    );
    assert!(store.history_revision().unwrap() > initial);
    assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 324);
    drop(store);
    assert!(matches!(rollback(&root), Err(Error::RecoveryRequired)));
}
