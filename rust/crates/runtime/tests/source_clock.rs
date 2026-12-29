//! Use a fixed clock for the collector, period projector and Mac v1 reader.
use coderim_contracts::{Profile, State, read_snapshot};
use coderim_domain::periods::{Bounds, WeekStart};
use coderim_ingest::Source;
use coderim_runtime::history::{History, publish};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::json;
use std::fs;

const NOW: i64 = 1_768_478_400_000;
fn clock(ms: i64) -> Timestamp {
    Timestamp::from_millisecond(ms).unwrap()
}
fn bounds(ms: i64) -> Bounds {
    Bounds::at(ms, TimeZone::UTC, WeekStart::Monday).unwrap()
}
fn log(ms: i64) -> String {
    let m = json!({"type":"session_meta","payload":{"id":"session","model":"gpt-5.5"}});
    let usage = json!({"input_tokens":1000,"cached_input_tokens":400,"output_tokens":200});
    let e = json!({"timestamp":clock(ms).to_string(),"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":usage,"last_token_usage":usage}}});
    format!("{m}\n{e}\n")
}

#[test]
fn idle_logs_use_last_success_even_across_reopen_and_republication() {
    for age in [3, 270, 330, 600] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let public = root.join("snapshot.json");
        let source = root.join("logs");
        fs::create_dir(&source).unwrap();
        let path = source.join("data.jsonl");
        let event_ms = NOW - age * 1000;
        fs::write(&path, log(event_ms)).unwrap();
        let dirs = &[source];
        for checked in [NOW, NOW + 600_000] {
            let mut db = History::open(root, Source::Codex, Profile::Mac).unwrap();
            let scan = db.refresh(dirs, checked).unwrap();
            assert_eq!(scan.parsed_bytes == 0, checked != NOW);
            assert_eq!(db.store.statistics().unwrap().latest_ms, Some(event_ms));
            drop(db);
            let db = History::open(root, Source::Codex, Profile::Mac).unwrap();
            let projection = db.project(bounds(checked + 1000), &TimeZone::UTC).unwrap();
            let usage = projection.local_usage.as_ref().unwrap();
            assert_eq!(usage.updated_at, Some(clock(checked)));
            assert_eq!(usage.periods_as_of, clock(checked + 1000));
            assert_eq!(
                usage.totals[&coderim_contracts::Period::Today].total(),
                1200
            );
            for seconds in [1, 299, 300, 301, 601] {
                let now = clock(checked + seconds * 1000);
                publish(&public, Profile::Mac, vec![projection.clone()], now).unwrap();
                let snap = read_snapshot(&public, Profile::Mac).unwrap().evaluated(
                    Profile::Mac,
                    now,
                    &TimeZone::UTC,
                );
                assert_eq!(snap.generated_at, now);
                assert_eq!(
                    snap.providers[0].local_usage.as_ref().unwrap().state,
                    if seconds <= 300 {
                        State::Ready
                    } else {
                        State::Stale
                    }
                );
            }
        }
        fs::remove_file(&path).unwrap();
        let mut db = History::open(root, Source::Codex, Profile::Mac).unwrap();
        db.refresh(dirs, NOW + 1_200_000).unwrap();
        let row = db.project(bounds(NOW + 1_200_000), &TimeZone::UTC).unwrap();
        assert_eq!(
            row.local_usage.unwrap().updated_at,
            Some(clock(NOW + 600_000))
        );
    }
}

#[test]
fn clocks_follow_the_selected_profile_and_ignore_failed_and_late_confirmations() {
    use coderim_storage::Error;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let a = root.join("profile-a");
    let b = root.join("profile-b");
    fs::create_dir(&a).unwrap();
    let file = a.join("a.jsonl");
    fs::write(&file, log(NOW - 330_000)).unwrap();
    let mut db = History::open(root, Source::Codex, Profile::Mac).unwrap();
    db.store.select_conversation_profile(&a);
    let folders = std::slice::from_ref(&a);
    db.refresh(folders, NOW).unwrap();
    let checked = |db: &History| {
        db.project(bounds(NOW + 30_000), &TimeZone::UTC)
            .unwrap()
            .local_usage
            .unwrap()
            .updated_at
    };
    assert_eq!(checked(&db), Some(clock(NOW)));
    db.store.select_conversation_profile(&b);
    assert_eq!(checked(&db), None);
    db.store.select_conversation_profile(&a);
    assert_eq!(checked(&db), Some(clock(NOW)));
    assert!(
        db.refresh(&[a.clone(), b.clone()], NOW + 5_000)
            .unwrap()
            .incomplete
    );
    let usage = db
        .project(bounds(NOW + 10_000), &TimeZone::UTC)
        .unwrap()
        .local_usage
        .unwrap();
    assert_eq!(
        (usage.state, usage.updated_at, usage.history_complete),
        (State::Partial, Some(clock(NOW)), Some(false))
    );
    let (_, ticket) = db
        .stage_scan(folders, NOW + 12_000, false, || true)
        .unwrap();
    assert_eq!(checked(&db), Some(clock(NOW)));
    assert!(matches!(
        db.store
            .record_source_check(ticket.unwrap(), NOW + 12_000, || false),
        Err(Error::Cancelled)
    ));
    assert_eq!(checked(&db), Some(clock(NOW)));
    db.rebuild_while(folders, NOW + 18_000, || true).unwrap();
    assert_eq!(checked(&db), Some(clock(NOW + 18_000)));
    let (_, ticket) = db
        .stage_scan(folders, NOW + 20_000, false, || true)
        .unwrap();
    db.store.clear(NOW + 21_000).unwrap();
    assert!(matches!(
        db.store
            .record_source_check(ticket.unwrap(), NOW + 22_000, || true),
        Err(Error::Conflict)
    ));
    assert_eq!(checked(&db), None);
    db.store.select_conversation_profile(&b);
    assert_eq!(checked(&db), None);
}

#[test]
fn legacy_event_is_frozen_before_partial_import_and_never_promoted_by_projection() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let logs = root.join("logs");
    fs::create_dir(&logs).unwrap();
    let first = NOW - 600_000;
    fs::write(logs.join("legacy.jsonl"), log(first)).unwrap();
    let mut db = History::open(root, Source::Codex, Profile::Mac).unwrap();
    db.refresh(std::slice::from_ref(&logs), NOW).unwrap();
    drop(db);
    let path = root.join("records/codex.sqlite");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE source_checks")
        .unwrap();
    let project = |at| {
        History::read_projection(
            &path,
            Source::Codex,
            Profile::Mac,
            bounds(at),
            &TimeZone::UTC,
        )
        .unwrap()
        .local_usage
        .unwrap()
    };
    assert_eq!(project(NOW + 500).updated_at, Some(clock(first)));
    fs::write(
        logs.join("more.jsonl"),
        log(NOW).replace("session\"", "other\""),
    )
    .unwrap();
    let mut db = History::open(root, Source::Codex, Profile::Mac).unwrap();
    db.refresh(&[logs.clone(), root.join("inaccessible")], NOW + 1000)
        .unwrap();
    assert_eq!(db.store.statistics().unwrap().latest_ms, Some(NOW));
    let failed = project(NOW + 2_000);
    assert_eq!(
        (failed.state, failed.updated_at),
        (State::Partial, Some(clock(first)))
    );
    db.refresh(std::slice::from_ref(&logs), NOW + 3_000)
        .unwrap();
    assert_eq!(project(NOW + 40_000).updated_at, Some(clock(NOW + 3_000)));
    let tomorrow = project(NOW + 86_400_000);
    assert_eq!(tomorrow.updated_at, Some(clock(NOW + 3_000)));
    assert_eq!(
        tomorrow.totals[&coderim_contracts::Period::Today].total(),
        0
    );
    assert_eq!(tomorrow.state, State::Ready);
    assert_eq!(
        tomorrow.totals[&coderim_contracts::Period::AllTime].total(),
        2400
    );
    let local = db
        .project(
            Bounds::at(
                NOW + 3_000,
                TimeZone::get("Asia/Seoul").unwrap(),
                WeekStart::Sunday,
            )
            .unwrap(),
            &TimeZone::get("Asia/Seoul").unwrap(),
        )
        .unwrap()
        .local_usage
        .unwrap();
    assert_eq!(local.updated_at, Some(clock(NOW + 3_000)));
    assert_eq!(local.time_zone_identifier, "Asia/Seoul");
}

#[test]
fn successful_check_preserves_partial_history_and_distinguishes_zero_from_unavailable() {
    let temp = tempfile::tempdir().unwrap();
    let logs = temp.path().join("logs");
    fs::create_dir(&logs).unwrap();
    let mut db = History::open(temp.path(), Source::Codex, Profile::Mac).unwrap();
    let files = std::slice::from_ref(&logs);
    db.refresh(files, NOW).unwrap();
    let project = |db: &History| {
        db.project(bounds(NOW + 30_000), &TimeZone::UTC)
            .unwrap()
            .local_usage
            .unwrap()
    };
    let unknown = project(&db);
    assert_eq!(
        (unknown.state, unknown.updated_at),
        (State::Unavailable, None)
    );
    fs::write(logs.join("data.jsonl"), log(NOW - 86_400_000)).unwrap();
    db.refresh(files, NOW + 1_000).unwrap();
    let zero = project(&db);
    assert_eq!(
        (zero.state, zero.updated_at),
        (State::Ready, Some(clock(NOW + 1_000)))
    );
    assert_eq!(zero.totals[&coderim_contracts::Period::Today].total(), 0);
    let mut tx = db.store.begin(db.store.version().unwrap()).unwrap();
    tx.evidence(
        "synthetic",
        &coderim_ingest::Evidence {
            position: 0,
            occurred_ms: NOW,
            sub_ms_ns: 0,
            reason: "prior interval could not be verified".into(),
        },
    )
    .unwrap();
    tx.commit().unwrap();
    db.refresh(files, NOW + 2_000).unwrap();
    let partial = project(&db);
    assert_eq!(
        (partial.state, partial.updated_at, partial.history_complete),
        (State::Partial, Some(clock(NOW + 2_000)), Some(false))
    );
}
