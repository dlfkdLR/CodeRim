//! File and SQLite regressions using only disposable, synthetic data.
mod copies;
mod corrections;
mod rebuild;
use super::*;
use coderim_domain::{UsageEvent, periods::WeekStart};
use coderim_ingest::{ImageEvent, MAX_BATCH_BYTES, Platform};
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
};

const NOW: i64 = 1_768_478_400_000;
const PLATFORMS: [Platform; 2] = [Platform::Mac, Platform::Windows];
const META: &str = r#"{"type":"session_meta","payload":{"id":"session"}}"#;

fn collector(platform: Platform) -> Collector<'static> {
    Collector {
        project_key: b"synthetic-project-key",
        platform,
        lines_per_batch: 1024,
    }
}

fn append(path: &Path, bytes: &[u8]) {
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
}

fn usage(input: i64, read: i64, write: i64, output: i64) -> Value {
    json!({"input_tokens":input, "cached_input_tokens":read, "cache_write_input_tokens":write, "output_tokens":output})
}

fn token(time: &str, cumulative: &Value, last: &Value) -> String {
    json!({"type":"event_msg","timestamp":format!("2026-01-15T{time}Z"),"payload":{
        "type":"token_count","info":{"last_token_usage":last,"total_token_usage":cumulative}
    }})
    .to_string()
}

fn first() -> String {
    let value = usage(100, 20, 5, 10);
    token("11:30:00", &value, &value)
}

fn bounds() -> Bounds {
    Bounds::at(NOW, TimeZone::UTC, WeekStart::Monday).unwrap()
}

#[test]
fn empty_placeholders_do_not_commit_per_file_and_later_appends_are_collected() {
    for platform in PLATFORMS {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
        let collect = collector(platform);
        let first_path = dir.path().join("first.jsonl");
        fs::write(&first_path, []).unwrap();
        // The first file still binds the database to the selected platform.
        assert_eq!(
            collect
                .collect(&mut store, &first_path, NOW)
                .unwrap()
                .batches,
            1
        );
        let version = store.version().unwrap();
        let path = dir.path().join("waiting.jsonl");
        fs::write(&path, []).unwrap();
        for _ in 0..2 {
            assert_eq!(
                collect.collect(&mut store, &path, NOW).unwrap(),
                Scan::default()
            );
            assert_eq!(store.version().unwrap(), version);
        }
        let data = format!("{META}\n{}\n", first());
        let raced = collect.collect_with(&mut store, &path, NOW, |stage| {
            if stage == Progress::Verifying {
                append(&path, data.as_bytes());
            }
            Ok(())
        });
        assert!(matches!(raced, Err(Error::SourceChanged)));
        assert_eq!(store.version().unwrap(), version);
        assert_eq!(collect.collect(&mut store, &path, NOW).unwrap().changed, 1);
        // Invalidating checkpoints leaves source ownership behind. An empty
        // replacement of a known file must still follow the normal replay path.
        store.invalidate_checkpoints().unwrap();
        fs::write(&path, []).unwrap();
        assert_eq!(collect.collect(&mut store, &path, NOW).unwrap().batches, 1);
        assert_eq!(store.event_count().unwrap(), 1);
    }
}

#[test]
fn polling_partial_files_is_metadata_only_and_append_retries_just_one_tail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.jsonl");
    let other = dir.path().join("b.jsonl");
    let db = dir.path().join("usage.db");
    let filler = format!("{}\n", " ".repeat(400_000));
    let prefix = format!("{META}\r\n{}\r\n{}", first(), filler.repeat(3));
    let pending = format!(
        r#"{{"type":"turn_context","ignored":"{}","payload":{{"cwd":"/synthetic/한글"}}}}"#,
        "x".repeat(80_000)
    );
    let split = pending.find('한').unwrap() + 1;
    let mut bytes = prefix.as_bytes().to_vec();
    bytes.extend_from_slice(&pending.as_bytes()[..split]);
    fs::write(&path, &bytes).unwrap();
    fs::write(&other, format!("{META}\n{}\n", first())).unwrap();
    let collect = collector(Platform::Mac);
    let mut store = Store::open(&db, Source::Codex).unwrap();
    let cold = collect.collect(&mut store, &path, NOW).unwrap();
    assert!(cold.incomplete);
    assert_eq!(cold.changed, 1);
    assert_eq!(
        (cold.parsed_bytes, cold.verified_bytes),
        (bytes.len() as u64, 0)
    );
    assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 110);
    let copy = collect.collect(&mut store, &other, NOW).unwrap();
    assert_eq!(copy.changed, 0);
    assert!(store.cached.borrow().is_some());
    let version = store.version().unwrap();
    drop(store);
    let mut store = Store::open(&db, Source::Codex).unwrap();
    for _ in 0..3 {
        let scan = collect.collect(&mut store, &path, NOW).unwrap();
        assert_eq!(
            scan,
            Scan {
                incomplete: true,
                ..Scan::default()
            }
        );
        assert_eq!(
            collect.collect(&mut store, &other, NOW).unwrap(),
            Scan::default()
        );
    }
    assert_eq!(version, store.version().unwrap());
    let delta = token("11:31:00", &usage(130, 22, 5, 20), &usage(30, 2, 0, 10));
    append(&path, &pending.as_bytes()[split..]);
    append(&path, format!("\r\n{delta}\r\n").as_bytes());
    let resumed = collect.collect(&mut store, &path, NOW).unwrap();
    assert!(!resumed.incomplete);
    assert_eq!(resumed.changed, 1);
    assert_eq!(resumed.verified_bytes, prefix.len() as u64);
    assert_eq!(
        resumed.parsed_bytes,
        (pending.len() + delta.len() + 4) as u64
    );
    assert_eq!(
        collect.collect(&mut store, &other, NOW).unwrap(),
        Scan::default()
    );
    let mut query = Query::all(NOW);
    query.dimension = Dimension::Project;
    let result = store.analyze(&query).unwrap();
    assert_eq!(result.usage.total(), 150);
    assert_eq!(result.groups.len(), 1);
    assert_eq!(result.groups[0].label, "한글");
}

#[test]
fn a_nonterminal_commit_is_never_mistaken_for_partial_eof() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("log.jsonl");
    let db = dir.path().join("usage.db");
    fs::write(&path, format!("{META}\n{}\n", first())).unwrap();
    let mut collect = collector(Platform::Mac);
    collect.lines_per_batch = 1;
    let mut store = Store::open(&db, Source::Codex).unwrap();
    let result = collect.collect_with(&mut store, &path, NOW, |stage| {
        if stage == Progress::AfterCommit {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(store.event_count().unwrap(), 0);
    drop(store);
    let mut store = Store::open(&db, Source::Codex).unwrap();
    let resumed = collect.collect(&mut store, &path, NOW).unwrap();
    assert_eq!(resumed.verified_bytes, (META.len() + 1) as u64);
    assert_eq!(resumed.parsed_bytes, (first().len() + 1) as u64);
    assert_eq!(resumed.changed, 1);
    assert_eq!(store.event_count().unwrap(), 1);
}

#[test]
fn oversized_tail_exactly_at_batch_boundary_is_still_incomplete() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("log.jsonl");
    let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
    fs::write(&path, vec![b'x'; MAX_BATCH_BYTES]).unwrap();
    let collect = collector(Platform::Windows);
    let first_scan = collect.collect(&mut store, &path, NOW).unwrap();
    assert!(first_scan.incomplete);
    assert_eq!(
        collect.collect(&mut store, &path, NOW).unwrap(),
        Scan {
            incomplete: true,
            ..Scan::default()
        }
    );
    append(&path, format!("\n{META}\n{}\n", first()).as_bytes());
    let next = collect.collect(&mut store, &path, NOW).unwrap();
    assert!(!next.incomplete && !next.replaced);
    assert_eq!(next.changed, 1);
    assert_eq!(next.verified_bytes, MAX_BATCH_BYTES as u64);
    let data = store.analyze(&Query::all(NOW)).unwrap();
    assert!(data.partial);
    assert_eq!(data.partial_cause, Some(PartialCause::OversizedRecord));
}

#[test]
fn middle_rewrite_plus_append_and_truncation_during_verification() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("log.jsonl");
    let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
    let pad = format!("{}\n", " ".repeat(360_000));
    let text = format!("{pad}{META}\n{}\n{pad}", first());
    fs::write(&path, &text).unwrap();
    let collect = collector(Platform::Mac);
    assert_eq!(collect.collect(&mut store, &path, NOW).unwrap().changed, 1);
    let mut f = fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.seek(SeekFrom::Start(text.find("11:30:00").unwrap() as u64))
        .unwrap();
    f.write_all(b"11:31:00").unwrap();
    append(&path, b"\n");
    let replay = collect.collect(&mut store, &path, NOW).unwrap();
    assert!(replay.replaced);
    assert_eq!(replay.verified_bytes, text.len() as u64);
    assert_eq!(replay.changed, 1);
    let version = store.version().unwrap();
    append(&path, b"\n");
    let interrupted = collect.collect_with(&mut store, &path, NOW, |stage| {
        if stage == Progress::Verifying {
            f.set_len(0)?;
        }
        Ok(())
    });
    assert!(matches!(interrupted, Err(Error::SourceChanged)));
    assert_eq!(store.version().unwrap(), version);
    let truncated = collect.collect(&mut store, &path, NOW).unwrap();
    assert!(truncated.replaced);
    assert_eq!(truncated.parsed_bytes, 0);
    assert_eq!(store.event_count().unwrap(), 2);
}

#[test]
fn windows_duplicates_preserve_an_intact_input_split_in_both_orders() {
    let target = usage(40, 20, 20, 2);
    let repeated = token("12:00:00", &target, &usage(20, 0, 20, 1));
    let source = |prior: Value| {
        format!(
            "{META}\n{}\n{repeated}\n",
            token("11:59:59", &prior, &prior)
        )
    };
    let reads = source(usage(20, 0, 20, 1));
    let writes = source(usage(20, 20, 0, 1));
    for pair in [[&reads, &writes], [&writes, &reads]] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
        store.clear(NOW - 500).unwrap();
        for (index, body) in pair.iter().enumerate() {
            let file = dir.path().join(format!("{index}.jsonl"));
            fs::write(&file, body).unwrap();
            collector(Platform::Windows)
                .collect(&mut store, &file, NOW)
                .unwrap();
            assert_eq!(store.event_count().unwrap(), 1);
            assert!(store.summary(bounds()).unwrap().totals[3].is_valid());
        }
        let sum = store.summary(bounds()).unwrap().totals[3];
        assert_eq!(
            sum,
            Usage {
                input: 20,
                cached: 20,
                cache_write: Some(0),
                output: 1
            }
        );
    }
}

#[test]
fn richer_copy_supplies_missing_model_write_split_and_context_only_once() {
    for platform in PLATFORMS {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
        let empty = dir.path().join("old.jsonl");
        let complete = dir.path().join("new.jsonl");
        let mut plain = usage(100, 20, 5, 10);
        plain
            .as_object_mut()
            .unwrap()
            .remove("cache_write_input_tokens");
        fs::write(
            &empty,
            format!("{META}\n{}\n", token("11:30:00", &plain, &plain)),
        )
        .unwrap();
        let turn =
            r#"{"type":"turn_context","payload":{"model":"GPT-5.6","cwd":"/synthetic/Orion"}}"#;
        fs::write(&complete, format!("{META}\n{turn}\n{}\n", first())).unwrap();
        let collect = collector(platform);
        assert_eq!(collect.collect(&mut store, &empty, NOW).unwrap().changed, 1);
        assert_eq!(store.summary(bounds()).unwrap().totals[3].cache_write, None);
        assert_eq!(store.analyze(&Query::all(NOW)).unwrap().cost.subtotal, None);
        assert_eq!(
            collect.collect(&mut store, &complete, NOW).unwrap().changed,
            1
        );
        assert_eq!(store.event_count().unwrap(), 1);
        let result = store.analyze(&Query::all(NOW)).unwrap();
        assert_eq!(result.usage.total(), 110);
        assert_eq!(result.usage.cache_write, Some(5));
        assert_eq!(result.groups[0].key, "gpt-5.6");
        assert_eq!(result.cost.subtotal.unwrap().nanos(), 533_000);
        assert_eq!(store.summary(bounds()).unwrap().totals[3], result.usage);
        store.invalidate_checkpoints().unwrap();
        assert_eq!(collect.collect(&mut store, &empty, NOW).unwrap().changed, 0);
        assert_eq!(
            collect.collect(&mut store, &complete, NOW).unwrap().changed,
            0
        );
        assert_eq!(store.analyze(&Query::all(NOW)).unwrap().cost, result.cost);
    }
}

fn claude_stream(at: &str, id: &str) -> Value {
    json!({"type":"assistant","timestamp":format!("2026-01-15T{at}Z"),"sessionId":"session",
    "message":{"id":id,"role":"assistant","model":"claude-sonnet-4-6",
    "usage":{"input_tokens":10,"cache_read_input_tokens":5,"cache_creation_input_tokens":8,"output_tokens":3}}})
}

#[test]
fn pre_clear_stream_without_valid_counters_excludes_future_revisions_across_files() {
    for platform in PLATFORMS {
        for damaged in [false, true] {
            for reversed in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let db = dir.path().join("usage.db");
                let mut store = Store::open(&db, Source::Claude).unwrap();
                store.clear(NOW - 1000).unwrap();
                let mut old = claude_stream("11:59:59", "blocked");
                if damaged {
                    old["message"]["usage"] = Value::Null;
                } else {
                    old["message"].as_object_mut().unwrap().remove("usage");
                }
                let new = claude_stream("12:00:00", "blocked");
                let fresh = claude_stream("12:00:00", "fresh");
                let before = dir.path().join("before.jsonl");
                let after = dir.path().join("after.jsonl");
                fs::write(&before, format!("{old}\n")).unwrap();
                fs::write(&after, format!("{new}\n{fresh}\n")).unwrap();
                let collect = collector(platform);
                let paths = if reversed {
                    [&after, &before]
                } else {
                    [&before, &after]
                };
                for path in paths {
                    collect.collect(&mut store, path, NOW).unwrap();
                    let _ = store.summary(bounds()).unwrap();
                }
                assert_eq!(store.event_count().unwrap(), 1);
                assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 26);
                drop(store);
                let mut store = Store::open(&db, Source::Claude).unwrap();
                let copy = dir.path().join("copy.jsonl");
                fs::copy(&after, &copy).unwrap();
                assert_eq!(collect.collect(&mut store, &copy, NOW).unwrap().changed, 0);
                assert_eq!(store.event_count().unwrap(), 1);
                assert_eq!(store.import_counts().unwrap().1, 1);
            }
        }
    }
}

fn sample(id: &str, at: i64, model: Option<&str>, write: Option<i64>) -> UsageEvent {
    UsageEvent {
        provider: "codex".into(),
        id: id.into(),
        occurred_ms: at,
        model: model.map(str::to_owned),
        usage: Usage {
            input: 100,
            cached: 10,
            cache_write: write,
            output: 20,
        },
        ..Default::default()
    }
}

#[test]
fn every_group_uses_whole_interval_pricing_coverage() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
    let mut tx = store.begin(store.version().unwrap()).unwrap();
    let premium = Some("gpt-6-astra");
    let yesterday = NOW - 86_400_000;
    let mut complete = sample("one", yesterday, premium, Some(5));
    complete.project_id = Some("different".into());
    complete.session_id = Some("child".into());
    complete.parent_id = Some("parent".into());
    tx.event(&complete).unwrap();
    tx.event(&sample("missing", NOW, premium, None)).unwrap();
    tx.event(&sample("known", NOW, Some("gpt-5.5"), None))
        .unwrap();
    tx.commit().unwrap();
    for dimension in [
        Dimension::Model,
        Dimension::Day,
        Dimension::Session,
        Dimension::Role,
        Dimension::Project,
    ] {
        let mut query = Query::all(NOW);
        query.dimension = dimension;
        let result = store.analyze(&query).unwrap();
        assert_eq!(result.cost.excluded_models, ["gpt-6-astra"]);
        assert_eq!(result.cost.excluded_tokens, 240);
        assert_eq!(result.usage.total(), 360);
        let priced = result.cost.subtotal.unwrap().nanos();
        assert_eq!(priced, 1_055_000);
        let groups = &result.groups;
        assert_eq!(
            groups
                .iter()
                .map(|g| g.cost.subtotal.unwrap_or_default().nanos())
                .sum::<i128>(),
            priced
        );
        assert_eq!(
            groups.iter().map(|g| g.cost.excluded_tokens).sum::<i64>(),
            240
        );
        assert_eq!(groups.iter().map(|g| g.usage.total()).sum::<i64>(), 360);
        query.through_ms = yesterday;
        let limited = store.analyze(&query).unwrap();
        assert!(limited.cost.excluded_models.is_empty());
        assert_eq!(limited.cost.subtotal.unwrap().nanos(), 1_922_500);
    }
}

#[test]
fn unknown_drilldowns_and_session_fallback_match_the_displayed_groups() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
    let mut tx = store.begin(store.version().unwrap()).unwrap();
    let mut known = sample("known", NOW, Some("gpt-5.5"), None);
    known.session_id = Some("s1".into());
    tx.event(&known).unwrap();
    tx.session(&Session {
        id: "s1".into(),
        project_id: Some("p1".into()),
        project_name: Some("Orion".into()),
        ..Default::default()
    })
    .unwrap();
    tx.event(&sample("unknown", NOW, None, None)).unwrap();
    tx.image(&ImageEvent {
        id: "orphan".into(),
        session_id: None,
        occurred_ms: NOW,
        sub_ms_ns: 0,
        count: 2,
        position: 1,
    })
    .unwrap();
    tx.image(&ImageEvent {
        id: "known".into(),
        session_id: Some("s1".into()),
        occurred_ms: NOW,
        sub_ms_ns: 0,
        count: 3,
        position: 2,
    })
    .unwrap();
    tx.commit().unwrap();
    for dimension in [Dimension::Model, Dimension::Session, Dimension::Project] {
        let mut query = Query::all(NOW);
        query.dimension = dimension;
        let result = store.analyze(&query).unwrap();
        assert_eq!(result.images, 5);
        assert_eq!(result.groups.len(), 2);
        for group in &result.groups {
            match dimension {
                Dimension::Model => query.model = Some(&group.key),
                Dimension::Session => query.session_id = Some(&group.key),
                Dimension::Project => query.project_id = Some(&group.key),
                _ => unreachable!(),
            }
            let selected = store.analyze(&query).unwrap();
            assert_eq!(selected.groups, std::slice::from_ref(group));
            assert_eq!(selected.usage, group.usage);
            if group.key == "p1" {
                assert_eq!(group.label, "Orion");
            }
            if group.key != "unknown" {
                assert_eq!(selected.images, 3);
            } else if dimension == Dimension::Session {
                assert_eq!(selected.images, 2);
            }
        }
    }
}

#[test]
fn one_claude_batch_can_cover_multiple_agents_and_one_parent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("log.jsonl");
    let mut store = Store::open(&dir.path().join("usage.db"), Source::Claude).unwrap();
    let mut agent1 = claude_stream("11:59:57", "first");
    agent1["agentId"] = json!("one");
    let mut agent2 = claude_stream("11:59:58", "second");
    agent2["agentId"] = json!("two");
    let parent = claude_stream("11:59:59", "third");
    fs::write(&path, format!("{agent1}\n{agent2}\n{parent}\n")).unwrap();
    let collect = collector(Platform::Mac);
    assert_eq!(collect.collect(&mut store, &path, NOW).unwrap().changed, 3);
    assert_eq!(
        store
            .db
            .query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        3
    );
    let mut query = Query::all(NOW);
    query.dimension = Dimension::Role;
    let results = store.analyze(&query).unwrap();
    assert_eq!(results.groups[0].key, "child");
    assert_eq!(results.groups[0].sessions, 2);
    assert_eq!(results.groups[0].usage.total(), 52);
    assert_eq!(results.groups[1].key, "main");
    assert_eq!(results.groups[1].usage.total(), 26);
    assert_eq!(results.cost.excluded_tokens, 78);
    assert_eq!(results.cost.subtotal, None);
}

const CURRENT: &str = include_str!("../../../compat/baseline/macos/inputs/codex/current.jsonl");

fn split_fixture(overlap: bool) -> (String, String) {
    let rows = CURRENT.lines().collect::<Vec<_>>();
    let left = rows[..2 + usize::from(overlap)].join("\n") + "\n";
    let right = format!("{}\n{}\n", rows[0], rows[2..].join("\n"));
    (left, right)
}

fn unresolved(store: &Store) -> i64 {
    store
        .db
        .query_row("SELECT count(*) FROM codex_continuations", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn codex_rotation_matches_the_full_swift_fixture_even_in_reverse_order() {
    for overlap in [false, true] {
        let (left, right) = split_fixture(overlap);
        for pair in [[&left, &right], [&right, &left]] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("usage.db");
            let mut collect = collector(Platform::Mac);
            collect.lines_per_batch = 1;
            for (index, source) in pair.iter().enumerate() {
                let mut store = Store::open(&db, Source::Codex).unwrap();
                let file = dir.path().join(format!("{index}.jsonl"));
                fs::write(&file, source).unwrap();
                collect.collect(&mut store, &file, NOW).unwrap();
                if index == 0 && *source == &right {
                    assert_eq!(unresolved(&store), 1);
                    let data = store.analyze(&Query::all(NOW)).unwrap();
                    assert!(data.partial);
                    assert_eq!(data.partial_cause, Some(PartialCause::UnresolvedBaseline));
                    assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 1_200);
                }
            }
            let mut store = Store::open(&db, Source::Codex).unwrap();
            assert_eq!(store.event_count().unwrap(), 3);
            assert_eq!(unresolved(&store), 0);
            let result = store.analyze(&Query::all(NOW)).unwrap();
            assert!(!result.partial);
            assert_eq!(result.partial_cause, None);
            assert_eq!(result.images, 1);
            assert_eq!(
                result.usage,
                Usage {
                    input: 1150,
                    cached: 455,
                    cache_write: None,
                    output: 215
                }
            );
            assert_eq!(
                store.summary(bounds()).unwrap().totals.map(Usage::total),
                [1_200, 1_255, 1_365, 1_365]
            );
            let all = dir.path().join("all.jsonl");
            fs::write(&all, CURRENT).unwrap();
            assert_eq!(collect.collect(&mut store, &all, NOW).unwrap().changed, 0);
            assert_eq!(store.event_count().unwrap(), 3);
            assert_eq!(store.statistics().unwrap().images, 1);
        }
    }
}

#[test]
fn candidate_requires_the_same_session_time_order_and_exact_counters() {
    let (left, right) = split_fixture(false);
    for mismatch in [
        left.replace("current-session", "unrelated-session"),
        left.replace("2026-01-10", "2026-01-14"),
        left.replace("\"input_tokens\":100", "\"input_tokens\":99"),
        left.replace("\"cached_input_tokens\":40", "\"cached_input_tokens\":39"),
        left.replace("\"output_tokens\":10", "\"output_tokens\":9"),
        format!("{left}unfinished"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
        let collect = collector(Platform::Mac);
        for (index, source) in [&mismatch, &right].iter().enumerate() {
            let path = dir.path().join(format!("{index}.jsonl"));
            fs::write(&path, source).unwrap();
            collect.collect(&mut store, &path, NOW).unwrap();
        }
        assert_eq!(store.event_count().unwrap(), 2);
        assert_eq!(unresolved(&store), 1);
        assert!(store.analyze(&Query::all(NOW)).unwrap().partial);
        store.clear(NOW).unwrap();
        assert_eq!(unresolved(&store), 0);
        let full = dir.path().join("full.jsonl");
        fs::write(&full, CURRENT).unwrap();
        assert_eq!(collect.collect(&mut store, &full, NOW).unwrap().changed, 0);
        assert_eq!(store.statistics().unwrap().images, 0);
    }
}

#[test]
fn migration_counter_can_prove_a_rotated_source_without_replaying_history() {
    use coderim_ingest::{NormalizationState, session_key};
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
    let session = session_key(Source::Codex, "current-session", Platform::Mac);
    let mut tx = store.begin(store.version().unwrap()).unwrap();
    tx.legacy_counter(
        &session,
        &NormalizationState {
            high_water: Some(Usage {
                input: 100,
                cached: 40,
                cache_write: None,
                output: 10,
            }),
            last_observed_ms: Some(NOW - 5 * 86_400_000),
            ..Default::default()
        },
    )
    .unwrap();
    tx.commit().unwrap();
    let (_, right) = split_fixture(false);
    let path = dir.path().join("post.jsonl");
    fs::write(&path, right).unwrap();
    assert_eq!(
        collector(Platform::Mac)
            .collect(&mut store, &path, NOW)
            .unwrap()
            .changed,
        2
    );
    assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 1_255);
    assert_eq!(unresolved(&store), 0);
}

#[test]
fn authenticated_v18_image_prefix_survives_append_and_full_dated_replay() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
    let path = dir.path().join("images.jsonl");
    let collect = collector(Platform::Mac);
    let image = |day: u32, ordinal: u32| {
        json!({"type":"response_item","ordinal":ordinal,
            "timestamp":format!("2026-01-{day:02}T10:00:00Z"),
            "payload":{"type":"message","role":"user",
                "content":[{"type":"input_image","image_url":"synthetic"}]}
        })
        .to_string()
    };
    let header =
        r#"{"type":"session_meta","timestamp":"2026-01-10T09:00:00Z","payload":{"id":"s1"}}"#;
    let prefix = format!("{header}\n{}\n{}\n", image(10, 1), image(10, 2));
    fs::write(&path, &prefix).unwrap();
    collect.collect(&mut store, &path, NOW).unwrap();
    // Recreate the projection after an Apple v18 migration. Its HMAC is
    // valid, but historical attachments have only a per-session count.
    store
        .db
        .execute_batch(
            "DELETE FROM images;
         UPDATE sessions SET legacy_image_count=2;
         UPDATE checkpoints SET stamp='legacy:fixture';
         INSERT INTO legacy_sources SELECT source,0,0,0,0 FROM checkpoints;",
        )
        .unwrap();
    let added = format!("{}\n", image(15, 3));
    append(&path, added.as_bytes());
    let delta = collect.collect(&mut store, &path, NOW).unwrap();
    assert_eq!(delta.verified_bytes, prefix.len() as u64);
    assert_eq!(delta.parsed_bytes, added.len() as u64);
    assert!(!delta.replaced);
    let check = |store: &Store| {
        assert_eq!(store.statistics().unwrap().images, 3);
        assert_eq!(store.analyze(&Query::all(NOW)).unwrap().images, 3);
        assert_eq!(
            store
                .analyze(&Query::all(bounds().today - 1))
                .unwrap()
                .images,
            2
        );
        let mut today = Query::all(NOW);
        today.from_ms = bounds().today;
        assert_eq!(store.analyze(&today).unwrap().images, 1);
    };
    check(&store);
    let copy = dir.path().join("copied.jsonl");
    fs::copy(&path, &copy).unwrap();
    collect.collect(&mut store, &copy, NOW).unwrap();
    check(&store);
    store.clear(NOW).unwrap();
    for path in [&path, &copy] {
        collect.collect(&mut store, path, NOW).unwrap();
    }
    assert_eq!(store.statistics().unwrap().images, 0);
}

#[test]
fn seven_and_thirty_day_rollups_have_inclusive_boundaries_and_no_future_cost() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
    let mut tx = store.begin(store.version().unwrap()).unwrap();
    let midnight = bounds().today;
    let seven = midnight - 6 * 86_400_000;
    let thirty = midnight - 29 * 86_400_000;
    for (i, at) in [thirty - 1, thirty, seven - 1, seven, NOW, NOW + 1]
        .into_iter()
        .enumerate()
    {
        let mut row = sample(&i.to_string(), at, Some("gpt-5.5"), None);
        row.project_id = Some(format!("p{}", i % 2));
        row.project_name = Some(if i % 2 == 0 { "Orion" } else { "Lyra" }.into());
        row.session_id = Some(format!("session{i}"));
        tx.event(&row).unwrap();
    }
    tx.commit().unwrap();
    for (start, expected, matching) in [(seven, 2, 1), (thirty, 4, 2), (i64::MIN, 5, 3)] {
        let mut query = Query::all(NOW);
        query.dimension = Dimension::Day;
        query.from_ms = start;
        let all = store.analyze(&query).unwrap();
        assert_eq!(all.usage.total(), expected * 120);
        assert_eq!(
            all.cost.subtotal.unwrap().nanos(),
            i128::from(expected) * 1_055_000
        );
        assert_eq!(all.groups.len(), expected as usize);
        query.search = "oRiON";
        let selected = store.analyze(&query).unwrap();
        assert_eq!(selected.usage.total(), matching * 120);
        query.search = "2026-01-15";
        assert_eq!(store.analyze(&query).unwrap().usage.total(), 120);
    }
}

#[test]
fn indexed_day_buckets_use_local_midnight_across_both_dst_transitions() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
    let mut tx = store.begin(store.version().unwrap()).unwrap();
    let times = [
        "2026-03-08T08:00:00Z",
        "2026-03-09T06:59:59.999Z",
        "2026-03-09T07:00:00Z",
        "2026-11-01T07:00:00Z",
        "2026-11-02T07:59:59.999Z",
        "2026-11-02T08:00:00Z",
    ];
    for time in times {
        let at = time.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        tx.event(&sample(time, at, Some("gpt-5.5"), None)).unwrap();
    }
    tx.commit().unwrap();
    let mut query = Query::all(i64::MAX);
    query.dimension = Dimension::Day;
    query.zone = TimeZone::get("America/Los_Angeles").unwrap();
    let days = store.analyze(&query).unwrap().groups;
    assert_eq!(
        days.iter()
            .map(|g| (g.key.as_str(), g.events))
            .collect::<Vec<_>>(),
        [
            ("2026-03-08", 2),
            ("2026-11-01", 2),
            ("2026-03-09", 1),
            ("2026-11-02", 1)
        ]
    );
}

#[test]
fn aggregate_overflow_never_exports_an_impossible_cache_split() {
    use coderim_domain::periods::Quality;
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
    let mut tx = store.begin(store.version().unwrap()).unwrap();
    let mut read = sample("a", NOW - 1, Some("gpt-5.4-mini"), Some(0));
    read.usage = Usage {
        input: i64::MAX,
        cached: i64::MAX,
        ..Usage::ZERO
    };
    let mut write = sample("b", NOW, Some("gpt-5.4-mini"), Some(1));
    write.usage = Usage {
        input: 1,
        cache_write: Some(1),
        ..Usage::ZERO
    };
    tx.event(&read).unwrap();
    tx.event(&write).unwrap();
    tx.commit().unwrap();
    let prior = store.analyze(&Query::all(NOW - 1)).unwrap();
    assert!(!prior.partial);
    assert_eq!(prior.partial_cause, None);
    assert_eq!(prior.usage.cache_write, Some(0));
    let result = store.analyze(&Query::all(NOW)).unwrap();
    assert!(result.partial && result.usage.is_valid());
    assert_eq!(result.partial_cause, Some(PartialCause::Overflow));
    assert_eq!(result.usage.total(), i64::MAX);
    assert_eq!(result.usage.cache_write, None);
    assert_eq!(
        result.cost.subtotal.unwrap().nanos(),
        i128::from(i64::MAX) * 75 + 750
    );
    let summary = store.summary(bounds()).unwrap();
    assert_eq!(summary.quality, Quality::Partial);
    assert!(summary.has_evidence);
    assert_eq!(summary.totals, [result.usage; 4]);
    store.record_sources(result.version.epoch, 2, 1).unwrap();
    assert_eq!(
        store.analyze(&Query::all(NOW)).unwrap().partial_cause,
        Some(PartialCause::Overflow)
    );
}

#[test]
fn legacy_partial_causes_keep_existing_calendar_coverage() {
    use coderim_domain::periods::Quality;
    let yesterday = bounds().today - 1;
    for (undated, through, backfill, periods) in [
        (false, None, false, [false; 4]),
        (true, None, false, [true; 4]),
        (false, Some(yesterday), false, [false, true, true, true]),
        (false, None, true, [false, false, false, true]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
        let mut tx = store.begin(store.version().unwrap()).unwrap();
        tx.restore_origin("macos", 18, "synthetic", NOW, 1, None)
            .unwrap();
        tx.restore_quality(undated, through).unwrap();
        tx.legacy_source("fixture", 0, 0, false, backfill).unwrap();
        tx.event(&sample("today", NOW, Some("gpt-5.5"), Some(0)))
            .unwrap();
        tx.commit().unwrap();
        assert_eq!(store.calendar_incomplete(bounds()).unwrap(), periods);
        let summary = store.summary(bounds()).unwrap();
        assert_eq!(summary.has_evidence, periods[3]);
        assert_eq!(
            summary.quality,
            if periods[1] {
                Quality::Partial
            } else {
                Quality::Exact
            }
        );
        // Pending backfill affects analytics across dates but only All Time
        // in the four summary periods.
        for (from_ms, partial) in [
            (yesterday, periods[3]),
            (bounds().today, undated || backfill),
        ] {
            let data = store
                .analyze(&Query {
                    from_ms,
                    ..Query::all(NOW)
                })
                .unwrap();
            assert_eq!(data.partial, partial);
            assert_eq!(data.partial_cause, partial.then_some(PartialCause::Legacy));
        }
    }
}

#[test]
fn conflicting_predecessor_copies_do_not_resolve_an_ambiguous_head() {
    let (left, right) = split_fixture(false);
    let conflicting = left.replace("\"cached_input_tokens\":40", "\"cached_input_tokens\":39");
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("usage.db"), Source::Codex).unwrap();
    // Both predecessor files belong to cleared history. They may establish
    // a baseline for later rows, never add their own usage back.
    store.clear(NOW - 5 * 86_400_000).unwrap();
    let collect = collector(Platform::Mac);
    for (index, data) in [&left, &conflicting, &right, &right].iter().enumerate() {
        let file = dir.path().join(format!("source-{index}.jsonl"));
        fs::write(&file, data).unwrap();
        collect.collect(&mut store, &file, NOW).unwrap();
    }
    assert_eq!(unresolved(&store), 2);
    assert!(store.analyze(&Query::all(NOW)).unwrap().partial);
    // A full copy explicitly establishes the identity and exact delta;
    // both partial markers can now be retired.
    let full = dir.path().join("full.jsonl");
    fs::write(&full, CURRENT).unwrap();
    assert_eq!(collect.collect(&mut store, &full, NOW).unwrap().changed, 1);
    assert_eq!(unresolved(&store), 0);
    assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 1_255);
}

#[test]
fn optional_rotation_projection_opens_prior_v1_without_modifying_a_reader() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v1.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("schema.sql")).unwrap();
    db.execute_batch(
        "INSERT INTO metadata(singleton,provider,revision) VALUES(1,'codex',9);
         INSERT INTO events(id,at,input,cached,output,position)
         VALUES('historical',1,100,32,7,0);",
    )
    .unwrap();
    drop(db);
    let has_projection = |store: &Store| {
        store
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='codex_continuations')",
                [],
                |r| r.get::<_, bool>(0),
            )
            .unwrap()
    };
    let reader = Store::read_only(&path, Source::Codex).unwrap();
    assert!(!has_projection(&reader));
    assert_eq!(reader.analyze(&Query::all(NOW)).unwrap().usage.total(), 107);
    drop(reader);
    let writer = Store::open(&path, Source::Codex).unwrap();
    assert!(has_projection(&writer));
    assert_eq!(writer.version().unwrap().revision, 9);
    assert_eq!(writer.analyze(&Query::all(NOW)).unwrap().usage.total(), 107);
    assert_eq!(
        writer
            .db
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        crate::SCHEMA
    );
    writer.integrity_check().unwrap();
}
