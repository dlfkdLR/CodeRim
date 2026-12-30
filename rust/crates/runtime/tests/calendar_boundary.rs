//! The final millisecond of a day is still a measurement instant until
//! the following local day has actually started.
use coderim_contracts::{Period, Profile, State, Timestamp};
use coderim_domain::{
    Usage, UsageEvent,
    periods::{Bounds, WeekStart},
};
use coderim_ingest::{Evidence, OVERSIZED_RECORD, Source, UNRESOLVED_BASELINE};
use coderim_runtime::{
    analytics::{Selection, report},
    history::History,
};
use jiff::{ToSpan, Zoned, tz::TimeZone};
use std::fs;

#[test]
fn snapshots_detail_and_charts_use_exact_cutoffs_even_just_before_midnight() {
    for profile in [Profile::Mac, Profile::Windows] {
        for (area, day, start) in [
            ("UTC", "2026-01-15", "2026-01-15T23:59:59"),
            ("America/New_York", "2026-03-08", "2026-03-09T03:59:59"),
            ("Asia/Seoul", "2026-01-15", "2026-01-15T14:59:59"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let inputs = root.path().join("samples");
            fs::create_dir(&inputs).unwrap();
            let mut lines = vec![serde_json::json!({"type":"session_meta","payload":{"id":"midnight-session","model":"gpt-5.5"}}).to_string()];
            for (fraction, sum, delta) in
                [("998", 1000, 1000), ("999", 1100, 100), ("9995", 1200, 100)]
            {
                let tokens = |n| serde_json::json!({"input_tokens":n,"cached_input_tokens":0,"output_tokens":0});
                lines.push(serde_json::json!({"timestamp":format!("{start}.{fraction}Z"), "type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":tokens(sum),"last_token_usage":tokens(delta)}}}).to_string());
            }
            fs::write(inputs.join("log.jsonl"), lines.join("\n") + "\n").unwrap();
            let mut db =
                History::open(&root.path().join("preview"), Source::Codex, profile).unwrap();
            let zone = TimeZone::get(area).unwrap();
            let end = format!("{start}.999Z")
                .parse::<Timestamp>()
                .unwrap()
                .as_millisecond();
            db.refresh(&[inputs], end).unwrap();
            for (now, expected) in [(end, 1100), (end + 1, 1200), (end, 1100)] {
                let week = WeekStart::Monday;
                let bounds = Bounds::at(now, zone.clone(), week).unwrap();
                let (row, coverage) = db.project_with_coverage(bounds, &zone).unwrap();
                assert_eq!(row, db.project(bounds, &zone).unwrap());
                assert_eq!(
                    coverage.and_then(|c| c.week),
                    (profile == Profile::Mac).then_some([false; 7])
                );
                let local = row.local_usage.unwrap();
                assert_eq!(local.totals[&Period::AllTime].total(), expected);
                assert_eq!(
                    local.totals[&Period::Today].total(),
                    if now == end { 1100 } else { 0 }
                );
                if profile == Profile::Mac {
                    let history = row.history.unwrap();
                    assert_eq!(history.total_tokens, expected, "{area} at {now}");
                    assert_eq!(history.days.iter().map(|d| d.tokens).sum::<i64>(), expected);
                }
                let zoned = Timestamp::from_millisecond(now)
                    .unwrap()
                    .to_zoned(zone.clone());
                for bucket in [None, Some(day.to_string())] {
                    let selection = Selection {
                        bucket,
                        ..Selection::default()
                    };
                    let result = report(&db.store, &zoned, week, selection).unwrap();
                    assert_eq!(result.data.usage.total(), expected, "{area} at {now}");
                    assert_eq!(
                        result.buckets.iter().map(|b| b.tokens).sum::<i64>(),
                        expected
                    );
                }
            }
        }
    }
}

fn sample(id: &str, at: i64, input: i64) -> UsageEvent {
    UsageEvent {
        id: id.into(),
        provider: "codex".into(),
        occurred_ms: at,
        model: Some("gpt-5.5".into()),
        usage: Usage {
            input,
            ..Usage::ZERO
        },
        ..Default::default()
    }
}

fn gap(at: i64, fraction: u32, reason: &str) -> Evidence {
    Evidence {
        position: 1,
        occurred_ms: at,
        sub_ms_ns: fraction,
        reason: reason.into(),
    }
}

#[test]
fn projected_week_keeps_zeroes_and_scopes_gaps_to_actual_local_days() {
    for (date, hours) in [("2026-03-10", 23), ("2026-11-03", 25)] {
        let now = format!("{date}T12:00[America/New_York]")
            .parse::<Zoned>()
            .unwrap();
        let zone = now.time_zone();
        let bounds = Bounds::new(&now, WeekStart::Monday).unwrap();
        let day = |n: i64| {
            now.date()
                .checked_sub(n.days())
                .unwrap()
                .to_zoned(zone.clone())
                .unwrap()
                .timestamp()
                .as_millisecond()
        };
        let tmp = tempfile::tempdir().unwrap();
        let mut db = History::open(tmp.path(), Source::Codex, Profile::Mac).unwrap();
        let mut tx = db.store.begin(db.store.version().unwrap()).unwrap();
        tx.event(&sample("monday", day(1), 120)).unwrap();
        tx.evidence("old", &gap(day(6) - 1, 999_999, "missing"))
            .unwrap();
        tx.commit().unwrap();
        let (row, coverage) = db.project_with_coverage(bounds, zone).unwrap();
        assert_eq!(row.history.unwrap().state, State::Partial);
        assert_eq!(coverage.unwrap().week, Some([false; 7]));

        let mut tx = db.store.begin(db.store.version().unwrap()).unwrap();
        tx.evidence("first", &gap(day(6), 0, OVERSIZED_RECORD))
            .unwrap();
        tx.evidence("sunday", &gap(day(1) - 1, 999_999, UNRESOLVED_BASELINE))
            .unwrap();
        tx.evidence("future", &gap(bounds.now_ms, 1, "missing"))
            .unwrap();
        tx.commit().unwrap();
        for elapsed in [0, 1, 0] {
            let at = Bounds::at(bounds.now_ms + elapsed, zone.clone(), WeekStart::Monday).unwrap();
            let (row, coverage) = db.project_with_coverage(at, zone).unwrap();
            assert_eq!(row, db.project(at, zone).unwrap());
            let coverage = coverage.unwrap();
            assert_eq!(coverage.periods, db.store.calendar_incomplete(at).unwrap());
            assert_eq!(coverage.periods[0], elapsed != 0);
            assert_eq!(
                coverage.week,
                Some([true, false, false, false, true, false, elapsed != 0])
            );
            let history = row.history.unwrap();
            let bars = history.days.last_chunk::<7>().unwrap();
            assert_eq!(
                bars[5].date.as_millisecond() - bars[4].date.as_millisecond(),
                hours * 3_600_000
            );
            assert_eq!(bars.each_ref().map(|b| b.tokens), [0, 0, 0, 0, 0, 120, 0]);
        }
    }
}

#[test]
fn a_gap_on_day_one_of_a_31_day_month_is_outside_the_last_thirty_days() {
    let now = "2026-12-31T12:00[Asia/Seoul]".parse::<Zoned>().unwrap();
    let bounds = Bounds::new(&now, WeekStart::Monday).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut db = History::open(tmp.path(), Source::Claude, Profile::Mac).unwrap();
    let mut tx = db.store.begin(db.store.version().unwrap()).unwrap();
    let mut row = sample("today", bounds.today, 48);
    row.provider = "claude".into();
    tx.event(&row).unwrap();
    tx.evidence("first", &gap(bounds.month, 0, "missing"))
        .unwrap();
    tx.commit().unwrap();
    let (row, coverage) = db.project_with_coverage(bounds, now.time_zone()).unwrap();
    assert_eq!(row.local_usage.unwrap().state, State::Partial);
    assert_eq!(row.history.unwrap().state, State::Ready);
    let coverage = coverage.unwrap();
    assert_eq!(coverage.periods, [false, false, true, true]);
    assert_eq!(coverage.week, Some([false; 7]));
}

#[test]
fn projected_week_marks_dates_through_a_local_clear_boundary() {
    let now = "2026-01-16T12:00[Asia/Seoul]".parse::<Zoned>().unwrap();
    let zone = now.time_zone();
    let bounds = Bounds::new(&now, WeekStart::Monday).unwrap();
    let cutoff = "2026-01-14T00:00[Asia/Seoul]"
        .parse::<Zoned>()
        .unwrap()
        .timestamp()
        .as_millisecond();
    let tmp = tempfile::tempdir().unwrap();
    let mut db = History::open(tmp.path(), Source::Codex, Profile::Mac).unwrap();
    let version = db.store.clear(cutoff).unwrap();
    assert_eq!(
        db.project_with_coverage(bounds, zone)
            .unwrap()
            .1
            .unwrap()
            .week,
        None
    );
    let mut tx = db.store.begin(version).unwrap();
    tx.event(&sample("after", cutoff + 1, 48)).unwrap();
    tx.commit().unwrap();
    let (row, coverage) = db.project_with_coverage(bounds, zone).unwrap();
    assert_eq!(row, db.project(bounds, zone).unwrap());
    assert_eq!(row.history.unwrap().total_tokens, 48);
    let coverage = coverage.unwrap();
    assert_eq!(coverage.periods, [false, true, true, true]);
    assert_eq!(
        coverage.week,
        Some([true, true, true, true, true, false, false])
    );
}

#[test]
fn exact_maximum_and_a_saturated_history_have_distinct_period_coverage() {
    let now = "2026-01-16T12:00[Asia/Seoul]".parse::<Zoned>().unwrap();
    let zone = now.time_zone();
    let bounds = Bounds::new(&now, WeekStart::Monday).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut db = History::open(tmp.path(), Source::Codex, Profile::Mac).unwrap();
    let mut tx = db.store.begin(db.store.version().unwrap()).unwrap();
    tx.event(&sample("old", bounds.month - 1, i64::MAX))
        .unwrap();
    tx.event(&sample("today", bounds.now_ms, 10)).unwrap();
    tx.commit().unwrap();
    for elapsed in [-1, 0, 1, -1] {
        let at = Bounds {
            now_ms: bounds.now_ms + elapsed,
            ..bounds
        };
        let (row, coverage) = db.project_with_coverage(at, zone).unwrap();
        let local = row.local_usage.unwrap();
        assert_eq!(local.totals[&Period::AllTime].total(), i64::MAX);
        assert_eq!(local.state, State::Ready);
        assert_eq!(
            coverage.unwrap().periods,
            [false, false, false, elapsed >= 0]
        );
    }
}

#[test]
fn projected_week_requires_observations_and_an_unambiguous_calendar() {
    for case in [
        "only-evidence",
        "legacy",
        "overflow",
        "skipped-day",
        "wrong-zone",
    ] {
        let now = if case == "skipped-day" {
            // The local calendar skipped 30 December 2011 in this zone.
            "2012-01-02T12:00[Pacific/Apia]"
        } else {
            "2026-01-15T12:00[Asia/Seoul]"
        }
        .parse::<Zoned>()
        .unwrap();
        let bounds = Bounds::new(&now, WeekStart::Monday).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let mut db = History::open(tmp.path(), Source::Codex, Profile::Mac).unwrap();
        let mut tx = db.store.begin(db.store.version().unwrap()).unwrap();
        if case == "legacy" {
            tx.restore_origin("macos", 18, "synthetic", bounds.now_ms, 1, None)
                .unwrap();
            tx.restore_quality(true, None).unwrap();
        }
        if case == "only-evidence" {
            tx.evidence("fixture", &gap(bounds.today, 0, "missing"))
                .unwrap();
        } else {
            tx.event(&sample("first", bounds.today, 1)).unwrap();
        }
        if case == "overflow" {
            tx.event(&sample("second", bounds.now_ms, i64::MAX))
                .unwrap();
        }
        tx.commit().unwrap();
        let zone = if case == "wrong-zone" {
            &TimeZone::UTC
        } else {
            now.time_zone()
        };
        let (row, coverage) = db.project_with_coverage(bounds, zone).unwrap();
        assert_eq!(row, db.project(bounds, zone).unwrap(), "{case}");
        let coverage = coverage.unwrap();
        assert_eq!(coverage.week, None, "{case}");
        if case == "overflow" {
            assert_eq!(coverage.periods, [true; 4]);
        }
    }
}
