//! Regressions from the original Swift 2.1.41 collector. compare_swift.py
//! regenerates the source databases on macOS. The stable checkpoint and event
//! projection here also exercise the same resume path on Windows and Linux.
use coderim_domain::{
    Usage,
    periods::{Bounds, Quality, WeekStart},
};
use coderim_ingest::{Platform, Source};
use coderim_migration::{Error, Input, Preview, prepare, rollback};
use coderim_storage::{Collector, Error as StoreError, Progress, Query, Store};
use jiff::tz::TimeZone;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::PathBuf};

const NOW: i64 = 1_768_478_400_000;
const SCHEMA: &str = include_str!("../../../compat/baseline/macos/schema.sql");
const PREFIX: &str = r#"{"type":"session_meta","timestamp":"2026-01-15T03:00:00Z","payload":{"id":"synthetic-session","model":"gpt-5.6","cwd":"/synthetic/alfa"}}
{"type":"event_msg","timestamp":"2026-01-15T03:00:01.123900Z","ordinal":1,"payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":30,"output_tokens":5},"total_token_usage":{"input_tokens":100,"cached_input_tokens":30,"output_tokens":5}}}}
"#;
const DELTA: &str = r#"{"type":"event_msg","timestamp":"2026-01-15T03:00:01.123950Z","ordinal":2,"payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":20,"cached_input_tokens":5,"output_tokens":10},"total_token_usage":{"input_tokens":120,"cached_input_tokens":35,"output_tokens":15}}}}
"#;
const ENRICH: &str = r#"{"type":"event_msg","timestamp":"2026-01-15T03:00:02Z","ordinal":2,"payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":30,"output_tokens":5,"cache_write_input_tokens":10},"total_token_usage":{"input_tokens":100,"cached_input_tokens":30,"output_tokens":5,"cache_write_input_tokens":10}}}}
"#;
const SESSION: &str = "c8462315c9a7e5a4901034b3643d119cc92c239f5b6b2ed3fb9bb45878b3f86d";
const PROJECT: &str = "f7ed2695724a3bb1f2b6c79f837e64ffd8d7cd5ee1a97d8694f5a439c2915a18";
const EVENT: &str = "9351f205304142c9296a1bfad32178a3fda7a12419134d57c88e1ea029a50b55";
const FINGERPRINT: &str = "v2:7e2ea92d54bcce00b909306c88a12732e4495e7623f4e050dc357f4b71dc9f77";

fn bounds() -> Bounds {
    Bounds::at(NOW, TimeZone::UTC, WeekStart::Monday).unwrap()
}

struct Fixture {
    tmp: tempfile::TempDir,
    root: PathBuf,
    source: String,
    log: PathBuf,
    key: Vec<u8>,
}
impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("preview");
        let key: Vec<u8> = (0..32).collect();
        let log = tmp.path().join("session.jsonl");
        assert_eq!(PREFIX.len(), 422);
        fs::write(&log, PREFIX).unwrap();
        let source = format!(
            "{:x}",
            Sha256::digest(log.canonicalize().unwrap().to_str().unwrap().as_bytes())
        );
        fs::write(tmp.path().join("CodexMeter.sqlite.fingerprint-key"), &key).unwrap();
        let db = Connection::open(tmp.path().join("CodexMeter.sqlite")).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db.execute_batch(
            "INSERT INTO app_metadata VALUES('data_epoch','5'),('import_cutoff','1766188800.0')",
        )
        .unwrap();
        db.execute(
            "INSERT INTO session_metadata VALUES(?1,NULL,?2,'alfa',1768446000,0,0)",
            params![SESSION, PROJECT],
        )
        .unwrap();
        db.execute("INSERT INTO usage_events VALUES(?1,1768446001.1239,?2,'gpt-5.6',?3,100,30,5,?4,0,138,NULL,0)",params![EVENT,SESSION,PROJECT,source]).unwrap();
        db.execute(
            "INSERT INTO session_counters VALUES(?1,100,30,5,'exact',1768446001.1239,NULL)",
            [SESSION],
        )
        .unwrap();
        db.execute("INSERT INTO parsing_state VALUES(?1,'synthetic',0,422,?2,0,'gpt-5.6',?3,0,0,422,0,?4,0,1768446000,NULL,1,NULL,'alfa',0)",
            params![source,SESSION,PROJECT,FINGERPRINT]).unwrap();
        Self {
            tmp,
            root,
            source,
            log,
            key,
        }
    }
    fn edit(&self, sql: &str) {
        Connection::open(self.tmp.path().join("CodexMeter.sqlite"))
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    }
    fn preview(&self) -> Result<Preview, Error> {
        prepare(
            &Input::from_directory(self.tmp.path())?,
            &self.root,
            bounds(),
        )
    }
    fn open(&self) -> Store {
        Store::open(&self.root.join("records/codex.sqlite"), Source::Codex).unwrap()
    }
    fn activate(&self) -> Store {
        self.preview().unwrap().activate().unwrap();
        self.open()
    }
    fn append(&self, row: &str) {
        fs::OpenOptions::new()
            .append(true)
            .open(&self.log)
            .unwrap()
            .write_all(row.as_bytes())
            .unwrap()
    }
    fn collector(&self) -> Collector<'_> {
        let mut collector = Collector::new(&self.key);
        collector.platform = Platform::Mac;
        collector
    }
}

#[test]
fn authenticated_legacy_cursor_resumes_within_same_millisecond() {
    let case = Fixture::new();
    let mut store = case.activate();
    let saved = store.cursor(&case.source).unwrap().unwrap().checkpoint;
    assert_eq!(
        saved.normalization.last_observed_ms,
        Some(1_768_446_001_123)
    );
    assert_eq!(saved.normalization.last_sub_ms_ns, 900_000);
    assert_eq!(saved.last_event.unwrap().id, EVENT);
    case.append(DELTA);
    let scan = case
        .collector()
        .collect(&mut store, &case.log, NOW)
        .unwrap();
    assert_eq!(
        (scan.verified_bytes, scan.parsed_bytes, scan.changed),
        (422, DELTA.len() as u64, 1)
    );
    assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 135);
    assert!(!store.summary(bounds()).unwrap().has_evidence);
    drop(store);
    let mut reopened = case.open();
    assert_eq!(
        case.collector()
            .collect(&mut reopened, &case.log, NOW)
            .unwrap()
            .parsed_bytes,
        0
    );
    assert_eq!(
        reopened
            .cursor(&case.source)
            .unwrap()
            .unwrap()
            .checkpoint
            .normalization
            .last_sub_ms_ns,
        950_000
    );
    drop(reopened);
    assert!(matches!(rollback(&case.root), Err(Error::RecoveryRequired)));
}

#[test]
fn no_usage_change_allows_rollback_but_cache_write_enrichment_does_not() {
    for enrich in [false, true] {
        let case = Fixture::new();
        let mut db = case.activate();
        let before = db.history_revision().unwrap();
        if enrich {
            case.append(ENRICH);
        }
        let scan = case.collector().collect(&mut db, &case.log, NOW).unwrap();
        assert_eq!(scan.changed, u64::from(enrich));
        assert!(db.version().unwrap().revision > before);
        assert_eq!(db.history_revision().unwrap() != before, enrich);
        let total = db.summary(bounds()).unwrap().totals[3];
        assert_eq!(total.total(), 105);
        assert_eq!(total.cache_write, enrich.then_some(10));
        let estimate = db.analyze(&Query::all(NOW)).unwrap().cost;
        assert_eq!(estimate.excluded_tokens, if enrich { 0 } else { 105 });
        assert_eq!(
            estimate.subtotal.map(|v| v.nanos()),
            enrich.then_some(402_000)
        );
        drop(db);
        let result = rollback(&case.root);
        if enrich {
            assert!(matches!(result, Err(Error::RecoveryRequired)));
        } else {
            assert!(result.unwrap().join("records/codex.sqlite").is_file());
        }
    }
}

#[test]
fn midnight_and_publication_cutoffs_use_the_actual_instant() {
    let case = Fixture::new();
    case.edit("UPDATE usage_events SET occurred_at=1768435199.9999;
        INSERT INTO usage_events(event_key,occurred_at,input_tokens,cached_input_tokens,output_tokens,
            source_path,source_generation,source_position)
        VALUES('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',1768478400.0001,
            15,0,5,'other',1,0);
        UPDATE usage_events SET session_id=(SELECT session_id FROM session_metadata)");
    let preview = case.preview().unwrap();
    let report = &preview.report().comparisons[0];
    assert_eq!(report.before, report.after);
    assert_eq!(
        report.before.summary.totals.map(Usage::total),
        [0, 105, 105, 105]
    );
    preview.activate().unwrap();
    let store = case.open();
    assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 105);
    assert_eq!(store.analyze(&Query::all(NOW)).unwrap().usage.total(), 105);
    let mut yesterday = Query::all(bounds().today - 1);
    yesterday.from_ms = bounds().today - 86_400_000;
    assert_eq!(store.analyze(&yesterday).unwrap().usage.total(), 0);
    assert_eq!(
        store
            .analyze_closed_bucket(&yesterday)
            .unwrap()
            .usage
            .total(),
        105
    );
    assert_eq!(store.session_totals(NOW).unwrap()[SESSION].tokens, 105);
    assert_eq!(store.session_totals(NOW + 1).unwrap()[SESSION].tokens, 125);
    let next = Bounds {
        now_ms: NOW + 1,
        ..bounds()
    };
    assert_eq!(
        store.summary(next).unwrap().totals.map(Usage::total),
        [20, 125, 125, 125]
    );
    assert_eq!(
        store.analyze(&Query::all(NOW + 1)).unwrap().usage.total(),
        125
    );
}

#[test]
fn restored_cutoff_admits_later_fraction_and_clear_remains_monotonic() {
    let case = Fixture::new();
    case.edit("UPDATE app_metadata SET value='1768446001.1238' WHERE key='import_cutoff'");
    let mut store = case.activate();
    assert_eq!(store.version().unwrap().cutoff_ms, Some(1_768_446_001_123));
    assert_eq!(store.cutoff_sub_ms_ns().unwrap(), 800_000);
    assert_eq!(store.event_count().unwrap(), 1);
    store.invalidate_checkpoints().unwrap();
    case.collector()
        .collect(&mut store, &case.log, NOW)
        .unwrap();
    assert_eq!(store.event_count().unwrap(), 1);
    store.clear(1_768_446_001_122).unwrap();
    assert_eq!(store.cutoff_sub_ms_ns().unwrap(), 800_000);
    store.clear(1_768_446_001_123).unwrap();
    assert_eq!(store.cutoff_sub_ms_ns().unwrap(), 999_999);
    case.append(DELTA);
    case.collector()
        .collect(&mut store, &case.log, NOW)
        .unwrap();
    assert_eq!(store.event_count().unwrap(), 0);
}

#[test]
fn streamed_claude_exclusion_and_new_response_can_share_a_millisecond() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("preview");
    let db = Connection::open(tmp.path().join("Claude.sqlite")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch("INSERT INTO app_metadata VALUES('import_cutoff','1768446001.123')")
        .unwrap();
    drop(db);
    prepare(&Input::from_directory(tmp.path()).unwrap(), &root, bounds())
        .unwrap()
        .activate()
        .unwrap();
    let mut store = Store::open(&root.join("records/claude.sqlite"), Source::Claude).unwrap();
    let path = tmp.path().join("response.jsonl");
    let rows = r#"{"type":"assistant","timestamp":"2026-01-15T03:00:01.123000Z","sessionId":"p","message":{"id":"blocked","role":"assistant","model":"claude-sonnet-4-6"}}
{"type":"assistant","timestamp":"2026-01-15T03:00:01.123100Z","sessionId":"p","message":{"id":"blocked","role":"assistant","model":"claude-sonnet-4-6","usage":{"input_tokens":100,"output_tokens":55}}}
{"type":"assistant","timestamp":"2026-01-15T03:00:01.123101Z","sessionId":"p","message":{"id":"new","role":"assistant","model":"claude-sonnet-4-6","usage":{"input_tokens":10,"output_tokens":5}}}
"#;
    fs::write(&path, rows).unwrap();
    let mut read = Collector::new(&[11; 32]);
    read.platform = Platform::Mac;
    read.lines_per_batch = 1;
    read.collect(&mut store, &path, NOW).unwrap();
    assert_eq!(store.import_counts().unwrap().1, 1);
    assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 15);
    assert_eq!(store.event_count().unwrap(), 1);
}

#[test]
fn partial_high_water_is_retained_but_invalid_event_splits_are_rejected() {
    let case = Fixture::new();
    case.edit("UPDATE session_counters SET quality='partial', cache_write_input_tokens=100");
    let mut store = case.activate();
    let summary = store.summary(bounds()).unwrap();
    assert_eq!(summary.quality, Quality::Partial);
    assert!(summary.has_evidence);
    let c = store
        .cursor(&case.source)
        .unwrap()
        .unwrap()
        .checkpoint
        .normalization;
    assert_eq!(c.high_water.unwrap().cache_write, Some(100));
    assert!(c.partial);
    assert_eq!(summary.totals[3].total(), 105);
    assert!(store.analyze(&Query::all(NOW)).unwrap().partial);
    store.clear(NOW).unwrap();
    assert!(!store.summary(bounds()).unwrap().has_evidence);

    for sql in [
        "UPDATE session_counters SET cache_write_input_tokens=100",
        "UPDATE session_counters SET quality='partial',cached_input_tokens=-1",
        "UPDATE usage_events SET cache_write_input_tokens=100",
    ] {
        let case = Fixture::new();
        case.edit(sql);
        assert!(matches!(case.preview(), Err(Error::Invalid)));
        assert!(!case.root.join("records").exists());
    }
}

#[test]
fn dated_and_undated_legacy_evidence_keep_their_original_scope() {
    for (extra, quality) in [
        (
            "INSERT INTO app_metadata VALUES('partial_source_quality:test','1')",
            Quality::Partial,
        ),
        (
            "UPDATE session_counters SET last_observed_at=NULL,quality='partial'",
            Quality::Partial,
        ),
        (
            "INSERT INTO app_metadata VALUES('legacy_partial_quality','1')",
            Quality::Partial,
        ),
        (
            "INSERT INTO app_metadata VALUES('legacy_partial_quality','1'),('legacy_partial_quality_through','1767002460')",
            Quality::Exact,
        ),
        (
            "UPDATE session_counters SET last_observed_at=1767002460,quality='partial'",
            Quality::Exact,
        ),
        (
            "INSERT INTO analytics_backfill_sources VALUES('missing-source')",
            Quality::Exact,
        ),
    ] {
        let case = Fixture::new();
        case.edit(extra);
        let store = case.activate();
        let summary = store.summary(bounds()).unwrap();
        assert_eq!(summary.quality, quality, "{extra}");
        assert!(summary.has_evidence);
        assert!(store.analyze(&Query::all(NOW)).unwrap().partial);
    }
}

#[test]
fn interrupted_backfill_resumes_at_committed_line_and_clears_only_on_completion() {
    let case = Fixture::new();
    case.edit(
        "UPDATE usage_events SET model=NULL;
        INSERT INTO analytics_backfill_sources SELECT source_path FROM parsing_state",
    );
    let mut store = case.activate();
    let mut collector = case.collector();
    collector.lines_per_batch = 1;
    assert!(store.summary(bounds()).unwrap().has_evidence);
    assert!(matches!(
        collector.collect_with(&mut store, &case.log, NOW, |stage| {
            if stage == Progress::AfterCommit {
                Err(StoreError::Cancelled)
            } else {
                Ok(())
            }
        }),
        Err(StoreError::Cancelled)
    ));
    drop(store);
    let mut store = case.open();
    assert!(store.summary(bounds()).unwrap().has_evidence);
    let scan = collector.collect(&mut store, &case.log, NOW).unwrap();
    assert_eq!(scan.verified_bytes, 138);
    assert_eq!(scan.parsed_bytes, 422 - 138);
    assert_eq!(scan.changed, 1);
    assert_eq!(store.event_count().unwrap(), 1);
    assert!(!store.summary(bounds()).unwrap().has_evidence);
    store
        .visit_events(|event| {
            assert_eq!(event.model.as_deref(), Some("gpt-5.6"));
            assert_eq!(event.id, EVENT);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        collector
            .collect(&mut store, &case.log, NOW)
            .unwrap()
            .parsed_bytes,
        0
    );
}

#[test]
fn a_replaced_database_with_the_same_revision_never_rolls_back() {
    let a = Fixture::new();
    let b = Fixture::new();
    let first = a.activate();
    let second = b.activate();
    assert_eq!(first.version().unwrap(), second.version().unwrap());
    assert_ne!(
        first.activation_id().unwrap(),
        second.activation_id().unwrap()
    );
    drop((first, second));
    fs::copy(
        b.root.join("records/codex.sqlite"),
        a.root.join("records/codex.sqlite"),
    )
    .unwrap();
    assert!(matches!(rollback(&a.root), Err(Error::RecoveryRequired)));
    assert!(a.root.join("records/codex.sqlite").is_file());
}

#[test]
fn epoch_and_activation_marker_must_match_even_if_revision_survives() {
    let case = Fixture::new();
    drop(case.activate());
    let db = Connection::open(case.root.join("records/codex.sqlite")).unwrap();
    db.execute("UPDATE metadata SET epoch=epoch+1", []).unwrap();
    drop(db);
    assert!(matches!(rollback(&case.root), Err(Error::RecoveryRequired)));
}

#[test]
fn legacy_rollback_receipt_can_still_deactivate_an_unmodified_v1_history() {
    let tmp = tempfile::tempdir().unwrap();
    let records = tmp.path().join("records");
    fs::create_dir(&records).unwrap();
    let db = Connection::open(records.join("codex.sqlite")).unwrap();
    db.execute_batch(include_str!("../../storage/src/schema.sql"))
        .unwrap();
    db.execute(
        "INSERT INTO metadata(singleton,provider,revision) VALUES(1,'codex',7)",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO migrations VALUES('macos',18,'synthetic',0)",
        [],
    )
    .unwrap();
    drop(db);
    fs::write(
        records.join("migration.json"),
        r#"{"format":1,"revisions":[["codex",7]]}"#,
    )
    .unwrap();
    let moved = rollback(tmp.path()).unwrap();
    assert!(moved.join("records/codex.sqlite").is_file());
}

#[test]
fn partial_evidence_and_images_respect_the_same_fractional_clear_boundary() {
    let case = Fixture::new();
    case.edit(
        "UPDATE app_metadata SET value='1768446001.1238' WHERE key='import_cutoff';
        INSERT INTO partial_evidence VALUES('old',0,1768446001.1239)",
    );
    let mut store = case.activate();
    assert_eq!(store.summary(bounds()).unwrap().quality, Quality::Partial);
    let row = |suffix: &str, ordinal: usize| {
        format!(
            "{{\"type\":\"response_item\",\"timestamp\":\"2026-01-15T03:00:01.{suffix}Z\",\"ordinal\":{ordinal},\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_image\"}}]}}}}\n"
        )
    };
    case.append(&row("123800", 1));
    case.append(&row("123801", 2));
    case.collector()
        .collect(&mut store, &case.log, NOW)
        .unwrap();
    assert_eq!(store.statistics().unwrap().images, 1);
    assert_eq!(
        store
            .analyze(&Query::all(1_768_446_001_123))
            .unwrap()
            .images,
        0
    );
    assert_eq!(
        store
            .analyze(&Query::all(1_768_446_001_124))
            .unwrap()
            .images,
        1
    );
    assert!(matches!(rollback(&case.root), Err(Error::RecoveryRequired)));
}

#[test]
fn exact_millisecond_round_trips_through_the_swift_epoch() {
    let case = Fixture::new();
    // .123000 in the original Swift JSONL can be serialized as .1230001
    // after Foundation adds the 2001 epoch. The next microsecond is future.
    case.edit("UPDATE usage_events SET occurred_at=1768446001.1230001;
        INSERT INTO usage_events(event_key,occurred_at,input_tokens,cached_input_tokens,output_tokens,
            source_path,source_generation,source_position)
        VALUES('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',1768446001.123001,15,0,5,'other',1,0)");
    let now = Bounds::at(1_768_446_001_123, TimeZone::UTC, WeekStart::Monday).unwrap();
    let view = prepare(
        &Input::from_directory(case.tmp.path()).unwrap(),
        &case.root,
        now,
    )
    .unwrap();
    assert_eq!(
        view.report().comparisons[0].before.summary.totals[0].total(),
        105
    );
    let db = view.open(Source::Codex).unwrap();
    assert_eq!(db.summary(now).unwrap().totals[0].total(), 105);
    assert_eq!(
        db.summary(Bounds {
            now_ms: now.now_ms + 1,
            ..now
        })
        .unwrap()
        .totals[0]
            .total(),
        125
    );
}

#[test]
fn a_rotated_head_matching_an_imported_turn_without_last_is_only_progress() {
    let case = Fixture::new();
    let mut store = case.activate();
    let initial = store.history_revision().unwrap();
    let sparse = case.tmp.path().join("copy.jsonl");
    let mut record: serde_json::Value =
        serde_json::from_str(PREFIX.lines().nth(1).unwrap()).unwrap();
    record["payload"]["info"]
        .as_object_mut()
        .unwrap()
        .remove("last_token_usage");
    fs::write(
        &sparse,
        format!("{}\n{record}\n", PREFIX.lines().next().unwrap()),
    )
    .unwrap();
    let first = store.summary(bounds()).unwrap();
    let scan = case.collector().collect(&mut store, &sparse, NOW).unwrap();
    assert_eq!(scan.changed, 0);
    assert_eq!(store.summary(bounds()).unwrap(), first);
    assert_eq!(store.history_revision().unwrap(), initial);
    drop(store);
    rollback(&case.root).unwrap();
}

#[test]
fn confirmed_rotated_increment_never_hides_a_concurrent_semantic_change() {
    use coderim_ingest::{Checkpoint, Context, read_batch_for};
    for extra in ["", "{\"type\":\"session_meta\"}\n"] {
        let case = Fixture::new();
        let full = format!("{PREFIX}{DELTA}");
        let batch = read_batch_for(
            &mut full.as_bytes(),
            &Checkpoint::default(),
            &Context {
                source: Source::Codex,
                filename: case.log.to_str().unwrap(),
                project_key: &case.key,
                cutoff_ms: None,
                now_ms: NOW,
            },
            100,
            Platform::Mac,
        )
        .unwrap();
        let last = &batch.events[1];
        Connection::open(case.tmp.path().join("CodexMeter.sqlite")).unwrap().execute(
            "INSERT INTO usage_events VALUES(?1,1768446001.12395,?2,'gpt-5.6',?3,20,5,10,?4,0,422,NULL,0)",
            params![last.id,SESSION,PROJECT,case.source],
        ).unwrap();
        let mut store = case.activate();
        let before = store.history_revision().unwrap();
        let log = case.tmp.path().join("rotated.jsonl");
        fs::write(
            &log,
            format!("{}\n{DELTA}{extra}", PREFIX.lines().next().unwrap()),
        )
        .unwrap();
        let scan = case.collector().collect(&mut store, &log, NOW).unwrap();
        assert_eq!(scan.changed, 0);
        assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 135);
        assert_eq!(
            store.history_revision().unwrap() != before,
            !extra.is_empty()
        );
        drop(store);
        let result = rollback(&case.root);
        if extra.is_empty() {
            result.unwrap();
        } else {
            assert!(matches!(result, Err(Error::RecoveryRequired)));
        }
    }
}
