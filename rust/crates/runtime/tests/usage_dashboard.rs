//! Fixed clocks, synthetic events only. These exercise the same report worker
//! as the desktop, including its inclusive sampling instant.
use coderim_domain::{
    Usage, UsageEvent,
    periods::{Period, WeekStart},
};
use coderim_ingest::{Evidence, OVERSIZED_RECORD, Source, UNRESOLVED_BASELINE};
use coderim_runtime::analytics::{
    Grain, IntervalStyle, Range, Selection, report, report_with_labels,
};
use coderim_storage::{Dimension, PartialCause, SessionLabels, Store};
use jiff::{Timestamp, Zoned};

fn event(id: &str, model: &str, at: &str, n: i64) -> UsageEvent {
    let stamp = at.parse::<Timestamp>().unwrap();
    UsageEvent {
        id: id.into(),
        provider: "codex".into(),
        model: Some(model.into()),
        session_id: Some(id.into()),
        project_id: Some("workspace".into()),
        occurred_ms: stamp.as_millisecond(),
        sub_ms_ns: (stamp.subsec_nanosecond() % 1_000_000) as u32,
        usage: Usage {
            input: n,
            cached: n * 2 / 5,
            cache_write: Some(0),
            output: n / 5,
        },
        ..Default::default()
    }
}

fn store(events: &[UsageEvent]) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(&dir.path().join("usage"), Source::Codex).unwrap();
    let mut tx = db.begin(db.version().unwrap()).unwrap();
    for event in events {
        tx.event(event).unwrap();
    }
    tx.commit().unwrap();
    (dir, db)
}

#[test]
fn today_uses_real_hours_and_retains_both_fall_back_hours() {
    let (_dir, db) = store(&[
        event("before", "gpt-5.5", "2026-11-01T05:59:59.9999Z", 1000),
        event("after", "unpriced", "2026-11-01T06:00:00Z", 200),
    ]);
    let mut selection = Selection {
        range: Range::Calendar(Period::Today),
        ..Default::default()
    };
    for (date, expected) in [
        ("2026-03-08T23:59", 23),
        ("2026-07-01T23:59", 24),
        ("2026-11-01T23:59", 25),
        ("2026-11-02T00:00", 1),
    ] {
        let now = format!("{date}[America/New_York]")
            .parse::<Zoned>()
            .unwrap();
        let result = report(&db, &now, WeekStart::Monday, selection.clone()).unwrap();
        assert_eq!(result.buckets.len(), expected);
        assert!(
            result
                .buckets
                .windows(2)
                .all(|w| w[0].end_ms == w[1].start_ms)
        );
        assert!(result.buckets.iter().all(|b| b.grain == Grain::Hour));
        if expected == 25 {
            let first = &result.buckets[1];
            let second = &result.buckets[2];
            assert!(first.label.ends_with("01:00 -04:00"));
            assert!(second.label.ends_with("01:00 -05:00"));
            assert_eq!(first.segments(true), [600, 400, 200]);
            assert_eq!(first.segments(false), [1000, 200]);
            assert_eq!(first.nanos, Some(9_200_000));
            assert_eq!(second.nanos, None);
            assert_eq!(second.excluded_tokens, 240);
            for bucket in [first, second] {
                selection.bucket = Some(bucket.label.clone());
                let detail = report(&db, &now, WeekStart::Monday, selection.clone()).unwrap();
                assert_eq!(detail.data.usage.total(), bucket.tokens);
                assert_eq!(detail.data.cost.subtotal.map(|v| v.nanos()), bucket.nanos);
            }
        } else if expected == 1 {
            assert!(result.selection.bucket.is_none());
        }
    }
}

#[test]
fn pinned_hours_follow_the_instant_or_clear_when_the_new_zone_splits_it() {
    let (_dir, db) = store(&[
        event("first", "gpt-5.5", "2026-12-30T01:20:00Z", 100),
        event("second", "gpt-5.5", "2026-12-30T01:40:00Z", 200),
        event("later", "gpt-5.5", "2026-12-30T02:40:00Z", 300),
    ]);
    let now: Timestamp = "2026-12-30T05:45:00Z".parse().unwrap();
    let in_zone = |zone: &str, selection| {
        let clock = now.to_zoned(jiff::tz::TimeZone::get(zone).unwrap());
        report(&db, &clock, WeekStart::Monday, selection).unwrap()
    };
    let selected = Selection {
        range: Range::Calendar(Period::Today),
        bucket: Some("2026-12-30 10:00 +09:00".into()),
        ..Default::default()
    };
    let shanghai = in_zone("Asia/Shanghai", selected.clone());
    assert_eq!(shanghai.data.usage.total(), 360);
    assert_eq!(
        shanghai.selection.bucket.as_deref(),
        Some("2026-12-30 09:00 +08:00")
    );
    assert_eq!(
        shanghai.selection.bucket.as_ref(),
        Some(&shanghai.buckets[9].label)
    );
    // Current and Back entries can contain keys from different zones.
    for selection in [selected, shanghai.selection] {
        let kolkata = in_zone("Asia/Kolkata", selection);
        assert_eq!(kolkata.selection.bucket, None);
        assert_eq!(kolkata.data.usage.total(), 720);
        assert_eq!(kolkata.buckets[6].tokens, 120);
        assert_eq!(kolkata.buckets[7].tokens, 240);
    }
}

#[test]
fn future_records_enter_the_cost_and_total_on_the_same_whole_millisecond() {
    let (_dir, mut db) = store(&[
        event("old", "gpt-5.5", "2026-06-01T02:59:00Z", 100),
        event("fraction", "gpt-5.5", "2026-06-01T03:00:00.0015Z", 200),
        event("whole", "gpt-5.5", "2026-06-01T03:00:00.005Z", 300),
        event("same-ms", "unknown", "2026-06-01T03:00:00.0051Z", 400),
    ]);
    let base = "2026-06-01T03:00:00Z"
        .parse::<Timestamp>()
        .unwrap()
        .as_millisecond();
    let mut tx = db.begin(db.version().unwrap()).unwrap();
    tx.evidence(
        "synthetic",
        &Evidence {
            position: 1,
            occurred_ms: base + 5,
            sub_ms_ns: 100_000,
            reason: "missing".into(),
        },
    )
    .unwrap();
    tx.commit().unwrap();
    for (elapsed, next, total) in [
        (1, Some(2), 120),
        (2, Some(5), 360),
        (5, Some(6), 720),
        (6, None, 1200),
    ] {
        let at = base + elapsed;
        assert_eq!(
            db.next_event_ms(at).unwrap(),
            next.map(|delay| base + delay)
        );
        let now = Timestamp::from_millisecond(at)
            .unwrap()
            .to_zoned(jiff::tz::TimeZone::UTC);
        let report = report(
            &db,
            &now,
            WeekStart::Monday,
            Selection {
                range: Range::Calendar(Period::Today),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(report.data.usage.total(), total);
        assert_eq!(report.today_cost_tokens, total);
        assert_eq!(report.today_cost, Some(report.data.cost));
        let cause = (elapsed > 5).then_some(PartialCause::IncompleteRecords);
        assert_eq!(report.chart_partial_cause, cause);
        assert_eq!(report.data.partial_cause, cause);
    }
}

#[test]
fn swift_month_cutover_and_finer_auto_intervals_coexist() {
    let now = "2026-01-15T10:00[UTC]".parse::<Zoned>().unwrap();
    for (date, calendar, auto) in [
        ("2015-12-31", Grain::Year, Grain::Year),
        ("2016-01-01", Grain::Month, Grain::Year),
        ("2026-01-10", Grain::Month, Grain::Day),
    ] {
        let (_dir, db) = store(&[event("old", "gpt-5.5", &format!("{date}T12:00:00Z"), 20)]);
        for (intervals, grain) in [
            (IntervalStyle::Calendar, calendar),
            (IntervalStyle::Auto, auto),
        ] {
            let selection = Selection {
                range: Range::All,
                intervals,
                ..Default::default()
            };
            let result = report(&db, &now, WeekStart::Monday, selection).unwrap();
            assert_eq!(result.buckets[0].grain, grain);
            assert_eq!(result.buckets[0].tokens, 24);
            assert_eq!(result.buckets.iter().map(|b| b.tokens).sum::<i64>(), 24);
        }
    }
}

#[test]
fn fixed_model_order_and_scoped_quality_survive_drill_down() {
    let mut events = (0..7)
        .map(|i| {
            let mut value = event(
                &format!("s{i}"),
                &format!("m{i}"),
                if i == 0 {
                    "2026-01-14T10:00:00Z"
                } else {
                    "2026-01-15T10:00:00Z"
                },
                100 * (7 - i),
            );
            if i > 0 {
                value.parent_id = Some(format!("s{}", i - 1));
            }
            value
        })
        .collect::<Vec<_>>();
    events.push(event("extra", "m0", "2026-01-14T11:00:00Z", 50));
    let (_dir, mut db) = store(&events);
    let mut tx = db.begin(db.version().unwrap()).unwrap();
    tx.evidence(
        "synthetic",
        &Evidence {
            position: 1,
            occurred_ms: events[0].occurred_ms,
            sub_ms_ns: 0,
            reason: "missing".into(),
        },
    )
    .unwrap();
    tx.commit().unwrap();
    let now = "2026-01-15T12:00[UTC]".parse::<Zoned>().unwrap();
    let result = report(&db, &now, WeekStart::Monday, Selection::default()).unwrap();
    assert_eq!(
        result.model_order,
        ["m0", "m1", "m2", "m3", "m4", "m5", "m6"]
    );
    assert_eq!(result.period_partial, [false, true, true, true]);
    assert!(result.chart_partial && result.buckets[5].partial && !result.buckets[6].partial);
    assert_eq!(
        result.chart_partial_cause,
        Some(PartialCause::IncompleteRecords)
    );
    assert_eq!(result.data.partial_cause, result.chart_partial_cause);
    for bucket in &result.buckets {
        let segments = result.model_segments(bucket);
        assert_eq!(segments.len(), 6);
        assert_eq!(segments.iter().sum::<i64>(), bucket.tokens);
    }
    assert_eq!(
        result.model_segments(&result.buckets[6]),
        [0, 720, 600, 480, 360, 360]
    );
    assert_eq!(result.data.children["s0"], ["s1"]);
    for dimension in [
        Dimension::Model,
        Dimension::Day,
        Dimension::Session,
        Dimension::Project,
        Dimension::Role,
    ] {
        assert_eq!(
            result
                .groups(dimension)
                .iter()
                .map(|g| g.usage.total())
                .sum::<i64>(),
            result.chart_tokens
        );
    }
    let selection = Selection {
        bucket: Some("2026-01-15".into()),
        ..Default::default()
    };
    let detail = report(&db, &now, WeekStart::Monday, selection).unwrap();
    assert!(!detail.data.partial && detail.chart_partial);
    assert_eq!(detail.data.partial_cause, None);
    assert_eq!(detail.chart_partial_cause, result.chart_partial_cause);
    assert_eq!(detail.model_order, result.model_order);
}

#[test]
fn day_selection_scopes_clear_and_record_gaps_while_unreadable_sources_affect_every_day() {
    use PartialCause::{HistoryCleared, Unreadable, UnresolvedBaseline};
    let (dir, mut db) = store(&[]);
    let now = "2026-01-16T12:00[Asia/Seoul]".parse::<Zoned>().unwrap();
    let cutoff = "2026-01-14T00:00[Asia/Seoul]".parse::<Zoned>().unwrap();
    let cleared = db.clear(cutoff.timestamp().as_millisecond()).unwrap();
    let mut tx = db.begin(cleared).unwrap();
    // Evidence within the last millisecond of a closed day belongs to that day.
    let prior = event("prior", "gpt-5.5", "2026-01-15T14:59:59.9999Z", 50);
    tx.event(&prior).unwrap();
    tx.evidence(
        "fixture",
        &Evidence {
            position: 1,
            occurred_ms: prior.occurred_ms,
            sub_ms_ns: prior.sub_ms_ns,
            reason: UNRESOLVED_BASELINE.into(),
        },
    )
    .unwrap();
    tx.event(&event("later", "gpt-5.5", "2026-01-15T15:00:00Z", 100))
        .unwrap();
    tx.commit().unwrap();
    let reader = Store::read_only(&dir.path().join("usage"), Source::Codex).unwrap();
    let labels = SessionLabels {
        hide_sessions: true,
        hide_projects: true,
        hide_time: true,
        ..Default::default()
    };
    for unavailable in [0, 1, 0] {
        db.record_sources(cleared.epoch, 2, unavailable).unwrap();
        let global = (unavailable > 0).then_some(Unreadable);
        for (day, cause, tokens) in [
            ("2026-01-13", Some(HistoryCleared), 0),
            ("2026-01-14", Some(HistoryCleared), 0),
            ("2026-01-15", Some(UnresolvedBaseline), 60),
            ("2026-01-16", None, 120),
        ] {
            let selection = Selection {
                bucket: Some(day.into()),
                ..Default::default()
            };
            let result =
                report_with_labels(&reader, &now, WeekStart::Monday, selection, &labels).unwrap();
            let expected = global.or(cause);
            assert_eq!(result.stats.unavailable, unavailable);
            assert_eq!(result.period_partial, [global.is_some(), true, true, true]);
            assert_eq!(result.chart_tokens, 180);
            assert!(result.chart_partial);
            assert_eq!(result.chart_partial_cause, global.or(Some(HistoryCleared)));
            assert_eq!(result.data.usage.total(), tokens);
            assert_eq!(result.data.partial, expected.is_some());
            assert_eq!(result.data.partial_cause, expected);
            let bucket = result.buckets.iter().find(|b| b.label == day).unwrap();
            assert_eq!(bucket.partial, expected.is_some());
            assert!(result.groups(Dimension::Session).is_empty());
            assert!(result.groups(Dimension::Project).is_empty());
        }
    }
}

#[test]
fn empty_days_report_the_latest_visible_record_issue_in_each_window() {
    use PartialCause::{IncompleteRecords, OversizedRecord, UnresolvedBaseline};
    let (_dir, mut db) = store(&[]);
    let midnight = "2026-01-15T00:00:00Z"
        .parse::<Timestamp>()
        .unwrap()
        .as_millisecond();
    let day = 86_400_000;
    let mut tx = db.begin(db.version().unwrap()).unwrap();
    // Insert out of time order. Similar imported text must stay generic.
    for (position, offset, sub_ms_ns, reason) in [
        (1, 0, 500_000, OVERSIZED_RECORD.to_owned()),
        (2, day, 0, format!("{UNRESOLVED_BASELINE} (import)")),
        (3, -1, 500_000, UNRESOLVED_BASELINE.to_owned()),
        (4, -2 * day, 0, OVERSIZED_RECORD.to_lowercase()),
    ] {
        tx.evidence(
            "fixture",
            &Evidence {
                position,
                occurred_ms: midnight + offset,
                sub_ms_ns,
                reason,
            },
        )
        .unwrap();
    }
    tx.commit().unwrap();
    for (offset, date, chart, detail) in [
        (0, "2026-01-15", UnresolvedBaseline, None),
        (1, "2026-01-15", OversizedRecord, Some(OversizedRecord)),
        (1, "2026-01-14", OversizedRecord, Some(UnresolvedBaseline)),
        (1, "2026-01-13", OversizedRecord, Some(IncompleteRecords)),
        (1, "2026-01-12", OversizedRecord, None),
        (day, "2026-01-15", IncompleteRecords, Some(OversizedRecord)),
        (
            day,
            "2026-01-16",
            IncompleteRecords,
            Some(IncompleteRecords),
        ),
    ] {
        let now = Timestamp::from_millisecond(midnight + offset)
            .unwrap()
            .to_zoned(jiff::tz::TimeZone::UTC);
        let selection = Selection {
            bucket: Some(date.into()),
            ..Default::default()
        };
        let result = report(&db, &now, WeekStart::Monday, selection).unwrap();
        assert_eq!(result.selection.bucket.as_deref(), Some(date));
        assert_eq!(result.stats.events, 0);
        assert_eq!(result.chart_tokens, 0);
        assert_eq!(result.data.usage.total(), 0);
        assert!(result.chart_partial);
        assert_eq!(result.chart_partial_cause, Some(chart));
        assert_eq!(result.data.partial, detail.is_some());
        assert_eq!(result.data.partial_cause, detail);
        let selected = result.buckets.iter().find(|b| b.label == date).unwrap();
        assert_eq!(selected.partial, detail.is_some());
    }
}
