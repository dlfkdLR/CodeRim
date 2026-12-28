//! The final millisecond of a day is still a measurement instant until
//! the following local day has actually started.
use coderim_contracts::{Period, Profile, Timestamp};
use coderim_domain::periods::{Bounds, WeekStart};
use coderim_ingest::Source;
use coderim_runtime::{
    analytics::{Selection, report},
    history::History,
};
use jiff::tz::TimeZone;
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
                let row = db.project(bounds, &zone).unwrap();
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
