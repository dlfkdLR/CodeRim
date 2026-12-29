//! File checkpoints belong to device accounting. Conversation projections
//! survive until the profile that selected the shared source is refreshed.
use coderim_ingest::{Platform, Source, session_key};
use coderim_storage::{Collector, Error, Progress, Store};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::json;
use std::{fs, path::Path};

const NOW: i64 = 1_768_478_400_000;
const TIME: &str = "2026-01-15T11:30:00Z";

fn calls(ids: &[&str]) -> String {
    ids.iter()
        .map(|id| {
            let value = json!({"type":"response_item","timestamp":TIME,
            "payload":{"type":"function_call","call_id":id,"name":"Read","arguments":"{}"}});
            format!("{value}\n")
        })
        .collect()
}

fn tools(store: &mut Store, profile: &Path) -> i64 {
    store.select_conversation_profile(profile);
    let now = Timestamp::from_millisecond(NOW)
        .unwrap()
        .to_zoned(TimeZone::UTC);
    store.conversation(&now, 7, true).unwrap().tools.all.total
}

#[test]
fn replacing_and_rebuilding_shared_files_preserve_the_inactive_profile_until_refresh() {
    for platform in [Platform::Mac, Platform::Windows] {
        for rebuild in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("shared.jsonl");
            let a = dir.path().join("a");
            let b = dir.path().join("b");
            let db = dir.path().join("db");
            let mut c = Collector::new(b"fixture");
            c.platform = platform;
            c.lines_per_batch = 1;
            let mut store = Store::open(&db, Source::Codex).unwrap();
            fs::write(&file, calls(&["one", "two"])).unwrap();
            for profile in [&a, &b] {
                store.select_conversation_profile(profile);
                c.collect(&mut store, &file, NOW).unwrap();
                assert_eq!(tools(&mut store, profile), 2);
            }
            store.select_conversation_profile(&a);
            let before = store.history_revision().unwrap();
            // No new event or accounting row can mask an untracked deletion.
            fs::write(&file, "").unwrap();
            if rebuild {
                c.rebuild_with(&mut store, std::slice::from_ref(&file), NOW, |_| Ok(()))
                    .unwrap();
            } else {
                assert!(c.collect(&mut store, &file, NOW).unwrap().replaced);
            }
            assert!(store.history_revision().unwrap() > before);
            assert_eq!(tools(&mut store, &a), 0);
            assert_eq!(tools(&mut store, &b), 2);
            drop(store);
            let mut store = Store::open(&db, Source::Codex).unwrap();
            store.select_conversation_profile(&b);
            c.collect(&mut store, &file, NOW).unwrap();
            assert_eq!(tools(&mut store, &b), 0);
            for profile in [&a, &b] {
                store.select_conversation_profile(profile);
                assert_eq!(c.collect(&mut store, &file, NOW).unwrap().batches, 0);
            }
        }
    }
}

#[test]
fn a_shared_append_cannot_hide_activity_or_force_alternating_rescans() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("shared.jsonl");
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    let db = dir.path().join("db");
    let mut c = Collector::new(b"fixture");
    c.lines_per_batch = 1;
    let mut store = Store::open(&db, Source::Codex).unwrap();
    fs::write(&file, calls(&["first"])).unwrap();
    for profile in [&a, &b] {
        store.select_conversation_profile(profile);
        c.collect(&mut store, &file, NOW).unwrap();
    }
    fs::write(&file, calls(&["first", "second"])).unwrap();
    c.collect(&mut store, &file, NOW).unwrap();
    assert_eq!(tools(&mut store, &b), 2);
    assert_eq!(tools(&mut store, &a), 1);
    let mut reads = 0;
    let attempt = c.collect_with(&mut store, &file, NOW, |p| {
        if p == Progress::Verifying {
            reads += 1;
            if reads == 3 {
                return Err(Error::Cancelled);
            }
        }
        Ok(())
    });
    assert!(matches!(attempt, Err(Error::Cancelled)));
    assert_eq!(tools(&mut store, &a), 1);
    c.collect(&mut store, &file, NOW).unwrap();
    for profile in [&a, &b, &a] {
        assert_eq!(tools(&mut store, profile), 2);
        assert_eq!(c.collect(&mut store, &file, NOW).unwrap().batches, 0);
    }
    store.clear(NOW).unwrap();
    for profile in [&a, &b] {
        store.select_conversation_profile(profile);
        c.collect(&mut store, &file, NOW).unwrap();
        assert_eq!(tools(&mut store, profile), 0);
    }
}

fn answer(at: &str, id: &str, tool: &str, session: &str) -> String {
    let value = json!({"type":"assistant","timestamp":at,"sessionId":session,
        "message":{"role":"assistant","model":"claude-sonnet-4-6","id":id,
            "content":[{"type":"tool_use","name":"Read","id":tool,"input":{}}],
            "usage":{"input_tokens":12,"output_tokens":3}}});
    format!("{value}\n")
}

#[test]
fn late_pre_cutoff_stream_invalidates_every_claude_tool_and_turn_by_message_owner() {
    for platform in [Platform::Mac, Platform::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db");
        let file = dir.path().join("response.jsonl");
        let older = dir.path().join("earlier.jsonl");
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        let mut store = Store::open(&db, Source::Claude).unwrap();
        let mut c = Collector::new(b"fixture");
        c.platform = platform;
        let now = Timestamp::from_millisecond(NOW)
            .unwrap()
            .to_zoned(TimeZone::UTC);
        let id = session_key(Source::Claude, "abc", platform);
        store.clear(NOW - 3_600_000).unwrap();
        fs::write(&file, answer(TIME, "msg_a", "id_late", "abc")).unwrap();
        for profile in [&a, &b] {
            store.select_conversation_profile(profile);
            c.collect(&mut store, &file, NOW).unwrap();
            assert_eq!(tools(&mut store, profile), 1);
            assert_eq!(
                store
                    .conversation_traits(&now, 7, true, &id)
                    .unwrap()
                    .models
                    .len(),
                1
            );
        }
        fs::write(
            &older,
            answer("2026-01-15T10:55:00Z", "msg_a", "id_early", "abc"),
        )
        .unwrap();
        c.collect(&mut store, &older, NOW).unwrap();
        assert_eq!(store.event_count().unwrap(), 0);
        for profile in [&a, &b] {
            assert_eq!(tools(&mut store, profile), 0);
            assert!(
                store
                    .conversation_traits(&now, 7, true, &id)
                    .unwrap()
                    .models
                    .is_empty()
            );
        }
        fs::write(&file, answer(TIME, "msg_a", "id_next", "other-session")).unwrap();
        for profile in [&a, &b] {
            store.select_conversation_profile(profile);
            c.rebuild_with(&mut store, std::slice::from_ref(&file), NOW, |_| Ok(()))
                .unwrap();
            assert_eq!(tools(&mut store, profile), 0);
            assert_eq!(store.event_count().unwrap(), 0);
        }
    }
}

#[test]
fn older_read_only_stores_need_no_chart_inventory_or_deletion_receipt_tables() {
    for schema in 1..=3 {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("old.db");
        let db = rusqlite::Connection::open(&file).unwrap();
        db.execute_batch(include_str!("../src/schema.sql")).unwrap();
        db.execute_batch(
            "INSERT INTO metadata(singleton,provider,revision) VALUES(1,'claude',7);
            INSERT INTO migrations VALUES('macos',18,'synthetic',0);
            INSERT INTO events(id,at,input,cached,output,position) VALUES('legacy',1,120,30,10,0);",
        )
        .unwrap();
        if schema >= 2 {
            db.execute_batch(include_str!("../src/history_v2.sql"))
                .unwrap();
        }
        if schema == 3 {
            db.execute_batch(include_str!("../src/origins.sql"))
                .unwrap();
            db.execute_batch(include_str!("../src/history_v3.sql"))
                .unwrap();
        }
        drop(db);
        let original = fs::read(&file).unwrap();
        let now = Timestamp::from_millisecond(NOW)
            .unwrap()
            .to_zoned(TimeZone::UTC);
        let store = Store::read_only(&file, Source::Claude).unwrap();
        assert_eq!(store.event_count().unwrap(), 1);
        assert_eq!(store.history_revision().unwrap(), 7);
        assert!(store.instance_id().unwrap().is_none());
        assert!(!store.statistics().unwrap().scanned);
        assert_eq!(
            store
                .conversation(&now, 30, true)
                .unwrap()
                .messages
                .all
                .total,
            0
        );
        assert!(
            store
                .conversation_traits(&now, 7, true, "abc")
                .unwrap()
                .models
                .is_empty()
        );
        drop(store);
        assert_eq!(fs::read(&file).unwrap(), original);
        let store = Store::open(&file, Source::Claude).unwrap();
        let unique = store.instance_id().unwrap().unwrap();
        assert_eq!(store.history_revision().unwrap(), 7);
        drop(store);
        let store = Store::read_only(&file, Source::Claude).unwrap();
        assert_eq!(store.instance_id().unwrap(), Some(unique));
        assert_eq!(store.event_count().unwrap(), 1);
    }
}

#[test]
fn early_v3_chart_reads_without_an_upgrade_and_reprojects_only_after_verification() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("db");
    let file = dir.path().join("sample.jsonl");
    let c = Collector::new(b"synthetic");
    let mut store = Store::open(&db, Source::Codex).unwrap();
    store.select_conversation_profile(dir.path());
    fs::write(&file, calls(&["first"])).unwrap();
    c.collect(&mut store, &file, NOW).unwrap();
    let revision = store.history_revision().unwrap();
    drop(store);
    let raw = rusqlite::Connection::open(&db).unwrap();
    raw.execute_batch(
        "DROP TABLE conversation_stale; DROP TABLE conversation_owners;
        ALTER TABLE conversation_events DROP COLUMN resolved;",
    )
    .unwrap();
    drop(raw);
    let original = fs::read(&db).unwrap();
    let mut reader = Store::read_only(&db, Source::Codex).unwrap();
    assert_eq!(tools(&mut reader, dir.path()), 1);
    drop(reader);
    assert_eq!(fs::read(&db).unwrap(), original);
    let mut store = Store::open(&db, Source::Codex).unwrap();
    assert_eq!(store.history_revision().unwrap(), revision);
    assert_eq!(tools(&mut store, dir.path()), 1);
    assert!(c.collect(&mut store, &file, NOW).unwrap().verified_bytes > 0);
    assert_eq!(tools(&mut store, dir.path()), 1);
    assert_eq!(c.collect(&mut store, &file, NOW).unwrap().verified_bytes, 0);
}
