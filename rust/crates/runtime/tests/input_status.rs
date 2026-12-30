//! Real folder discovery, read-only snapshots and retry after a failed pass.
use coderim_contracts::{Period, Profile, State};
use coderim_domain::periods::{Bounds, WeekStart};
use coderim_ingest::Source;
use coderim_runtime::history::{Error, History};
use coderim_storage::{Error as StorageError, Query, Store};
use jiff::tz::TimeZone;
use std::fs;

const NOW: i64 = 1_768_478_400_000;

fn log(tokens: i64) -> String {
    let usage =
        serde_json::json!({"input_tokens":tokens,"cached_input_tokens":0,"output_tokens":0});
    let m =
        serde_json::json!({"type":"session_meta","payload":{"id":"test-source","model":"gpt-5.5"}});
    let e = serde_json::json!({"timestamp":"2026-01-15T11:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":usage,"last_token_usage":usage}}});
    format!("{m}\n{e}\n")
}

#[test]
fn access_failures_survive_reopen_retry_and_scoped_clear() {
    for profile in [Profile::Mac, Profile::Windows] {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("preview");
        let path = base.join("records/codex.sqlite");
        let lost = root.path().join("missing");
        let good = root.path().join("inputs");
        fs::create_dir(&good).unwrap();
        let mut db = History::open(&base, Source::Codex, profile).unwrap();
        let bounds = Bounds::at(NOW, TimeZone::UTC, WeekStart::Monday).unwrap();
        let week = |db: &History| {
            db.project_with_coverage(bounds, &TimeZone::UTC)
                .unwrap()
                .1
                .and_then(|c| c.week)
        };
        let read = |state, expected| {
            let row =
                History::read_projection(&path, Source::Codex, profile, bounds, &TimeZone::UTC)
                    .unwrap();
            let usage = row.local_usage.unwrap();
            assert_eq!(usage.state, state);
            assert_eq!(usage.history_complete, Some(state == State::Ready));
            assert_eq!(usage.totals[&Period::Today].total(), expected);
            if profile == Profile::Mac {
                let h = row.history.unwrap();
                assert_eq!((h.state, h.total_tokens), (state, expected));
            }
        };
        assert!(
            !Store::read_only(&path, Source::Codex)
                .unwrap()
                .statistics()
                .unwrap()
                .scanned
        );
        let revision = db.store.history_revision().unwrap();
        let scan = db.refresh(std::slice::from_ref(&lost), NOW).unwrap();
        assert!(scan.incomplete);
        assert_eq!(db.store.history_revision().unwrap(), revision);
        read(State::Unavailable, 0);
        assert_eq!(week(&db), None);

        let original = good.join("sample.jsonl");
        fs::write(&original, log(1200)).unwrap();
        let roots = [lost.clone(), good.clone()];
        assert!(db.refresh(&roots, NOW).unwrap().incomplete);
        read(State::Partial, 1200);
        assert_eq!(week(&db), None);
        let stats = db.store.statistics().unwrap();
        assert_eq!(
            (stats.files, stats.unavailable, stats.scanned, stats.events),
            (1, 1, true, 1)
        );
        assert!(db.store.analyze(&Query::all(NOW)).unwrap().partial);
        let v = db.store.version().unwrap();
        assert_eq!(db.refresh(&roots, NOW).unwrap().parsed_bytes, 0);
        assert_eq!(db.store.version().unwrap(), v);
        assert!(db.rebuild_while(&roots, NOW, || true).is_err());
        assert_eq!(db.store.version().unwrap(), v);
        read(State::Partial, 1200);
        fs::create_dir(&lost).unwrap();
        assert!(!db.refresh(&roots, NOW).unwrap().incomplete);
        read(State::Ready, 1200);
        assert_eq!(week(&db), (profile == Profile::Mac).then_some([false; 7]));
        assert!(!db.store.analyze(&Query::all(NOW)).unwrap().partial);
        fs::rename(&original, lost.join("archived.jsonl")).unwrap();
        db.refresh(&roots, NOW).unwrap();
        read(State::Ready, 1200);
        let stats = db.store.statistics().unwrap();
        assert_eq!((stats.files, stats.unavailable, stats.events), (1, 0, 1));
        db.store.clear(NOW).unwrap();
        assert!(matches!(
            db.store.record_sources(v.epoch, 2, 1),
            Err(StorageError::Conflict)
        ));
        let stats = db.store.statistics().unwrap();
        assert_eq!((stats.files, stats.unavailable, stats.events), (1, 0, 0));
        assert!(matches!(
            db.refresh_while(&roots, NOW, || false),
            Err(Error::Storage(StorageError::Cancelled))
        ));
        read(State::Unavailable, 0);
    }
}

#[test]
fn a_damaged_claude_row_marks_only_the_day_of_detection() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("projects");
    fs::create_dir(&folder).unwrap();
    let row = serde_json::json!({
        "type":"assistant", "timestamp":"2026-01-14T03:00:00Z", "sessionId":"prior",
        "message":{"id":"sample", "role":"assistant", "model":"claude-sonnet-4-6",
            "usage":{"input_tokens":120,"output_tokens":20}}
    });
    fs::write(folder.join("session.jsonl"), format!("{row}\ninvalid\n")).unwrap();
    let mut db = History::open(root.path(), Source::Claude, Profile::Mac).unwrap();
    db.refresh(&[folder], NOW).unwrap();
    let bounds = Bounds::at(NOW, TimeZone::UTC, WeekStart::Monday).unwrap();
    let (provider, coverage) = db.project_with_coverage(bounds, &TimeZone::UTC).unwrap();
    assert_eq!(provider, db.project(bounds, &TimeZone::UTC).unwrap());
    let history = provider.history.unwrap();
    assert_eq!(history.state, State::Partial);
    assert_eq!(history.total_tokens, 140);
    let days = history.days.last_chunk::<7>().unwrap();
    assert_eq!((days[5].tokens, days[6].tokens), (140, 0));
    let coverage = coverage.unwrap();
    assert_eq!(coverage.periods, [true; 4]);
    assert_eq!(
        coverage.week,
        Some([false, false, false, false, false, false, true])
    );
}

#[test]
fn explicit_rebuild_is_atomic_when_one_corrected_file_is_incomplete() {
    let root = tempfile::tempdir().unwrap();
    let inputs = root.path().join("inputs");
    fs::create_dir(&inputs).unwrap();
    let path = inputs.join("source.jsonl");
    fs::write(&path, log(1200)).unwrap();
    let mut db = History::open(&root.path().join("preview"), Source::Codex, Profile::Mac).unwrap();
    let dirs = &[inputs];
    db.refresh(dirs, NOW).unwrap();
    let v = db.store.version().unwrap();
    fs::write(&path, format!("{}{{", log(700))).unwrap();
    assert!(db.rebuild_while(dirs, NOW, || true).is_err());
    assert_eq!(db.store.version().unwrap(), v);
    assert_eq!(
        db.store.analyze(&Query::all(NOW)).unwrap().usage.total(),
        1200
    );
    fs::write(&path, log(700)).unwrap();
    for _ in 0..2 {
        db.rebuild_while(dirs, NOW, || true).unwrap();
        assert_eq!(
            db.store.analyze(&Query::all(NOW)).unwrap().usage.total(),
            700
        );
        assert_eq!(db.store.statistics().unwrap().events, 1);
    }
}
