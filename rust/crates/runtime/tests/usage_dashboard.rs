//! Fixed clocks, synthetic events only. These exercise the same report worker
//! as the desktop, including its inclusive sampling instant.
use coderim_domain::{
    Usage, UsageEvent,
    periods::{Period, WeekStart},
};
use coderim_ingest::{Evidence, Source};
use coderim_runtime::analytics::{Grain, IntervalStyle, Range, Selection, report};
use coderim_storage::{Dimension, Store};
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
    assert_eq!(detail.model_order, result.model_order);
}
