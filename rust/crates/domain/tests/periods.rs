use coderim_domain::{Usage, periods::*};
use jiff::{Zoned, tz::TimeZone};
use serde::Deserialize;

#[test]
fn shared_period_cases() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Case {
        name: String,
        now: i64,
        time_zone: String,
        week_start: WeekStart,
        events: Vec<Event>,
        expected: Expected,
    }
    #[derive(Deserialize)]
    struct Event {
        at: i64,
        tokens: i64,
        repaired: bool,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Expected {
        totals: [i64; 4],
        updated_at: Option<i64>,
        quality: Quality,
        has_repair_evidence: bool,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!(
        "../../../../Tests/Fixtures/usage-periods-v1.json"
    ))
    .unwrap();
    assert_eq!(cases.len(), 11);
    for c in cases {
        let b = Bounds::at(
            c.now * 1000,
            TimeZone::get(&c.time_zone).unwrap(),
            c.week_start,
        )
        .unwrap();
        let mut summary = Summary::empty(b);
        for event in c.events {
            summary.observe(
                b,
                event.at * 1000,
                Usage {
                    input: event.tokens,
                    ..Usage::ZERO
                },
            );
            if event.repaired {
                summary.repair(b, event.at * 1000);
            }
        }
        assert_eq!(
            summary.totals.map(Usage::total),
            c.expected.totals,
            "{}",
            c.name
        );
        assert_eq!(summary.quality, c.expected.quality, "{}", c.name);
        assert_eq!(
            summary.updated_ms,
            c.expected.updated_at.map(|s| s * 1000),
            "{}",
            c.name
        );
        assert_eq!(
            summary.has_evidence, c.expected.has_repair_evidence,
            "{}",
            c.name
        );
    }
}

#[test]
fn comparisons_align_by_local_clock() {
    for (now, period, expected) in [
        (
            "2026-03-09T11:20[America/Los_Angeles]",
            Period::Week,
            "2026-03-02T11:20[America/Los_Angeles]",
        ),
        (
            "2024-03-01T12:00[Asia/Seoul]",
            Period::Today,
            "2024-02-29T12:00[Asia/Seoul]",
        ),
        (
            "2024-03-31T09:50[UTC]",
            Period::Month,
            "2024-02-29T09:50[UTC]",
        ),
    ] {
        let z = now.parse::<Zoned>().unwrap();
        let (start, end) = previous(&z, WeekStart::Monday, period).unwrap().unwrap();
        assert_eq!(
            end,
            expected
                .parse::<Zoned>()
                .unwrap()
                .timestamp()
                .as_millisecond()
        );
        assert!(start <= end);
    }
}
