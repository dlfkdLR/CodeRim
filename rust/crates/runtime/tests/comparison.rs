//! Compare wall-clock boundaries using real events, including the first
//! excluded millisecond. Keep token and price comparisons on the same scope.
use coderim_contracts::Profile;
use coderim_domain::periods::{Period, WeekStart};
use coderim_ingest::Source;
use coderim_runtime::{
    analytics::{Range, Selection, report, usd},
    history::History,
};
use jiff::{Timestamp, ToSpan, Zoned};
use serde_json::json;
use std::{fs, path::Path};

fn save(folder: &Path, id: &str, model: &str, at: Timestamp, amount: i64) {
    let m = json!({"type":"session_meta","payload":{"id":id,"model":model}});
    let u = json!({"input_tokens":amount,"cached_input_tokens":0,"output_tokens":0});
    let e = json!({"type":"event_msg","timestamp":at.to_string(),"payload":{"type":"token_count","info":{"last_token_usage":u,"total_token_usage":u}}});
    fs::write(folder.join(format!("{id}.jsonl")), format!("{m}\n{e}\n")).unwrap();
}

#[test]
fn comparison_uses_the_same_local_clock_before_and_after_dst_leap_days_and_month_end() {
    for (current, prior, range) in [
        (
            "2026-03-09T11:20[America/Los_Angeles]",
            "2026-03-02T11:20[America/Los_Angeles]",
            Range::Calendar(Period::Week),
        ),
        (
            "2026-03-09T11:20[America/Los_Angeles]",
            "2026-03-02T11:20[America/Los_Angeles]",
            Range::Seven,
        ),
        (
            "2026-11-04T19:30[America/New_York]",
            "2026-10-05T19:30[America/New_York]",
            Range::Thirty,
        ),
        (
            "2026-04-08T13:18[Australia/Lord_Howe]",
            "2026-04-01T13:18[Australia/Lord_Howe]",
            Range::Seven,
        ),
        (
            "2024-03-01T14:30[Asia/Seoul]",
            "2024-02-29T14:30[Asia/Seoul]",
            Range::Calendar(Period::Today),
        ),
        (
            "2024-03-31T09:50[UTC]",
            "2024-02-29T09:50[UTC]",
            Range::Calendar(Period::Month),
        ),
    ] {
        for profile in [Profile::Mac, Profile::Windows] {
            let root = tempfile::tempdir().unwrap();
            let logs = root.path().join("synthetic");
            fs::create_dir(&logs).unwrap();
            let now = current.parse::<Zoned>().unwrap();
            let edge = prior.parse::<Zoned>().unwrap().timestamp();
            // A valid older event proves the prior range was covered.
            save(
                &logs,
                "start",
                "gpt-5.5",
                now.checked_sub(100.days()).unwrap().timestamp(),
                1,
            );
            save(&logs, "prior", "gpt-5.5", edge, 500);
            save(
                &logs,
                "gap",
                "gpt-5.5",
                edge.checked_add(1.millisecond()).unwrap(),
                4000,
            );
            save(&logs, "current", "gpt-5.5", now.timestamp(), 1200);
            save(&logs, "new", "gpt-5.4", now.timestamp(), 200);
            let mut db =
                History::open(&root.path().join("preview"), Source::Codex, profile).unwrap();
            db.refresh(&[logs], now.timestamp().as_millisecond())
                .unwrap();
            for week in [WeekStart::Monday, WeekStart::Sunday] {
                let sel = Selection {
                    range,
                    ..Default::default()
                };
                let view = report(&db.store, &now, week, sel).unwrap();
                let delta = view.comparison.unwrap();
                assert_eq!(view.data.usage.total(), 1400, "{current}");
                assert_eq!(
                    (
                        delta.previous,
                        delta.change,
                        delta.percentage,
                        delta.incomplete
                    ),
                    (500, 900, Some(180.0), false),
                    "{profile:?} {current}"
                );
                assert_eq!(view.prior_nanos, Some(2_500_000));
                assert_eq!(view.model_changes["gpt-5.5"].percentage, Some(140.0));
                assert_eq!(view.model_changes["gpt-5.4"].percentage, None);
                assert_eq!(view.model_changes["gpt-5.4"].change, 200);
                let value = view.buckets.iter().filter_map(|b| b.nanos).sum::<i128>();
                assert_eq!(value, view.data.cost.subtotal.unwrap().nanos());
                assert_eq!(usd(value), "USD 0.006500");
            }
        }
    }
}

#[test]
fn monthly_and_yearly_chart_prices_exclude_unpriceable_tokens_without_rounding() {
    let now = "2026-01-15T12:00[UTC]".parse::<Zoned>().unwrap();
    for age in [100, 2000] {
        let root = tempfile::tempdir().unwrap();
        let logs = root.path().join("inputs");
        fs::create_dir(&logs).unwrap();
        save(
            &logs,
            "a",
            "gpt-5.5",
            now.checked_sub(age.days()).unwrap().timestamp(),
            10,
        );
        save(
            &logs,
            "b",
            "gpt-5.5",
            now.checked_sub(2.days()).unwrap().timestamp(),
            1000,
        );
        save(
            &logs,
            "c",
            "gpt-5.4",
            now.checked_sub(1.day()).unwrap().timestamp(),
            600,
        );
        save(&logs, "d", "unpriced", now.timestamp(), 500);
        let mut db =
            History::open(&root.path().join("preview"), Source::Codex, Profile::Mac).unwrap();
        db.refresh(&[logs], now.timestamp().as_millisecond())
            .unwrap();
        let sel = Selection {
            range: Range::All,
            ..Default::default()
        };
        let view = report(&db.store, &now, WeekStart::Monday, sel).unwrap();
        assert!(view.comparison.is_none() && view.prior_nanos.is_none());
        let last = view.buckets.last().unwrap();
        assert_eq!(last.label, if age == 100 { "2026-01" } else { "2026" });
        assert_eq!(last.tokens, 2100);
        assert_eq!(last.nanos, Some(6_500_000));
        assert_eq!(last.excluded_tokens, 500);
        assert_eq!(
            view.buckets.iter().filter_map(|b| b.nanos).sum::<i128>(),
            6_550_000
        );
        assert_eq!(view.data.cost.subtotal.unwrap().nanos(), 6_550_000);
        assert_eq!(usd(500), "USD 0.000000500");
        assert_eq!(usd(-500), "-USD 0.000000500");
        assert_eq!(usd(9_007_199_254_740_993), "USD 9007199.254740993");
    }
}
