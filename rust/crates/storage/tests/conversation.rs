//! Activity parity with UsageActivityTests. Synthetic records only.
use coderim_ingest::{Checkpoint, Context, Platform, Source, read_batch_for};
use coderim_storage::{Collector, Error, Progress, Store, conversation::Chart};
use jiff::{Timestamp, Zoned, tz::TimeZone};
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path};

fn at() -> Zoned {
    "2026-01-15T12:00:00Z"
        .parse::<Timestamp>()
        .unwrap()
        .to_zoned(TimeZone::UTC)
}
fn now() -> i64 {
    at().timestamp().as_millisecond()
}
fn collector(platform: Platform) -> Collector<'static> {
    let mut c = Collector::new(b"fixture-identity");
    c.platform = platform;
    c.lines_per_batch = 1;
    c
}
fn lines(rows: &[Value]) -> String {
    rows.iter().map(|value| format!("{value}\n")).collect()
}
fn append(path: &Path, rows: &[Value]) {
    fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap()
        .write_all(lines(rows).as_bytes())
        .unwrap();
}
fn series(chart: &Chart, label: &str) -> i64 {
    chart
        .series
        .iter()
        .find(|s| s.label.as_deref() == Some(label))
        .map_or(0, |s| s.total)
}
fn codex(time: &str, payload: Value) -> Value {
    json!({"timestamp":time,"type":"response_item","payload":payload})
}
fn call(time: &str, id: &str, name: &str) -> Value {
    codex(
        time,
        json!({"type":"function_call","call_id":id,"name":name,"arguments":"{}"}),
    )
}
fn user(time: &str, text: &str) -> Value {
    codex(
        time,
        json!({"type":"message","role":"user","content":[{"type":"input_text","text":text}]}),
    )
}
fn header() -> Value {
    json!({"type":"session_meta","payload":{"id":"private-session-identifier"}})
}
const DAY: &str = "2026-01-14T16:14:00Z";

#[test]
fn codex_groups_tool_servers_filters_automatic_messages_and_never_stores_text() {
    for platform in [Platform::Mac, Platform::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sensitive-path-only.jsonl");
        let db = dir.path().join("local.db");
        let records = [
            header(),
            json!({"type":"turn_context","timestamp":DAY,"payload":{"model":"gpt-6-sol"}}),
            user(DAY, "<environment_context>private-environment"),
            user(DAY, "# AGENTS.md extra instructions"),
            user(DAY, "private-prompt-123"),
            codex(
                DAY,
                json!({"type":"function_call","name":"exec_command","call_id":"private-call-key",
                "arguments":json!({"cmd":"read /private-directory-987/skills/development-harness/SKILL.md"}).to_string()}),
            ),
            codex(
                DAY,
                json!({"type":"custom_tool_call","name":"exec","call_id":"another","input":"do not save this"}),
            ),
            codex(
                DAY,
                json!({"type":"function_call","name":"exec_command","call_id":"windows-call",
                    "arguments":json!({"cmd":r"Get-Content C:\private-directory-987\skills\desktop-check\SKILL.md"}).to_string()}),
            ),
            codex(
                DAY,
                json!({"type":"custom_tool_call","name":"exec","call_id":"backup",
                    "input":r"read C:\nonskills\ignored\SKILL.md C:\skills\backup\SKILL.md.old"}),
            ),
            codex(
                DAY,
                json!({"type":"function_call_output","call_id":"private-call-key","output":"private-tool-output"}),
            ),
            call(DAY, "mc1", "mcp__notion__search"),
            call(DAY, "mc2", "mcp__notion__fetch"),
            call(DAY, "mc3", "mcp__claude_ai_Notion__search"),
            call(DAY, "bad", "/private-directory-987/secret-file"),
        ];
        append(&file, &records);
        let context = Context {
            source: Source::Codex,
            filename: file.to_str().unwrap(),
            project_key: b"key",
            cutoff_ms: None,
            now_ms: now(),
        };
        let batch = read_batch_for(
            &mut lines(&records).as_bytes(),
            &Checkpoint::default(),
            &context,
            100,
            platform,
        )
        .unwrap();
        let public = serde_json::to_string(&batch).unwrap();
        assert!(!public.contains("development-harness"));
        assert!(!public.contains("conversation"));
        let mut store = Store::open(&db, Source::Codex).unwrap();
        let collector = collector(platform);
        collector.collect(&mut store, &file, now()).unwrap();
        assert_eq!(
            collector
                .collect(&mut store, &file, now())
                .unwrap()
                .parsed_bytes,
            0
        );
        assert_eq!(store.event_count().unwrap(), 0);
        let utc = store.conversation(&at(), 7, true).unwrap();
        assert_eq!(utc.messages.all.counts, [0, 0, 0, 0, 0, 1, 0]);
        assert_eq!(series(&utc.messages, "gpt-6-sol"), 1);
        assert_eq!(series(&utc.tools, "exec_command"), 2);
        assert_eq!(series(&utc.tools, "exec"), 2);
        assert_eq!(series(&utc.tools, "notion"), 2);
        assert_eq!(series(&utc.tools, "Notion"), 1);
        assert_eq!(utc.tools.all.total, 7);
        assert_eq!(series(&utc.skills, "development-harness"), 1);
        assert_eq!(series(&utc.skills, "desktop-check"), 1);
        assert_eq!(utc.skills.all.total, 2);
        let seoul = at()
            .timestamp()
            .to_zoned(TimeZone::get("Asia/Seoul").unwrap());
        assert_eq!(
            store
                .conversation(&seoul, 7, true)
                .unwrap()
                .messages
                .all
                .counts,
            [0, 0, 0, 0, 0, 0, 1]
        );
        drop(store);
        let bytes = fs::read(&db).unwrap();
        for secret in [
            "private-directory-987",
            "private-prompt-123",
            "private-environment",
            "extra instructions",
            "private-session-identifier",
            "private-call-key",
            "private-tool-output",
            "do not save this",
            "sensitive-path-only",
        ] {
            assert!(!bytes.windows(secret.len()).any(|s| s == secret.as_bytes()));
            assert!(!format!("{batch:?}").contains(secret));
        }
    }
}

fn claude(time: &str, role: &str, content: Value) -> Value {
    json!({"sessionId":"abc","timestamp":time,"type":role,"message":{"role":role,"model":"claude-opus-5-5","id":"msg_fixture","content":content}})
}

#[test]
fn claude_delayed_answers_cross_midnight_and_restart_without_recounting_calls() {
    for platform in [Platform::Mac, Platform::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("chat.db");
        let file = dir.path().join("a.jsonl");
        let collector = collector(platform);
        let mut store = Store::open(&db, Source::Claude).unwrap();
        let user = claude(DAY, "user", json!("sensitive-prompt"));
        let mut meta = user.clone();
        meta["isMeta"] = true.into();
        let mut side = user.clone();
        side["isSidechain"] = true.into();
        append(
            &file,
            &[
                user,
                meta,
                side,
                claude(
                    DAY,
                    "user",
                    json!([{"type":"tool_result","content":"not a message"}]),
                ),
            ],
        );
        collector.collect(&mut store, &file, now()).unwrap();
        assert_eq!(
            series(
                &store.conversation(&at(), 7, true).unwrap().messages,
                "Unknown"
            ),
            1
        );
        drop(store);
        let mut store = Store::open(&db, Source::Claude).unwrap();
        let stamp = "2026-01-15T00:01:00Z";
        let answer = claude(
            stamp,
            "assistant",
            json!([
                {"type":"tool_use","name":"Bash","id":"call-1","input":{"cmd":"sensitive-command"}},
                {"type":"tool_use","name":"Skill","id":"call-2","input":{"skill":"driver"}},
                {"type":"tool_use","name":"Read","id":"","input":{}},
                {"type":"tool_use","name":"Read","input":{}}
            ]),
        );
        let mut child = claude(
            stamp,
            "assistant",
            json!([{"type":"tool_use","name":"Skill","id":"call-3","input":{"skill":"driver"}}]),
        );
        child["isSidechain"] = true.into();
        child["message"]["model"] = "claude-child".into();
        append(&file, &[child, answer.clone(), answer]);
        collector.collect(&mut store, &file, now()).unwrap();
        let data = store.conversation(&at(), 7, true).unwrap();
        assert_eq!(data.messages.all.counts, [0, 0, 0, 0, 0, 1, 0]);
        assert_eq!(series(&data.messages, "claude-opus-5-5"), 1);
        assert_eq!(series(&data.tools, "Bash"), 1);
        assert_eq!(series(&data.tools, "Read"), 4);
        assert_eq!(series(&data.tools, "Skill"), 2);
        assert_eq!(series(&data.skills, "driver"), 2);
        assert_eq!(data.skills.all.counts, [0, 0, 0, 0, 0, 0, 2]);
        let own = store.conversation(&at(), 7, false).unwrap();
        assert_eq!(series(&own.skills, "driver"), 1);
        assert_eq!(own.messages, data.messages);
        append(&file, &[claude(stamp, "user", json!("unanswered"))]);
        collector.collect(&mut store, &file, now()).unwrap();
        assert_eq!(
            series(
                &store.conversation(&at(), 7, true).unwrap().messages,
                "claude-opus-5-5"
            ),
            2
        );
        let mut next = claude(stamp, "assistant", json!([]));
        next["message"]["id"] = "msg_next".into();
        next["message"]["model"] = "claude-sonnet-5-5".into();
        append(&file, &[next]);
        collector.collect(&mut store, &file, now()).unwrap();
        let changed = store.conversation(&at(), 7, true).unwrap();
        assert_eq!(series(&changed.messages, "claude-opus-5-5"), 1);
        assert_eq!(series(&changed.messages, "claude-sonnet-5-5"), 1);
        assert_eq!(changed.messages.all.total, 2);
    }
}

#[test]
fn replacing_truncating_or_rebuilding_one_copy_never_changes_another() {
    for platform in [Platform::Mac, Platform::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.jsonl");
        let other = dir.path().join("archive.jsonl");
        let db = dir.path().join("activity.db");
        let mut store = Store::open(&db, Source::Codex).unwrap();
        let c = collector(platform);
        append(
            &file,
            &[header(), call(DAY, "a", "Read"), call(DAY, "b", "Write")],
        );
        c.collect(&mut store, &file, now()).unwrap();
        fs::copy(&file, &other).unwrap();
        c.collect(&mut store, &other, now()).unwrap();
        assert_eq!(
            store.conversation(&at(), 7, true).unwrap().tools.all.total,
            2
        );
        fs::write(&file, lines(&[header(), call(DAY, "c", "Edit")])).unwrap();
        assert!(c.collect(&mut store, &file, now()).unwrap().replaced);
        let both = store.conversation(&at(), 7, true).unwrap();
        assert_eq!(both.tools.all.total, 3);
        assert_eq!(series(&both.tools, "Edit"), 1);
        fs::write(&other, "").unwrap();
        assert!(c.collect(&mut store, &other, now()).unwrap().replaced);
        let one = store.conversation(&at(), 7, true).unwrap();
        assert_eq!(one.tools.all.total, 1);
        assert_eq!(series(&one.tools, "Edit"), 1);
        fs::write(&file, lines(&[header(), call(DAY, "d", "Search")])).unwrap();
        assert!(matches!(
            c.rebuild_with(&mut store, std::slice::from_ref(&file), now(), |s| {
                if s == Progress::Staged {
                    Err(Error::Cancelled)
                } else {
                    Ok(())
                }
            }),
            Err(Error::Cancelled)
        ));
        assert_eq!(store.conversation(&at(), 7, true).unwrap(), one);
        for _ in 0..2 {
            c.rebuild_with(&mut store, std::slice::from_ref(&file), now(), |_| Ok(()))
                .unwrap();
            let result = store.conversation(&at(), 7, true).unwrap();
            assert_eq!(result.tools.all.total, 1);
            assert_eq!(series(&result.tools, "Search"), 1);
        }
        let mut stream = fs::OpenOptions::new().append(true).open(&file).unwrap();
        let next = call(DAY, "f", "Read").to_string();
        stream.write_all(next.as_bytes()).unwrap();
        assert!(c.collect(&mut store, &file, now()).unwrap().incomplete);
        assert_eq!(
            store.conversation(&at(), 7, true).unwrap().tools.all.total,
            1
        );
        stream.write_all(b"\n").unwrap();
        c.collect(&mut store, &file, now()).unwrap();
        assert_eq!(
            store.conversation(&at(), 7, true).unwrap().tools.all.total,
            2
        );
    }
}

#[test]
fn deletion_blocks_later_revisions_and_uses_the_full_timestamp() {
    for platform in [Platform::Mac, Platform::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("activity.db");
        let a = dir.path().join("a.jsonl");
        let c = collector(platform);
        let mut store = Store::open(&db, Source::Codex).unwrap();
        append(
            &a,
            &[
                header(),
                call(DAY, "same", "Tool"),
                user(DAY, "before deletion"),
            ],
        );
        c.collect(&mut store, &a, now()).unwrap();
        let cutoff = DAY.parse::<Timestamp>().unwrap().as_millisecond();
        store.clear(cutoff).unwrap();
        let zero = store.conversation(&at(), 7, true).unwrap();
        assert_eq!((zero.tools.all.total, zero.messages.all.total), (0, 0));
        append(
            &a,
            &[
                call("2026-01-14T16:14:02Z", "same", "Tool"),
                call("2026-01-14T16:14:00.0009998Z", "pre", "Pre"),
                call("2026-01-14T16:14:00.001Z", "new", "Post"),
                user("2026-01-14T16:14:00.001Z", "after deletion"),
            ],
        );
        drop(store);
        let mut store = Store::open(&db, Source::Codex).unwrap();
        for rebuild in [false, true] {
            if rebuild {
                c.rebuild_with(&mut store, std::slice::from_ref(&a), now(), |_| Ok(()))
                    .unwrap();
            } else {
                c.collect(&mut store, &a, now()).unwrap();
            }
            let result = store.conversation(&at(), 7, true).unwrap();
            assert_eq!((result.tools.all.total, result.messages.all.total), (1, 1));
            assert_eq!(series(&result.tools, "Post"), 1);
        }
    }
}

#[test]
fn chart_preserves_zero_days_ranking_and_active_profile_when_windows_change() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("activity.db");
    let c = collector(Platform::Mac);
    let mut store = Store::open(&db, Source::Codex).unwrap();
    let p = dir.path().join("first-profile");
    let q = dir.path().join("second-profile");
    let file = dir.path().join("a.jsonl");
    let mut input = vec![header()];
    for (i, tool) in ["g", "f", "e", "d", "c", "b", "a", "b"].iter().enumerate() {
        input.push(call(DAY, &format!("c{i}"), tool))
    }
    input.push(call("2026-01-01T13:00:00Z", "m", "monthly"));
    input.push(call("2026-01-15T12:00:00.001Z", "future", "future"));
    append(&file, &input);
    store.select_conversation_profile(&p);
    c.collect(&mut store, &file, now()).unwrap();
    let week = store.conversation(&at(), 7, true).unwrap();
    assert_eq!(week.tools.all.total, 8);
    assert_eq!(
        week.tools
            .series
            .iter()
            .map(|s| s.label.as_deref())
            .collect::<Vec<_>>(),
        [Some("b"), Some("a"), Some("c"), Some("d"), Some("e"), None]
    );
    assert_eq!(week.tools.series[5].counts, [0, 0, 0, 0, 0, 2, 0]);
    let month = store.conversation(&at(), 30, true).unwrap();
    assert_eq!(month.tools.all.total, 9);
    assert_eq!(month.days.len(), 30);
    assert!(matches!(
        store.conversation(&at(), 360, true),
        Err(Error::Invalid)
    ));
    store.select_conversation_profile(&q);
    assert_eq!(
        store.conversation(&at(), 7, true).unwrap().tools.all.total,
        0
    );
    let other = dir.path().join("b.jsonl");
    append(&other, &[header(), call(DAY, "other", "OtherProfile")]);
    c.collect(&mut store, &other, now()).unwrap();
    let own = store.conversation(&at(), 7, true).unwrap();
    assert_eq!(own.tools.all.total, 1);
    assert_eq!(series(&own.tools, "OtherProfile"), 1);
    store.select_conversation_profile(&p);
    assert_eq!(
        store.conversation(&at(), 7, true).unwrap().tools,
        week.tools
    );
}

#[test]
fn codex_child_activity_ignores_parent_replay_and_never_counts_prompts() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("activity.db");
    let c = collector(Platform::Mac);
    let mut store = Store::open(&db, Source::Codex).unwrap();
    let file = dir.path().join("child.jsonl");
    let child = json!({"type":"session_meta","timestamp":DAY,"payload":{"id":"child","parent_thread_id":"parent"}});
    append(
        &file,
        &[
            child,
            call("2026-01-14T00:00:00Z", "old", "Copied"),
            user(DAY, "child prompt"),
            call(DAY, "new", "Child"),
        ],
    );
    c.collect(&mut store, &file, now()).unwrap();
    let own = store.conversation(&at(), 7, false).unwrap();
    assert_eq!((own.messages.all.total, own.tools.all.total), (0, 0));
    let all = store.conversation(&at(), 7, true).unwrap();
    assert_eq!((all.messages.all.total, all.tools.all.total), (0, 1));
    assert_eq!(series(&all.tools, "Child"), 1);
}

#[test]
fn upgrading_a_cursor_backfills_the_verified_prefix_once_without_replaying_accounting() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("legacy.jsonl");
    let db = dir.path().join("history.sqlite");
    let collector = collector(Platform::Mac);
    let usage = json!({"input_tokens":100,"cached_input_tokens":0,"output_tokens":25});
    let event = json!({"type":"event_msg","timestamp":DAY,"payload":{"type":"token_count",
        "info":{"last_token_usage":usage,"total_token_usage":usage}}});
    append(
        &file,
        &[
            header(),
            user(DAY, "do not retain this"),
            call(DAY, "private", "Write"),
            event,
        ],
    );
    let mut store = Store::open(&db, Source::Codex).unwrap();
    collector.collect(&mut store, &file, now()).unwrap();
    assert_eq!(store.event_count().unwrap(), 1);
    let before = store.conversation(&at(), 7, true).unwrap();
    drop(store);
    // Simulate a pre-chart database, retaining its valid file checkpoint.
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "DROP TABLE conversation_owners; DROP TABLE conversation_stale;
        DROP TABLE conversation_events; DROP TABLE conversation_tiers; DROP TABLE conversation_turns;
        DROP TABLE conversation_sources; DROP TABLE conversation_excluded;",
    )
    .unwrap();
    drop(conn);
    let reader = Store::read_only(&db, Source::Codex).unwrap();
    assert_eq!(
        reader.conversation(&at(), 7, true).unwrap().tools.all.total,
        0
    );
    drop(reader);
    let mut store = Store::open(&db, Source::Codex).unwrap();
    let mut seen = 0;
    let failed = collector.collect_with(&mut store, &file, now(), |p| {
        if p == Progress::Verifying {
            seen += 1;
        }
        if seen == 4 {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    });
    assert!(matches!(failed, Err(Error::Cancelled)));
    assert_eq!(
        store
            .conversation(&at(), 7, true)
            .unwrap()
            .messages
            .all
            .total,
        0
    );
    collector.collect(&mut store, &file, now()).unwrap();
    let after = store.conversation(&at(), 7, true).unwrap();
    assert_eq!(before.messages, after.messages);
    assert_eq!(before.tools, after.tools);
    assert_eq!(store.event_count().unwrap(), 1);
    assert_eq!(
        collector.collect(&mut store, &file, now()).unwrap(),
        Default::default()
    );
    drop(store);
    let read_only = Store::read_only(&db, Source::Codex).unwrap();
    assert_eq!(read_only.conversation(&at(), 7, true).unwrap(), after);
}

#[test]
fn day_buckets_follow_local_midnight_across_a_short_day_and_timezone_change() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("activity.jsonl");
    let db = dir.path().join("activity.db");
    let mut store = Store::open(&db, Source::Codex).unwrap();
    let today = "2026-03-09T04:05:00Z".parse::<Timestamp>().unwrap();
    let east = today.to_zoned(TimeZone::get("America/New_York").unwrap());
    let utc = today.to_zoned(TimeZone::UTC);
    append(
        &file,
        &[
            header(),
            call("2026-03-08T04:59:59.999999Z", "a", "Read"),
            call("2026-03-08T05:00:00Z", "b", "Read"),
            call("2026-03-09T03:59:59.999999Z", "c", "Read"),
            call("2026-03-09T04:00:00Z", "d", "Read"),
        ],
    );
    collector(Platform::Mac)
        .collect(&mut store, &file, today.as_millisecond())
        .unwrap();
    let local = store.conversation(&east, 7, true).unwrap();
    assert_eq!(local.tools.all.counts, [0, 0, 0, 0, 1, 2, 1]);
    let global = store.conversation(&utc, 7, true).unwrap();
    assert_eq!(global.tools.all.counts, [0, 0, 0, 0, 0, 2, 2]);
    assert_eq!(global.version, local.version);
}

#[test]
fn claude_counts_each_answer_once_and_resolves_messages_without_session_ids() {
    for platform in [Platform::Mac, Platform::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("activity.db");
        let file = dir.path().join("session.jsonl");
        let copy = dir.path().join("archive.jsonl");
        let mut store = Store::open(&db, Source::Claude).unwrap();
        let c = collector(platform);
        let mut sent = claude(DAY, "user", json!("private body"));
        sent.as_object_mut().unwrap().remove("sessionId");
        let mut answer = claude(DAY, "assistant", json!([{"type":"text","text":"body"}]));
        answer["message"]["usage"] = json!({"speed":"standard","input_tokens":2,"output_tokens":1});
        let mut second = answer.clone();
        second["message"]["id"] = "msg_second".into();
        second["message"]["model"] = "claude-sonnet-5-5".into();
        second["message"]["usage"]["speed"] = "fast".into();
        let mut third = second.clone();
        third["message"]["id"] = "msg_third".into();
        third["message"]["usage"]["speed"] = Value::Null;
        let mut child = answer.clone();
        child["isSidechain"] = true.into();
        child["message"]["id"] = "msg_child".into();
        let unrelated = dir.path().join("different.jsonl");
        let mut different = answer.clone();
        different["sessionId"] = "other-thread".into();
        different["message"]["id"] = "msg_another".into();
        append(&unrelated, &[sent.clone(), different]);
        append(
            &file,
            &[
                sent,
                answer.clone(),
                answer,
                second.clone(),
                second,
                third,
                child,
            ],
        );
        fs::copy(&file, &copy).unwrap();
        c.collect(&mut store, &file, now()).unwrap();
        c.collect(&mut store, &copy, now()).unwrap();
        let data = store.conversation(&at(), 7, true).unwrap();
        assert_eq!(series(&data.messages, "claude-opus-5-5"), 1);
        let id = coderim_ingest::session_key(Source::Claude, "abc", platform);
        let traits = store.conversation_traits(&at(), 7, true, &id).unwrap();
        assert_eq!(traits.models.len(), 2);
        assert_eq!(traits.models[0].label.as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(traits.models[0].turns, 2);
        assert_eq!(traits.models[1].turns, 1);
        assert_eq!(traits.speeds.len(), 2);
        assert_eq!(traits.speeds[0].label.as_deref(), Some("Fast"));
        assert_eq!(traits.speeds[1].label.as_deref(), Some("Standard"));
        assert_eq!(traits.speeds[1].turns, 1);
        assert!(traits.efforts.is_empty());
        // Same timestamp and file position, distinct responding sessions.
        c.collect(&mut store, &unrelated, now()).unwrap();
        let data = store.conversation(&at(), 7, true).unwrap();
        assert_eq!(series(&data.messages, "claude-opus-5-5"), 2);
    }
}

#[test]
fn replay_does_not_apply_a_later_speed_setting_to_prior_turns() {
    for platform in [Platform::Mac, Platform::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("session.jsonl");
        let mut store = Store::open(&dir.path().join("activity.db"), Source::Codex).unwrap();
        let c = collector(platform);
        let turn = |id| json!({"timestamp":DAY, "type":"turn_context", "payload":{"turn_id":id,"model":"gpt-6-sol"}});
        append(
            &file,
            &[
                header(),
                turn("before"),
                json!({"timestamp":DAY, "type":"event_msg", "payload":{"type":"thread_settings_applied","thread_settings":{"service_tier":"priority"}}}),
                turn("after"),
            ],
        );
        let id = coderim_ingest::session_key(Source::Codex, "private-session-identifier", platform);
        for replay in [false, true] {
            if replay {
                store.invalidate_checkpoints().unwrap();
            }
            c.collect(&mut store, &file, now()).unwrap();
            let traits = store.conversation_traits(&at(), 7, true, &id).unwrap();
            assert_eq!(traits.models[0].turns, 2);
            assert_eq!(traits.speeds.len(), 1);
            assert_eq!(traits.speeds[0].turns, 1, "replay {replay}");
        }
    }
}

#[test]
fn codex_turns_resume_tier_between_batches_and_obey_profile_clear_and_time_filters() {
    for platform in [Platform::Mac, Platform::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("activity.db");
        let file = dir.path().join("session.jsonl");
        let copy = dir.path().join("archive.jsonl");
        let mut store = Store::open(&db, Source::Codex).unwrap();
        let c = collector(platform);
        let settings = |tier: &str| json!({"timestamp":DAY,"type":"event_msg","payload":{"type":"thread_settings_applied","thread_settings":{"service_tier":tier}}});
        let turn = |time: &str, id: &str, model: &str, effort: &str| {
            json!({"timestamp":time,"type":"turn_context",
            "payload":{"model":model,"turn_id":id,"effort":effort,"collaboration_mode":{"settings":{"model":"ignored"}}}})
        };
        append(
            &file,
            &[
                header(),
                settings("priority"),
                turn(DAY, "t", "gpt-6-sol", "xhigh"),
                settings("default"),
                turn(DAY, "u", "gpt-6-luna", "low"),
                turn(DAY, "u", "gpt-6-luna", "low"),
            ],
        );
        fs::copy(&file, &copy).unwrap();
        c.collect(&mut store, &file, now()).unwrap();
        drop(store);
        let mut store = Store::open(&db, Source::Codex).unwrap();
        c.collect(&mut store, &copy, now()).unwrap();
        let id = coderim_ingest::session_key(Source::Codex, "private-session-identifier", platform);
        let traits = store.conversation_traits(&at(), 7, true, &id).unwrap();
        for (values, expected) in [
            (traits.models, ["gpt-6-luna", "gpt-6-sol"]),
            (traits.efforts, ["Extra High", "Low"]),
            (traits.speeds, ["Fast", "Standard"]),
        ] {
            assert_eq!(
                values
                    .iter()
                    .map(|v| v.label.as_deref().unwrap())
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(values.iter().map(|v| v.turns).sum::<i64>(), 2);
        }
        store.select_conversation_profile(Path::new("unrelated"));
        assert!(
            store
                .conversation_traits(&at(), 7, true, &id)
                .unwrap()
                .models
                .is_empty()
        );
        drop(store);
        let mut store = Store::open(&db, Source::Codex).unwrap();
        store
            .clear(DAY.parse::<Timestamp>().unwrap().as_millisecond())
            .unwrap();
        append(
            &file,
            &[
                turn("2026-01-14T16:14:01Z", "t", "gpt-6-sol", "xhigh"),
                turn("2026-01-14T16:14:02Z", "new", "gpt-6-luna", "high"),
                turn("2026-01-16T01:00:00Z", "future", "gpt-6-sol", "xhigh"),
            ],
        );
        c.collect(&mut store, &file, now()).unwrap();
        let fresh = store.conversation_traits(&at(), 7, true, &id).unwrap();
        assert_eq!(fresh.models.len(), 1);
        assert_eq!(fresh.models[0].turns, 1);
        assert!(fresh.speeds.is_empty());
        assert_eq!(fresh.efforts[0].label.as_deref(), Some("High"));
    }
}
