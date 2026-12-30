//! A WAL writer commits new events and deletion while the UI constructs
//! one response. Every metric in that response must describe the same version.
use coderim_contracts::{Period, Profile};
use coderim_domain::periods::{Bounds, WeekStart};
use coderim_ingest::Source;
use coderim_runtime::{
    analytics::{Selection, report},
    history::{Error, History},
};
use coderim_storage::Store;
use jiff::{Zoned, tz::TimeZone};
use serde_json::json;
use std::{fs, path::Path};

fn log(dir: &Path, id: &str, amount: i64) {
    let stamp = "2026-01-15T11:35:00Z";
    let values = json!({"input_tokens":amount,"cached_input_tokens":0,"output_tokens":0});
    let lines = [
        json!({"type":"session_meta","payload":{"id":id,"model":"gpt-5.5"}}),
        json!({"timestamp":stamp,"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"synthetic"}]}}),
        json!({"timestamp":stamp,"type":"response_item","payload":{"type":"function_call","name":"test_tool","call_id":id,"arguments":"{}"}}),
        json!({"type":"event_msg","timestamp":stamp,"payload":{"type":"token_count","info":{"last_token_usage":values,"total_token_usage":values}}}),
    ];
    let input = lines.map(|v| v.to_string()).join("\n") + "\n";
    fs::write(dir.join(format!("{id}.jsonl")), input).unwrap();
}

#[test]
fn a_concurrent_commit_does_not_mix_counts_details_comparisons_and_bars() {
    for profile in [Profile::Mac, Profile::Windows] {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("preview");
        let input = tmp.path().join("source");
        fs::create_dir(&input).unwrap();
        let now = "2026-01-15T12:00[UTC]".parse::<Zoned>().unwrap();
        let ms = now.timestamp().as_millisecond();
        let week = WeekStart::Monday;
        let bounds = Bounds::at(ms, TimeZone::UTC, week).unwrap();
        let mut writer = History::open(&base, Source::Codex, profile).unwrap();
        log(&input, "first", 1200);
        writer.refresh(std::slice::from_ref(&input), ms).unwrap();
        let publication = History::open(&base, Source::Codex, profile).unwrap();
        let reader = Store::read_only(&base.join("records/codex.sqlite"), Source::Codex).unwrap();

        let verify = |view: &Store, events, total| -> Result<(), Error> {
            let stats = view.statistics()?;
            let version = view.version()?;
            assert_eq!(stats.events, events);
            let result = report(view, &now, week, Selection::default())?;
            assert_eq!(result.data.version, version);
            assert_eq!(result.stats, stats);
            assert_eq!(result.data.usage.total(), total);
            assert_eq!(result.comparison.unwrap().change, total);
            assert_eq!(result.buckets.iter().map(|b| b.tokens).sum::<i64>(), total);
            let info = view.conversation(&now, 7, true)?;
            assert_eq!(info.version, version);
            assert_eq!(info.messages.all.total, events as i64);
            assert_eq!(info.tools.all.total, events as i64);
            Ok(())
        };
        reader
            .read_consistently(|view| -> Result<(), Error> {
                let version = view.version()?;
                log(&input, "second", 150);
                writer.refresh(std::slice::from_ref(&input), ms)?;
                assert_ne!(version, writer.store.version()?);
                verify(view, 1, 1200)
            })
            .unwrap();
        verify(&reader, 2, 1350).unwrap();

        let interrupted = publication
            .store
            .read_consistently(|view| -> Result<(), Error> {
                let before = view.statistics()?;
                writer.store.clear(ms)?;
                let (provider, coverage) =
                    publication.project_with_coverage(bounds, &TimeZone::UTC)?;
                assert_eq!(
                    coverage.map(|c| c.periods),
                    (profile == Profile::Mac).then_some([false; 4])
                );
                assert_eq!(
                    coverage.and_then(|c| c.week),
                    (profile == Profile::Mac).then_some([false; 7])
                );
                assert_eq!(before.events, 2);
                assert_eq!(
                    provider.local_usage.unwrap().totals[&Period::Today].total(),
                    1350
                );
                if profile == Profile::Mac {
                    assert_eq!(provider.history.unwrap().total_tokens, 1350);
                }
                verify(view, 2, 1350)?;
                Err(Error::Invalid)
            });
        assert!(matches!(interrupted, Err(Error::Invalid)));
        // The next read after cancelling a projection must observe the new epoch.
        verify(&publication.store, 0, 0).unwrap();
        verify(&reader, 0, 0).unwrap();
        let (projected, coverage) = publication
            .project_with_coverage(bounds, &TimeZone::UTC)
            .unwrap();
        assert_eq!(
            coverage.map(|c| c.periods),
            (profile == Profile::Mac).then_some([true; 4])
        );
        assert_eq!(coverage.and_then(|c| c.week), None);
        assert_eq!(
            projected.local_usage.unwrap().totals[&Period::Today].total(),
            0
        );
    }
}
