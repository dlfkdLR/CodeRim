use coderim_domain::Usage;
use coderim_ingest::{
    Batch, Checkpoint, Context, MAX_BATCH_BYTES, MAX_BATCH_LINES, MAX_LINE_BYTES, OVERSIZED_RECORD,
    Platform, Source, parse_codex_token, read_batch, read_batch_for,
};
use serde_json::{Value, json};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};

const CLOCK: i64 = 1_768_478_400_000;
const PLATFORMS: [Platform; 2] = [Platform::Mac, Platform::Windows];
const META: &str = r#"{"type":"session_meta","payload":{"id":"session","model":"GPT-5.5","cwd":"/private/Archive/../Orion/./"}}"#;

fn context(source: Source) -> Context<'static> {
    Context {
        source,
        filename: "/synthetic/rollout.jsonl",
        project_key: b"synthetic-project-key",
        cutoff_ms: None,
        now_ms: CLOCK,
    }
}

fn usage(input: i64, cached: i64, output: i64) -> Value {
    json!({"input_tokens": input, "cached_input_tokens": cached, "output_tokens": output})
}

fn token(seq: i64, total: Value, last: Value) -> String {
    json!({
        "type":"event_msg", "ordinal":seq, "timestamp":format!("2026-01-15T12:00:{seq:02}Z"),
        "payload":{"type":"token_count","info":{"last_token_usage":last, "total_token_usage":total}}
    })
    .to_string()
}

fn image(seq: i64, url: &str) -> String {
    json!({
        "type":"response_item", "ordinal":seq, "timestamp":format!("2026-01-15T12:00:{seq:02}Z"),
        "payload":{"type":"message","role":"user","content":[
            {"type":"input_text","text":"do-not-retain"},
            {"type":"input_image","image_url":url}
        ]}
    })
    .to_string()
}

fn batch(rows: &[&str], context: Context<'_>, platform: Platform) -> Batch {
    let mut input = rows.join("\r\n");
    input.push_str("\r\n");
    let mut reader = BufReader::with_capacity(7, input.as_bytes());
    let out = read_batch_for(&mut reader, &Checkpoint::default(), &context, 256, platform).unwrap();
    assert_eq!(out.checkpoint.offset, input.len() as u64);
    assert_eq!(out.lines, rows.len());
    assert!(!out.incomplete);
    out
}

fn reopen(state: &Checkpoint) -> Checkpoint {
    serde_json::from_slice(&serde_json::to_vec(state).unwrap()).unwrap()
}

#[test]
fn frozen_prefix_incomplete_append_and_reopen_only_count_complete_lines() {
    let a = usage(1000, 400, 200);
    let first = token(1, a.clone(), a);
    let next = token(2, usage(1100, 430, 250), usage(100, 30, 50));
    let mut file = tempfile::tempfile().unwrap();
    let prefix = format!("{META}\n{first}\n");
    file.write_all(prefix.as_bytes()).unwrap();
    file.write_all(&next.as_bytes()[..76]).unwrap();
    let size = file.stream_position().unwrap();
    file.write_all(&next.as_bytes()[76..]).unwrap();
    file.write_all(b"\n").unwrap();
    file.rewind().unwrap();

    let source = context(Source::Codex);
    let visible = BufReader::with_capacity(5, (&mut file).take(size));
    let a = read_batch(&mut { visible }, &Checkpoint::default(), &source, 100).unwrap();
    assert_eq!(a.checkpoint.offset, prefix.len() as u64);
    assert!(a.incomplete);
    assert_eq!(a.events[0].usage.total(), 1200);
    assert_eq!(a.events[0].model.as_deref(), Some("gpt-5.5"));
    let resume = reopen(&a.checkpoint);
    file.seek(SeekFrom::Start(resume.offset)).unwrap();
    let b = read_batch(&mut BufReader::new(file), &resume, &source, 100).unwrap();
    assert!(!b.incomplete);
    assert_eq!(b.events.len(), 1);
    assert_eq!(b.events[0].position, prefix.len() as u64);
    assert_eq!(
        a.events[0].usage.saturated_sum(b.events[0].usage).total(),
        1350
    );
    assert_eq!(b.events[0].session_id, a.events[0].session_id);
}

#[test]
fn oversized_line_is_quarantined_across_batches_and_restarts() {
    let source = context(Source::Codex);
    let invalid = vec![b'x'; MAX_BATCH_BYTES + MAX_LINE_BYTES];
    let mut reader = invalid.as_slice();
    let a = read_batch(&mut reader, &Checkpoint::default(), &source, 10).unwrap();
    assert!(a.checkpoint.skipping_oversized);
    assert!(a.checkpoint.offset <= (MAX_BATCH_BYTES + MAX_LINE_BYTES) as u64);
    assert_eq!(a.evidence.len(), 1);
    assert_eq!(a.evidence[0].reason, OVERSIZED_RECORD);
    assert_eq!(a.evidence[0].occurred_ms, CLOCK);
    assert!(a.checkpoint.normalization.high_water.is_none());
    let b = read_batch(&mut reader, &reopen(&a.checkpoint), &source, 10).unwrap();
    assert!(b.incomplete && b.checkpoint.skipping_oversized && b.evidence.is_empty());
    let swallowed = token(1, usage(10, 1, 1), usage(10, 1, 1));
    let valid = token(2, usage(100, 40, 20), usage(100, 40, 20));
    let rest = format!("{swallowed}\n{META}\n{valid}\n");
    let c = read_batch(&mut rest.as_bytes(), &reopen(&b.checkpoint), &source, 10).unwrap();
    assert_eq!(c.events.len(), 1);
    assert_eq!(c.events[0].usage.total(), 120);
    assert!(!c.checkpoint.skipping_oversized);
    assert!(c.checkpoint.normalization.partial);
}

#[test]
fn limits_and_failing_reader_do_not_commit_partial_work() {
    let many = "\n".repeat(MAX_BATCH_LINES + 2);
    let source = context(Source::Codex);
    let start = Checkpoint::default();
    assert!(read_batch(&mut many.as_bytes(), &start, &source, 0).is_err());
    let result = read_batch(&mut many.as_bytes(), &start, &source, usize::MAX).unwrap();
    assert_eq!(result.lines, MAX_BATCH_LINES);
    assert_eq!(result.checkpoint.offset, MAX_BATCH_LINES as u64);
    let impossible = Checkpoint {
        offset: u64::MAX,
        ..Default::default()
    };
    assert!(read_batch(&mut many.as_bytes(), &impossible, &source, 1).is_err());
    struct Interrupted;
    impl Read for Interrupted {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("synthetic read failure"))
        }
    }
    let mut input = BufReader::new(b"{}\n".as_slice().chain(Interrupted));
    assert!(read_batch(&mut input, &start, &source, 100).is_err());
    assert_eq!(start.offset, 0);
}

#[test]
fn inherited_counters_seed_the_first_owned_delta_and_skip_copied_images() {
    let header = r#"{"type":"session_meta","payload":{"id":"child","parent_thread_id":"parent","subagent_history_start_ordinal":3}}"#;
    let before = token(2, usage(100, 40, 20), usage(100, 40, 20));
    let after = token(5, usage(135, 47, 25), usage(35, 7, 5));
    for platform in PLATFORMS {
        let result = batch(
            &[
                header,
                META,
                &before,
                &image(3, "old"),
                &image(4, "new"),
                &after,
            ],
            context(Source::Codex),
            platform,
        );
        assert_eq!(result.events.len(), 1);
        assert_eq!(result.events[0].usage.total(), 40);
        assert!(result.events[0].parent_id.is_some());
        assert_eq!(result.images.len(), 1);
        assert_eq!(result.checkpoint.image_count, 1);
        assert_eq!(result.images[0].occurred_ms, CLOCK + 4000);
    }
}

#[test]
fn fork_without_ordinal_waits_for_new_task_start() {
    let header = r#"{"type":"session_meta","timestamp":"2026-01-15T12:00:00.999Z","payload":{"id":"child","forked_from_id":"parent"}}"#;
    let earlier = r#"{"type":"event_msg","timestamp":"2026-01-15T12:00:00Z","payload":{"type":"task_started","started_at":1768478399}}"#;
    let boundary = earlier.replace("1768478399", "1768478400");
    let before = token(1, usage(100, 40, 20), usage(100, 40, 20));
    let after = token(2, usage(135, 47, 25), usage(35, 7, 5));
    for platform in PLATFORMS {
        let result = batch(
            &[header, earlier, &before, &boundary, &after],
            context(Source::Codex),
            platform,
        );
        assert_eq!(result.events.len(), 1);
        assert_eq!(result.events[0].usage.total(), 40);
    }
}

#[test]
fn cache_write_can_be_enriched_across_commit_boundary_without_new_key() {
    let first = token(1, usage(100, 10, 20), usage(100, 10, 20));
    let mut enriched = usage(100, 10, 20);
    enriched["cache_write_input_tokens"] = json!(40);
    let second = token(2, enriched.clone(), enriched);
    for platform in PLATFORMS {
        let source = context(Source::Codex);
        let cold = batch(&[META, &first, &second], source, platform);
        let initial = batch(&[META, &first], source, platform);
        assert_eq!(cold.events.len(), 1);
        assert_eq!(cold.events[0].usage.total(), 120);
        assert_eq!(cold.events[0].usage.cache_write, Some(40));
        assert_eq!(initial.events[0].usage.cache_write, None);
        let appended = format!("{second}\n");
        let updated = read_batch_for(
            &mut appended.as_bytes(),
            &reopen(&initial.checkpoint),
            &source,
            5,
            platform,
        )
        .unwrap();
        assert_eq!(updated.events[0].id, initial.events[0].id);
        assert_eq!(updated.events[0], cold.events[0]);
    }
}

#[test]
fn clearing_keeps_counter_baseline_and_suppresses_old_images_and_evidence() {
    let before = token(1, usage(90, 40, 20), usage(90, 40, 20));
    let invalid = token(2, Value::Null, Value::Null);
    let after = token(5, usage(125, 47, 30), usage(35, 7, 10));
    for platform in PLATFORMS {
        let source = Context {
            cutoff_ms: Some(CLOCK + 3000),
            ..context(Source::Codex)
        };
        let output = batch(
            &[
                META,
                &before,
                &invalid,
                &image(3, "old"),
                &image(4, "new"),
                &after,
            ],
            source,
            platform,
        );
        assert_eq!(output.events.len(), 1);
        assert_eq!(output.events[0].usage.total(), 45);
        assert_eq!(output.images.len(), 1);
        assert!(output.evidence.is_empty());
    }
}

#[test]
fn stable_image_ids_do_not_store_payloads_or_conversation_text() {
    let data = "data:image/png;base64,private-attachment";
    let row = image(1, data);
    let mut json: Value = serde_json::from_str(&row).unwrap();
    json.as_object_mut().unwrap().remove("ordinal");
    let first = json.to_string();
    json["payload"]["content"][0]["text"] = json!("different prompt");
    let copy = serde_json::to_string_pretty(&json)
        .unwrap()
        .replace('\n', " ");
    json["payload"]["content"][1]["image_url"] = json!("different image");
    let second = json.to_string();
    json["payload"]["role"] = json!("assistant");
    for platform in PLATFORMS {
        let result = batch(
            &[META, &first, &copy, &second, &json.to_string()],
            context(Source::Codex),
            platform,
        );
        assert_eq!(result.images.len(), 3);
        assert_eq!(result.images[0].id, result.images[1].id);
        assert_ne!(result.images[0].id, result.images[2].id);
        let serialized = serde_json::to_string(&result).unwrap();
        for text in [
            data,
            "do-not-retain",
            "different prompt",
            "/private/",
            "/synthetic/",
            "synthetic-project-key",
        ] {
            assert!(!serialized.contains(text));
        }
    }
}

#[test]
fn date_precision_model_canonicalization_and_project_keys_survive_replay() {
    let row = token(1, usage(10, 4, 2), usage(10, 4, 2)).replace("01Z", "01.456123456Z");
    let older = token(2, usage(30, 8, 5), usage(20, 4, 3)).replace("02Z", "01.456123455Z");
    let moved = META.replace("/private/Archive/../Orion/./", "/private/Orion");
    let source = context(Source::Codex);
    let a = batch(&[META, &row, &older], source, Platform::Mac);
    let b = batch(&[&moved, &row], source, Platform::Mac);
    let c = batch(
        &[META, &row],
        Context {
            project_key: b"another synthetic key",
            ..source
        },
        Platform::Mac,
    );
    assert_eq!(a.events.len(), 1);
    assert_eq!(a.events[0].project_name.as_deref(), Some("Orion"));
    assert_eq!(a.events[0].project_id, b.events[0].project_id);
    assert_ne!(a.events[0].project_id, c.events[0].project_id);
    assert_eq!(a.events[0].id, b.events[0].id);
    assert_eq!(a.events[0].id, c.events[0].id);
    assert_eq!(a.checkpoint.normalization.last_sub_ms_ns, 123456);
    assert!(a.evidence.is_empty());
}

#[test]
fn malformed_values_and_positional_arrays_cannot_create_accounting_records() {
    let a = usage(10, 4, 2);
    let valid = token(1, a.clone(), a);
    for platform in PLATFORMS {
        assert_eq!(
            parse_codex_token(&vec![b'a'; MAX_LINE_BYTES + 1], platform).unwrap_err(),
            OVERSIZED_RECORD
        );
        for malformed in [
            "true",
            "false",
            "1000.0",
            "1.1",
            "-1",
            "1000000000001",
            "1e2",
            "null",
        ] {
            let line = valid.replace(
                "\"input_tokens\":10",
                &format!("\"input_tokens\":{malformed}"),
            );
            assert!(
                parse_codex_token(line.as_bytes(), platform).is_err(),
                "{line}"
            );
        }
        let object: Value = serde_json::from_str(&valid).unwrap();
        let array = json!(["event_msg", object["timestamp"], 1, object["payload"]]);
        assert!(parse_codex_token(array.to_string().as_bytes(), platform).is_err());
    }
}

fn claude() -> Value {
    json!({"type":"assistant","timestamp":"2026-01-15T12:00:01Z","sessionId":"session","message":{
        "role":"assistant","id":"message","model":"claude-sonnet-4-6",
        "usage":{"input_tokens":10,"output_tokens":5}}})
}

#[test]
fn platform_specific_claude_optional_values_and_identifier_parsing() {
    let mut null = claude();
    null["message"]["usage"]["cache_read_input_tokens"] = Value::Null;
    let mut unusual = claude();
    unusual["message"]["id"] = json!("has spaces");
    for (row, mac, win) in [(null, 1, 0), (unusual, 0, 1)] {
        for (platform, count) in [(Platform::Mac, mac), (Platform::Windows, win)] {
            let result = batch(&[&row.to_string()], context(Source::Claude), platform);
            assert_eq!(result.events.len(), count);
            assert_eq!(result.evidence.len(), 1 - count);
            if let Some(event) = result.events.first() {
                assert_eq!(
                    event.usage,
                    Usage {
                        input: 10,
                        cached: 0,
                        cache_write: Some(0),
                        output: 5
                    }
                );
            }
        }
    }
}

#[test]
fn copied_claude_response_cannot_pass_cutoff_in_either_order() {
    let before = claude().to_string();
    let after = before.replace("12:00:01", "12:00:10");
    for platform in PLATFORMS {
        let source = Context {
            cutoff_ms: Some(CLOCK + 5000),
            ..context(Source::Claude)
        };
        let fresh = batch(&[&after], source, platform);
        for rows in [
            [before.as_str(), after.as_str()],
            [after.as_str(), before.as_str()],
        ] {
            let result = batch(&rows, source, platform);
            assert!(result.events.is_empty());
            assert_eq!(result.excluded_ids, [fresh.events[0].id.clone()]);
        }
    }
}

#[test]
fn bom_fragmentation_and_line_boundaries_preserve_logical_positions() {
    let first = token(1, usage(10, 4, 3), usage(10, 4, 3));
    let prefix = format!("\u{feff}{META}\r\n\r\n \n")
        .replace("/private/Archive/../Orion/./", "/synthetic/Orion");
    let body = format!("{prefix}{first}\r\n");
    for platform in PLATFORMS {
        let run = |size| {
            let mut input = BufReader::with_capacity(size, body.as_bytes());
            read_batch_for(
                &mut input,
                &Checkpoint::default(),
                &context(Source::Codex),
                128,
                platform,
            )
            .unwrap()
        };
        let expected = run(body.len());
        assert_eq!(expected.events.len(), 1);
        assert_eq!(expected.events[0].position, prefix.len() as u64);
        assert_eq!(expected.events[0].project_name.as_deref(), Some("Orion"));
        assert_eq!(expected.lines, 4);
        assert!(expected.evidence.is_empty());
        for size in [1, 2, 3, 4, 7, 83, prefix.len(), body.len() - 1] {
            assert_eq!(run(size), expected, "fragment size {size}");
        }
        let second = format!("\u{feff}{first}");
        let misplaced = batch(&[META, &second], context(Source::Codex), platform);
        assert!(misplaced.events.is_empty());
        assert_eq!(misplaced.evidence.len(), 1);
    }
}

#[test]
fn rejected_claude_accounting_is_distinct_from_unmetered_stream_blocks() {
    let mut invalid = claude();
    invalid["message"]["usage"] = Value::Null;
    let mut missing = claude();
    missing["message"].as_object_mut().unwrap().remove("usage");
    let mut bad_agent = claude();
    bad_agent["agentId"] = json!(42);
    let mut bad_working_directory = claude();
    bad_working_directory["cwd"] = json!([1]);
    for platform in PLATFORMS {
        let source = context(Source::Claude);
        let invalid = batch(&[&invalid.to_string()], source, platform);
        assert!(invalid.events.is_empty());
        assert_eq!(invalid.evidence[0].occurred_ms, CLOCK + 1000);
        let missing = batch(&[&missing.to_string()], source, platform);
        assert!(missing.events.is_empty());
        assert_eq!(
            missing.evidence.len(),
            usize::from(platform == Platform::Windows)
        );
        for row in [&bad_agent, &bad_working_directory] {
            let result = batch(&[&row.to_string()], source, platform);
            assert_eq!(
                result.events.len(),
                usize::from(platform == Platform::Windows)
            );
            assert_eq!(
                result.evidence.len(),
                usize::from(platform == Platform::Mac)
            );
        }
    }
}

#[test]
fn stream_promoted_to_agent_keeps_project_in_either_order() {
    let mut main = claude();
    main["cwd"] = json!("/synthetic/Orion");
    let mut agent = claude();
    agent["agentId"] = json!("a1");
    agent["message"]["usage"]["output_tokens"] = json!(123);
    for platform in PLATFORMS {
        for pair in [[&agent, &main], [&main, &agent]] {
            let out = batch(
                &[&pair[0].to_string(), &pair[1].to_string()],
                context(Source::Claude),
                platform,
            );
            assert_eq!(out.events.len(), 1);
            let event = &out.events[0];
            assert!(event.parent_id.is_some());
            assert_eq!(event.project_name.as_deref(), Some("Orion"));
            assert_eq!(event.usage.total(), 133);
        }
    }
}

#[test]
fn windows_uses_utc_ticks_for_usage_and_original_offset_for_images() {
    // Fixed vectors computed separately from UsageLogSession's digest material.
    // An image ordinal must be a JSON integer.
    let mut row: Value = serde_json::from_str(&image(1, "synthetic:one")).unwrap();
    row["timestamp"] = json!("2026-01-15T21:00:01.456123456+09:00");
    let by_ordinal = row.to_string();
    row["ordinal"] = json!("1");
    row["payload"]["content"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":"input_image", "url":{"url":"synthetic:two"}}));
    let by_content = row.to_string();
    row["timestamp"] = json!("2026-01-15T12:00:01");
    row["payload"]["content"] = json!([{"type":"input_image","extra":{"b":"y","a":"x"}}]);
    let by_canonical = row.to_string();
    let token =
        token(1, usage(10, 4, 2), usage(10, 4, 2)).replace("12:00:01Z", "21:00:01.456123456+09:00");
    let out = batch(
        &[META, &by_ordinal, &by_content, &by_canonical, &token],
        context(Source::Codex),
        Platform::Windows,
    );
    assert_eq!(out.images.len(), 3);
    assert_eq!(out.checkpoint.image_count, 4);
    assert_eq!(out.images[0].occurred_ms, CLOCK + 1456);
    assert_eq!(
        out.images[0].id,
        "AEF83DC40E8CFD09A2BDD28A1EF0642B75A0D50FF24947D62EE4896802DCC1D8"
    );
    assert_eq!(
        out.images[1].id,
        "C4A6F2E7D68B6AC56305FBCEF51A9682CA9D65C203578051590CA159BDDD4457"
    );
    assert_eq!(
        out.images[2].id,
        "82A0E32A51DF9E582F8363FC03728995E73F5AAD9C8FC96D6254A4532B5D4716"
    );
    assert_eq!(
        out.events[0].id,
        "0F54B13A426E536170BA19BA0AE9892E06DE2A0FA57152B562FF5F9F98D9368B"
    );
    assert!(!serde_json::to_string(&out).unwrap().contains("synthetic:"));
}

#[test]
fn windows_image_replay_boundary_preserves_milliseconds() {
    let header = r#"{"type":"session_meta","timestamp":"2026-01-15T12:00:01.510Z","payload":{"id":"child","parent_thread_id":"parent"}}"#;
    let earlier = image(1, "previous").replace("01Z", "01.509Z");
    let mine = image(2, "current").replace("02Z", "01.510Z");
    let rows = [header, &earlier, &mine];
    let windows = batch(&rows, context(Source::Codex), Platform::Windows);
    assert_eq!(windows.images.len(), 1);
    assert_eq!(windows.images[0].occurred_ms, CLOCK + 1510);
    assert!(
        batch(&rows, context(Source::Codex), Platform::Mac)
            .images
            .is_empty()
    );
}

#[test]
fn repeated_snapshot_can_confirm_large_delta_across_a_checkpoint() {
    let mut base = usage(100, 0, 10);
    base["cache_write_input_tokens"] = json!(0);
    let mut total = usage(272_101, 0, 20);
    total["cache_write_input_tokens"] = json!(5);
    let mut last = usage(272_001, 0, 10);
    last["cache_write_input_tokens"] = json!(5);
    let first = token(1, base.clone(), base);
    let next = token(2, total.clone(), Value::Null);
    let confirm = token(3, total.clone(), last);
    let source = context(Source::Codex);
    for platform in PLATFORMS {
        let initial = batch(&[META, &first, &next], source, platform);
        assert_eq!(initial.events[1].high_context, None);
        let state = reopen(&initial.checkpoint);
        let data = format!("{confirm}\n");
        let delta = read_batch_for(&mut data.as_bytes(), &state, &source, 2, platform).unwrap();
        assert_eq!(delta.events.len(), 1);
        assert_eq!(delta.events[0].id, initial.events[1].id);
        assert_eq!(delta.events[0].high_context, Some(true));
        let cold = batch(&[META, &first, &next, &confirm], source, platform);
        assert_eq!(cold.events.len(), 2);
        assert_eq!(cold.events[1], delta.events[0]);
    }
}

#[test]
fn spawn_metadata_links_child_without_implying_a_transcript_replay() {
    let first = token(1, usage(23, 9, 8), usage(23, 9, 8));
    let spawn = |parent: &str| {
        json!({"subagent":{"thread_spawn":{
            "parent_thread_id":parent,"agent_nickname":"discard-nickname"
        }}})
    };
    let valid = spawn("parent");
    for platform in PLATFORMS {
        let source = context(Source::Codex);
        for (value, child) in [
            (valid.clone(), true),
            (json!(valid.to_string()), true),
            (spawn("child"), false),
            (spawn("../settings"), false),
            (json!("vscode"), false),
            (json!("malformed"), false),
            (json!({"forked_from_id":"other"}), false),
        ] {
            let header = json!({"type":"session_meta","payload":{
                "id":"child", "timestamp":"2026-01-15T12:00:00Z","source":value
            }});
            let out = batch(&[&header.to_string(), &first], source, platform);
            assert_eq!(out.events.len(), 1);
            assert_eq!(out.events[0].usage.total(), 31);
            assert_eq!(
                out.events[0].parent_id,
                child.then(|| coderim_ingest::session_key(Source::Codex, "parent", platform))
            );
            assert_eq!(out.checkpoint.session_started_ms, Some(CLOCK));
            assert!(!out.checkpoint.inherits_history);
            assert!(
                !serde_json::to_string(&out)
                    .unwrap()
                    .contains("discard-nickname")
            );
        }
    }
}

#[test]
fn clearing_streams_uses_the_same_message_id_even_if_the_old_session_field_is_missing() {
    let fresh = claude().to_string();
    let mut old = claude();
    old.as_object_mut().unwrap().remove("sessionId");
    old["timestamp"] = json!("2026-01-15T12:00:00Z");
    old["message"].as_object_mut().unwrap().remove("usage");
    for platform in PLATFORMS {
        let source = Context {
            cutoff_ms: Some(CLOCK),
            ..context(Source::Claude)
        };
        let out = batch(&[&fresh, &old.to_string()], source, platform);
        assert!(out.events.is_empty());
        assert_eq!(out.excluded_ids.len(), 1);
        assert!(out.evidence.is_empty());
    }
}
