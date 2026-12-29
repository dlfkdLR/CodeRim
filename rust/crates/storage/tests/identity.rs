use coderim_ingest::{Platform, Source};
use coderim_storage::{Collector, Error, Progress, Query, SCHEMA, Store};
use rusqlite::{Connection, params};
use std::{fs, path::Path};

const NOW: i64 = 1_768_478_400_000;
const MESSAGE: &str = r#"{"type":"assistant","timestamp":"2026-01-15T11:15:04Z","sessionId":"parent","message":{"id":"event","model":"claude-sonnet-4-6","role":"assistant","usage":{"input_tokens":80,"output_tokens":20}}}
"#;

fn scan(platform: Platform) -> Collector<'static> {
    let mut c = Collector::new(&[11; 32]);
    c.platform = platform;
    c
}

#[test]
fn first_collection_pins_identity_across_restart_clear_and_fast_path() {
    for (bound, other) in [
        (Platform::Mac, Platform::Windows),
        (Platform::Windows, Platform::Mac),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("history.sqlite");
        let path = tmp.path().join("events.jsonl");
        fs::write(&path, MESSAGE).unwrap();
        let mut writer = Store::open(&db, Source::Claude).unwrap();
        let mut stale = Store::open(&db, Source::Claude).unwrap();
        assert!(stale.check_platform(other).is_ok());
        assert_eq!(
            scan(bound)
                .collect(&mut writer, &path, NOW)
                .unwrap()
                .changed,
            1
        );
        let v = writer.version().unwrap();
        // This handle was opened before another process bound the database.
        assert!(matches!(
            scan(other).collect(&mut stale, &path, NOW),
            Err(Error::PlatformMismatch)
        ));
        assert_eq!(stale.version().unwrap(), v);
        assert_eq!(stale.analyze(&Query::all(NOW)).unwrap().usage.total(), 100);
        drop(stale);
        drop(writer);
        let mut writer = Store::open(&db, Source::Claude).unwrap();
        assert!(matches!(
            scan(other).collect(&mut writer, &path, NOW),
            Err(Error::PlatformMismatch)
        ));
        assert_eq!(
            scan(bound)
                .collect(&mut writer, &path, NOW)
                .unwrap()
                .parsed_bytes,
            0
        );
        writer.clear(NOW).unwrap();
        drop(writer);
        fs::write(&path, MESSAGE.replace("11:15:04", "12:01:00")).unwrap();
        let mut reopened = Store::open(&db, Source::Claude).unwrap();
        assert!(matches!(
            scan(other).collect(&mut reopened, &path, NOW + 90_000),
            Err(Error::PlatformMismatch)
        ));
        assert_eq!(
            scan(bound)
                .collect(&mut reopened, &path, NOW + 90_000)
                .unwrap()
                .changed,
            0
        );
        assert_eq!(reopened.event_count().unwrap(), 0);
    }
}

#[test]
fn first_committed_batch_binds_even_when_no_tokens_but_abort_does_not() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("history.sqlite");
    let path = tmp.path().join("events.jsonl");
    fs::write(&path, b"{\"type\":\"system\"}\n").unwrap();
    let mut writer = Store::open(&db, Source::Claude).unwrap();
    assert!(matches!(
        scan(Platform::Windows).collect_with(&mut writer, &path, NOW, |step| {
            if step == Progress::Staged {
                Err(Error::Cancelled)
            } else {
                Ok(())
            }
        }),
        Err(Error::Cancelled)
    ));
    assert_eq!(writer.version().unwrap().revision, 0);
    assert_eq!(
        scan(Platform::Mac)
            .collect(&mut writer, &path, NOW)
            .unwrap()
            .changed,
        0
    );
    drop(writer);
    let writer = Store::open(&db, Source::Claude).unwrap();
    assert!(matches!(
        writer.check_platform(Platform::Windows),
        Err(Error::PlatformMismatch)
    ));
}

fn old(path: &Path, ids: &[&str], origin: Option<&str>) {
    let db = Connection::open(path).unwrap();
    db.execute_batch(include_str!("../src/schema.sql")).unwrap();
    db.execute(
        "INSERT INTO metadata(singleton,provider,revision) VALUES(1,'claude',7)",
        [],
    )
    .unwrap();
    for id in ids {
        db.execute("INSERT INTO excluded VALUES(?1)", [id]).unwrap();
    }
    if let Some(origin) = origin {
        db.execute(
            "INSERT INTO migrations VALUES(?1,?2,'digest',0)",
            params![origin, if origin == "macos" { 18 } else { 2 }],
        )
        .unwrap();
    }
}

#[test]
fn v1_read_only_stays_untouched_and_upgrade_preserves_exclusions_and_origin() {
    let a = "a".repeat(64);
    let b = "B".repeat(64);
    let cases = [
        (vec![a.as_str()], None, Some(Platform::Mac)),
        (vec![b.as_str()], None, Some(Platform::Windows)),
        (
            vec!["legacy-opaque"],
            Some("windows"),
            Some(Platform::Windows),
        ),
        (vec![], Some("macos"), Some(Platform::Mac)),
        (vec![a.as_str(), b.as_str()], None, None),
        (vec![b.as_str()], Some("macos"), None),
        (vec!["legacy-opaque"], None, None),
    ];
    for (ids, origin, bound) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("history.sqlite");
        old(&path, &ids, origin);
        let before = fs::read(&path).unwrap();
        {
            let reader = Store::read_only(&path, Source::Claude).unwrap();
            assert_eq!(reader.history_revision().unwrap(), 7);
            assert_eq!(reader.analyze(&Query::all(NOW)).unwrap().usage.total(), 0);
        }
        assert_eq!(before, fs::read(&path).unwrap());
        let store = Store::open(&path, Source::Claude).unwrap();
        assert_eq!(store.history_revision().unwrap(), 7);
        assert_eq!(store.import_counts().unwrap().1, ids.len() as u64);
        assert_eq!(
            store.check_platform(Platform::Mac).is_ok(),
            bound == Some(Platform::Mac)
        );
        assert_eq!(
            store.check_platform(Platform::Windows).is_ok(),
            bound == Some(Platform::Windows)
        );
        drop(store);
        let db = Connection::open(&path).unwrap();
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            SCHEMA
        );
    }
}

#[test]
fn invalid_v1_upgrade_rolls_back_new_columns_and_version() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("history.sqlite");
    old(&path, &[], None);
    Connection::open(&path)
        .unwrap()
        .execute("INSERT INTO legacy_counters VALUES('broken','{')", [])
        .unwrap();
    assert!(Store::open(&path, Source::Claude).is_err());
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM pragma_table_info('metadata') WHERE name='identity_platform'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        db.query_row("SELECT revision FROM metadata", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        7
    );
}

#[test]
fn v2_read_only_and_writer_upgrade_preserve_the_original_inventory_and_unowned_rows() {
    for with_inventory in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v2.sqlite");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(include_str!("../src/schema.sql")).unwrap();
        db.execute_batch(
            "INSERT INTO metadata(singleton,provider,epoch,revision,cutoff_ms) VALUES(1,'codex',3,7,4000);
             INSERT INTO migrations VALUES('macos',18,'synthetic',0);
             INSERT INTO excluded VALUES('removed');
             INSERT INTO events(id,at,input,cached,output,position)
               VALUES('legacy',9000,120,30,10,0);").unwrap();
        db.execute_batch(include_str!("../src/history_v2.sql"))
            .unwrap();
        if with_inventory {
            db.execute_batch(
                "CREATE TABLE source_inventory(singleton INTEGER PRIMARY KEY, files INTEGER, unavailable INTEGER);
                 INSERT INTO source_inventory VALUES(1,8,1);"
            ).unwrap();
        }
        drop(db);
        let bytes = fs::read(&path).unwrap();
        for read_only in [true, false] {
            let mut store = if read_only {
                Store::read_only(&path, Source::Codex)
            } else {
                Store::open(&path, Source::Codex)
            }
            .unwrap();
            if !read_only {
                scan(Platform::Mac)
                    .rebuild_with(&mut store, &[], NOW, |_| Ok(()))
                    .unwrap();
            }
            let version = store.version().unwrap();
            assert_eq!(
                (version.epoch, version.cutoff_ms, version.revision),
                (3, Some(4000), 7)
            );
            assert_eq!(store.history_revision().unwrap(), 7);
            assert_eq!(store.import_counts().unwrap().1, 1);
            let stats = store.statistics().unwrap();
            assert_eq!(stats.scanned, with_inventory);
            assert_eq!(
                (stats.files, stats.unavailable),
                if with_inventory { (8, 1) } else { (0, 0) }
            );
            assert_eq!(store.analyze(&Query::all(NOW)).unwrap().usage.total(), 130);
            assert!(store.check_platform(Platform::Mac).is_ok());
            assert!(matches!(
                store.check_platform(Platform::Windows),
                Err(Error::PlatformMismatch)
            ));
            drop(store);
            if read_only {
                assert_eq!(fs::read(&path).unwrap(), bytes);
            }
        }
        let db = Connection::open(&path).unwrap();
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            3
        );
        assert_eq!(
            db.query_row("SELECT native_source FROM events", [], |row| row
                .get::<_, Option<i64>>(0))
                .unwrap(),
            None
        );
    }
}

#[test]
fn v2_upgrade_error_is_atomic_even_with_existing_partial_projections() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v2.sqlite");
    old(&path, &[], Some("windows"));
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../src/history_v2.sql"))
        .unwrap();
    db.execute_batch("CREATE TABLE native_events(incompatible INTEGER);")
        .unwrap();
    drop(db);
    assert!(Store::open(&path, Source::Claude).is_err());
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name='native_sources'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM pragma_table_info('events') WHERE name='native_source'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
}
