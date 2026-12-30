use super::*;
use serde_json::{Value, json};
use std::ptr::null;

const SNAPSHOT: &[u8] = include_bytes!("../../../compat/baseline/macos/snapshot.json");
const USAGE: &str = "CodexMeterUsageWidget";
const LIMITS: &str = "CodexMeterLimitsWidget";
const HISTORY: &str = "CodexMeterHistoryWidget";
const METRIC: &str = "CodexMeterMetricWidget";

fn options(kind: &str, family: &str) -> Value {
    json!({"kind":kind,"family":family,"provider":"codex","now":1768478400_i64,"zone":"UTC"})
}

fn widget(opts: &Value, body: &[u8]) -> Result<Value, Status> {
    let result = widget::timeline(
        &serde_json::to_vec(opts).unwrap(),
        body,
        &AtomicBool::new(false),
    )?;
    Ok(serde_json::from_slice(&result).unwrap())
}

fn with_history() -> Value {
    let mut body: Value = serde_json::from_slice(SNAPSHOT).unwrap();
    body["providers"][0]["history"] = json!({
        "scope":"this-mac","state":"ready","updatedAt":"2026-01-15T12:00:00Z",
        "timeZoneIdentifier":"UTC","totalTokens":600_000,"estimatedCostUSD":12.25,"costIsPartial":true,
        "days":[
            {"date":"2026-01-13T00:00:00Z","tokens":100_000,"estimatedCostUSD":2.0,"costIsPartial":false},
            {"date":"2026-01-14T00:00:00Z","tokens":200_000,"estimatedCostUSD":4.0,"costIsPartial":true},
            {"date":"2026-01-15T00:00:00Z","tokens":300_000,"estimatedCostUSD":6.25,"costIsPartial":false}
        ]
    });
    body
}

fn call(id: u64, op: u32, opts: &[u8], body: &[u8]) -> Response {
    // SAFETY: Both slices remain valid throughout this synchronous call.
    unsafe { coderim_apple_v1_call(id, op, opts.as_ptr(), opts.len(), body.as_ptr(), body.len()) }
}

#[test]
fn result_survives_input_drop_and_late_cancel_until_release() {
    assert_eq!(coderim_apple_v1_version(), 1);
    let id = coderim_apple_v1_begin();
    assert_ne!(id, 0);
    let payload = SNAPSHOT.to_vec();
    let output = call(
        id,
        1,
        &serde_json::to_vec(&options(USAGE, "small")).unwrap(),
        &payload,
    );
    drop(payload);
    assert_eq!(output.status, Status::Ok);
    assert_ne!(output.len, 0);
    assert_eq!(call(id, 1, b"{}", SNAPSHOT).status, Status::InvalidHandle);
    assert_eq!(coderim_apple_v1_cancel(id), Status::Ok);
    // SAFETY: The handle remains alive until after the copy.
    let bytes = unsafe { std::slice::from_raw_parts(output.data, output.len) }.to_vec();
    assert_eq!(coderim_apple_v1_release(id), Status::Ok);
    assert_eq!(coderim_apple_v1_release(id), Status::InvalidHandle);
    assert_eq!(coderim_apple_v1_cancel(id), Status::InvalidHandle);
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["entries"][0]["value"], "1,200");
}

#[test]
fn cancel_from_another_thread_before_call_has_no_owned_bytes() {
    let id = coderim_apple_v1_begin();
    assert_eq!(
        std::thread::spawn(move || coderim_apple_v1_cancel(id))
            .join()
            .unwrap(),
        Status::Ok
    );
    let result = call(id, 1, b"{}", SNAPSHOT);
    assert_eq!(result.status, Status::Cancelled);
    assert!(result.data.is_null() && result.len == 0);
    assert_eq!(coderim_apple_v1_release(id), Status::Ok);
}

#[test]
fn rejects_invalid_pointers_lengths_operation_and_untrusted_options() {
    for (size, expected) in [(1, Status::InvalidRequest), (usize::MAX, Status::TooLarge)] {
        let id = coderim_apple_v1_begin();
        // SAFETY: A null pointer is checked before dereferencing by the ABI.
        let output = unsafe { coderim_apple_v1_call(id, 1, null(), size, null(), 0) };
        assert_eq!(output.status, expected);
        assert!(output.data.is_null());
        assert_eq!(coderim_apple_v1_release(id), Status::Ok);
    }
    for (op, opts, expected) in [
        (99, "{}", Status::Unsupported),
        (1, "invalid", Status::InvalidRequest),
    ] {
        let id = coderim_apple_v1_begin();
        assert_eq!(call(id, op, opts.as_bytes(), &[]).status, expected);
        assert_eq!(coderim_apple_v1_release(id), Status::Ok);
    }
    let mut opts = options(USAGE, "small");
    opts["path"] = json!("some/other/file");
    assert_eq!(widget(&opts, SNAPSHOT), Err(Status::InvalidRequest));
    assert_eq!(call(0, 1, b"{}", SNAPSHOT).status, Status::InvalidHandle);
}

#[test]
fn two_independent_selections_require_both_legacy_kinds() {
    let selected = [(USAGE, "codex"), (LIMITS, "claude")];
    let restore = |installed: &[&str]| {
        selected
            .iter()
            .filter(|(kind, _)| installed.contains(kind))
            .count()
    };
    assert_eq!(restore(&[USAGE, HISTORY, METRIC]), 1);
    assert_eq!(restore(&[LIMITS, HISTORY, METRIC]), 1);
    assert_eq!(restore(&[USAGE, LIMITS, HISTORY, METRIC]), 2);
    for (kind, id) in selected {
        let mut opts = options(kind, "medium");
        opts["provider"] = json!(id);
        let output = widget(&opts, SNAPSHOT).unwrap();
        assert_eq!(
            output["provider"],
            coderim_contracts::provider(id).unwrap().name
        );
        let page = if kind == LIMITS { "limits" } else { "overview" };
        assert_eq!(
            output["deepLink"],
            format!("coderim-preview://usage/{page}/{id}")
        );
    }
}

#[test]
fn all_nine_kind_size_pairs_and_five_metric_choices() {
    let mut cases = 0;
    for kind in [USAGE, LIMITS, HISTORY, METRIC] {
        for family in ["small", "medium", "large"] {
            let result = widget(&options(kind, family), SNAPSHOT);
            if (kind == HISTORY && family == "small") || (kind == METRIC && family != "small") {
                assert_eq!(result, Err(Status::InvalidRequest));
            } else {
                let timeline = result.unwrap();
                assert_eq!(timeline["entries"].as_array().unwrap().len(), 16);
                assert_eq!(timeline["reloadAt"], 1768478700_i64);
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 9);
    let mut opts = options(METRIC, "small");
    let data = serde_json::to_vec(&with_history()).unwrap();
    for (metric, expected) in [
        ("automatic", "1,200"),
        ("todayTokens", "1,200"),
        ("todayCost", "≈ $6.25"),
        ("monthCost", "≥ $12.25"),
        ("credits", "—"),
    ] {
        opts["metric"] = json!(metric);
        let page = match metric {
            "monthCost" => "history",
            "credits" => "limits",
            _ => "today",
        };
        assert_eq!(
            widget(&opts, &data).unwrap()["deepLink"],
            format!("coderim-preview://usage/{page}/codex")
        );
        assert_eq!(
            widget(&opts, &data).unwrap()["entries"][0]["value"],
            expected
        );
    }
}

#[test]
fn token_metric_uses_local_status_even_when_limits_require_sign_in() {
    let mut opts = options(METRIC, "small");
    opts["metric"] = json!("todayTokens");
    let mut body: Value = serde_json::from_slice(SNAPSHOT).unwrap();
    let render = |opts: &Value, body: &Value| {
        widget(opts, &serde_json::to_vec(body).unwrap()).unwrap()["entries"][0].take()
    };
    for state in ["needsAuth", "accessDenied"] {
        body["providers"][0]["limits"] =
            json!({"state":state,"windows":[],"staleAfterSeconds":300});
        body["providers"][0]["localUsage"] = Value::Null;
        for ko in [false, true] {
            opts["ko"] = json!(ko);
            let result = render(&opts, &body);
            assert_eq!(result["state"], "unavailable");
            assert_eq!(
                result["label"],
                if ko {
                    "로컬 사용량 없음"
                } else {
                    "No local usage"
                }
            );
            assert!(result["note"].as_str().unwrap().contains(if ko {
                "세션"
            } else {
                "session"
            }));
        }
        assert_eq!(render(&options(LIMITS, "small"), &body)["state"], state);
    }
    let mut local =
        serde_json::from_slice::<Value>(SNAPSHOT).unwrap()["providers"][0]["localUsage"].take();
    for state in ["loading", "disabled", "accessDenied", "ready", "stale"] {
        local["state"] = json!(state);
        body["providers"][0]["localUsage"] = local.clone();
        let reading = render(&opts, &body);
        assert_eq!(reading["state"], state);
        assert_eq!(
            reading["value"],
            if matches!(state, "ready" | "stale") {
                "1,200"
            } else {
                ""
            }
        );
    }
}

#[test]
fn limits_cross_age_threshold_and_clear_reset_countdown() {
    let value = widget(&options(LIMITS, "medium"), SNAPSHOT).unwrap();
    let fresh = &value["entries"][0];
    assert_eq!(fresh["mode"], "limits");
    assert_eq!(fresh["state"], "ready");
    assert_eq!(fresh["windows"][0]["remaining"], 21.0);
    assert_eq!(fresh["windows"][0]["warning"], "Low");
    assert!(fresh["windows"][0]["reset"].is_number());
    let old = &value["entries"][5];
    assert_eq!(old["state"], "stale");
    assert_eq!(old["badge"], "Last known");
    assert_eq!(old["windows"][0]["remaining"], 21.0);
    assert!(old["windows"][0]["reset"].is_null());
    assert_eq!(old["windows"][0]["warning"], "");
}

#[test]
fn no_invented_percentage_for_counts_and_balances() {
    let mut snapshot = with_history();
    snapshot["providers"][0]["limits"]["windows"] = json!([
        {"id":"d","name":"Daily","usedCount":5,"unit":"requests"},
        {"id":"n","name":"No cap"},
        {"id":"credits","name":"Balance","displayValue":"345.67 USD"}
    ]);
    snapshot["providers"][0]["limits"]["headlineID"] = json!("credits");
    let data = serde_json::to_vec(&snapshot).unwrap();
    let result = widget(&options(LIMITS, "small"), &data).unwrap();
    let readings = &result["entries"][0]["windows"];
    assert_eq!(readings[0]["name"], "Balance");
    assert_eq!(readings[0]["value"], "345.67 USD");
    assert_eq!(readings[1]["value"], "5");
    assert_eq!(readings[1]["unit"], "requests");
    for reading in readings.as_array().unwrap() {
        assert!(reading["remaining"].is_null());
    }
    let metric = widget(&options(METRIC, "small"), &data).unwrap();
    assert_eq!(metric["entries"][0]["value"], "345.67");
    assert_eq!(metric["entries"][0]["label"], "Balance · USD");
}

#[test]
fn credit_choice_recognizes_reported_units_and_skips_requests_tokens_and_spending() {
    for (provider, id, caption, number) in [
        ("jetbrains", "quota", "3.00 / 12.00 credits", "3.00 / 12.00"),
        ("perplexity", "recurring", "250 / 500 credits", "250 / 500"),
        ("codebuff", "remaining", "22.50 credits", "22.50"),
    ] {
        let body = quota_fixture(
            provider,
            json!([
                {"id":id,"name":"Allowance","displayValue":caption,"unit":"credits"}
            ]),
        );
        for metric in ["automatic", "credits"] {
            for ko in [false, true] {
                let entry = quota_entry(provider, METRIC, metric, ko, &body);
                assert_eq!(entry["value"], number);
                assert_eq!(entry["note"], if ko { "크레딧" } else { "credits" });
                assert_eq!(entry["state"], "ready");
            }
        }
    }
    for (provider, window) in [
        (
            "copilot",
            json!({"id":"premium_interactions","name":"Premium","remainingCount":3,
                           "unit":"requests","usedPercent":85}),
        ),
        (
            "longcat",
            json!({"id":"tokens","name":"Tokens","remainingCount":650,"unit":"tokens"}),
        ),
        (
            "openai",
            json!({"id":"spend","name":"Spend","displayValue":"7.50 USD","unit":"USD"}),
        ),
        (
            "codex",
            json!({"id":"credits","name":"Reset credits","remainingCount":2,"unit":"resets"}),
        ),
    ] {
        let body = quota_fixture(provider, json!([window]));
        let entry = quota_entry(provider, METRIC, "credits", false, &body);
        assert_eq!(entry["value"], "—");
        assert_eq!(entry["label"], "Credits not reported");
        if provider == "copilot" {
            let automatic = quota_entry(provider, METRIC, "automatic", true, &body);
            assert_eq!(automatic["value"], "3");
            assert_eq!(automatic["spokenValue"], "요청 3회 남음 (15%)");
        }
    }
}

fn quota_fixture(provider: &str, windows: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schemaVersion":1, "generatedAt":"2026-01-15T12:00:00Z",
        "providers":[{"id":provider,"name":"Example","enabled":true,"fidelity":"official",
        "limits":{"state":"ready","updatedAt":"2026-01-15T12:00:00Z",
                  "staleAfterSeconds":300,"windows":windows}}]
    }))
    .unwrap()
}

fn quota_entry(provider: &str, kind: &str, metric: &str, ko: bool, body: &[u8]) -> Value {
    let mut opts = options(kind, "small");
    opts["provider"] = json!(provider);
    opts["metric"] = json!(metric);
    opts["ko"] = json!(ko);
    widget(&opts, body).unwrap()["entries"][0].take()
}

#[test]
fn counter_values_keep_both_exact_directions_and_qualify_only_reported_caps() {
    let body = quota_fixture(
        "elevenlabs",
        json!([
            {"id":"characters","name":"Subscription credits","unit":"credits",
             "remainingCount":7000,"usedCount":3000,"usedPercent":30}
        ]),
    );
    for ko in [false, true] {
        let spoken = if ko {
            "7,000 크레딧 남음 (70%) · 3,000 크레딧 사용"
        } else {
            "7,000 credits left (70%) · 3,000 credits used"
        };
        for metric in ["credits", "automatic"] {
            let entry = quota_entry("elevenlabs", METRIC, metric, ko, &body);
            assert_eq!(entry["value"], "7,000");
            assert!(entry["note"].as_str().unwrap().contains("3,000"));
            assert_eq!(entry["spokenValue"], spoken);
        }
        let limits = quota_entry("elevenlabs", LIMITS, "automatic", ko, &body);
        let w = &limits["windows"][0];
        assert_eq!(w["value"], "7,000");
        assert_eq!(w["remaining"], 70.0);
        assert_eq!(w["spokenValue"], spoken);
        assert_eq!(w["resetTitle"], if ko { "초기화" } else { "Reset" });
    }
    let body = quota_fixture(
        "alibaba",
        json!([
            {"id":"daily","name":"Day","unit":"requests","remainingCount":0,"usedCount":7,
             "displayValue":"7 / 6 requests","usedPercent":116.7},
            {"id":"monthly","name":"Month","unit":"requests","usedCount":1,"usedPercent":30}
        ]),
    );
    let limits = quota_entry("alibaba", LIMITS, "automatic", false, &body);
    assert_eq!(
        limits["windows"][0]["spokenValue"],
        "0 requests left (0%) · 7 requests used · Limit 6 requests"
    );
    assert_eq!(
        limits["windows"][1]["spokenValue"],
        "1 request used · 70% left"
    );
    let body = quota_fixture(
        "longcat",
        json!([
            {"id":"tokens","name":"Tokens","unit":"tokens","usedCount":i64::MAX}
        ]),
    );
    let entry = quota_entry("longcat", METRIC, "automatic", false, &body);
    assert_eq!(
        entry["spokenValue"],
        "9,223,372,036,854,775,807 tokens used"
    );
}

#[test]
fn monetary_balance_does_not_use_the_request_count_or_the_last_currency_component() {
    let body = quota_fixture(
        "crof",
        json!([
            {"id":"requests","name":"Daily","remainingCount":20,"unit":"requests","usedPercent":98},
            {"id":"credits","name":"Balance","displayValue":"12.4500 USD","unit":"USD"}
        ]),
    );
    for metric in ["automatic", "credits"] {
        let entry = quota_entry("crof", METRIC, metric, false, &body);
        assert_eq!(entry["value"], "12.4500");
        assert_eq!(entry["label"], "Balance · USD");
        assert_eq!(entry["spokenValue"], "12.4500 USD");
    }
    let caption = "3.75 USD · Paid 1.25 USD · Granted 2.50 USD";
    let body = quota_fixture(
        "deepseek",
        json!([
            {"id":"USD","name":"Balance","unit":"USD","displayValue":caption}
        ]),
    );
    let entry = quota_entry("deepseek", METRIC, "credits", false, &body);
    assert_eq!(entry["value"], "3.75");
    assert_eq!(entry["label"], "Balance · USD");
    assert_eq!(entry["note"], "Paid 1.25 USD · Granted 2.50 USD");
}

#[test]
fn history_preserves_complete_spoken_counts_and_partial_estimates() {
    let mut data = with_history();
    let opts = options(HISTORY, "large");
    let result = widget(&opts, &serde_json::to_vec(&data).unwrap()).unwrap();
    let entry = &result["entries"][0];
    assert_eq!(entry["bars"][2], 1.);
    assert_eq!(entry["totals"][0]["label"], "Today");
    assert_eq!(entry["totals"][1]["spokenValue"], "600,000");
    assert_eq!(entry["totals"][1]["cost"], "≥ $12.25");
    assert_eq!(entry["totals"][2]["label"], "Peak day");
    assert_eq!(result["entries"][11]["totals"][0]["label"], "Latest");
    data["providers"][0]["history"]["days"]
        .as_array_mut()
        .unwrap()
        .pop();
    let result = widget(&opts, &serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(result["entries"][0]["totals"][0]["label"], "Latest");
}

#[test]
fn off_and_missing_providers_never_reveal_cached_readings() {
    let mut data = with_history();
    data["providers"][0]["enabled"] = json!(false);
    let payload = serde_json::to_vec(&data).unwrap();
    for kind in [USAGE, LIMITS, HISTORY, METRIC] {
        let mut opts = options(kind, if kind == HISTORY { "medium" } else { "small" });
        for (id, state) in [("codex", "disabled"), ("cursor", "unavailable")] {
            opts["provider"] = json!(id);
            let value = widget(&opts, &payload).unwrap();
            let entry = &value["entries"][0];
            assert_eq!(entry["state"], state);
            assert_eq!(entry["mode"], "empty");
            assert!(entry["windows"].as_array().unwrap().is_empty());
            assert!(entry["bars"].as_array().unwrap().is_empty());
            assert_eq!(entry["value"], "");
        }
    }
}

#[test]
fn every_catalog_id_round_trips_and_unknown_ids_are_rejected() {
    let mut opts = options(USAGE, "small");
    opts["source"] = json!("missing");
    for provider in coderim_contracts::catalog() {
        opts["provider"] = json!(provider.id);
        let result = widget(&opts, &[]).unwrap();
        assert_eq!(result["provider"], provider.name);
    }
    opts["provider"] = json!("unknown");
    assert_eq!(widget(&opts, &[]), Err(Status::InvalidRequest));
}

#[test]
fn schema_errors_and_synthetic_file_states_are_distinct() {
    let mut opts = options(USAGE, "small");
    for (bytes, expected) in [
        (b"invalid" as &[u8], "accessDenied"),
        (br#"{"schemaVersion":99}"#, "unsupported"),
    ] {
        assert_eq!(
            widget(&opts, bytes).unwrap()["entries"][0]["state"],
            expected
        );
    }
    for (source, expected) in [("missing", "unavailable"), ("accessDenied", "accessDenied")] {
        opts["source"] = json!(source);
        assert_eq!(widget(&opts, &[]).unwrap()["entries"][0]["state"], expected);
        assert_eq!(widget(&opts, SNAPSHOT), Err(Status::InvalidRequest));
    }
}

#[test]
fn foundation_utc_aliases_age_like_snapshot_zone_without_merging_regions() {
    for zone in [
        "GMT",
        "Etc/GMT",
        "Etc/UTC",
        "UTC",
        "GMT+0000",
        "Europe/London",
    ] {
        let mut opts = options(USAGE, "small");
        opts["zone"] = json!(zone);
        let result = widget(&opts, SNAPSHOT).unwrap();
        let expected = if zone == "Europe/London" {
            "stale"
        } else {
            "ready"
        };
        assert_eq!(result["entries"][0]["state"], expected, "{zone}");
    }
}

const MOBILE_SAMPLE: &[u8] = include_bytes!("../../../crates/mobile/fixtures/phone.json");
const SAMPLE_LOGIN: &str = r#"{"endpoint":"https://fixture.invalid","token":"fixture-only-credential-do-not-connect","expiresAt":1}"#;

fn apple(op: u32, opts: Value, body: &[u8]) -> Result<Value, Status> {
    let id = coderim_apple_v1_begin();
    assert_ne!(id, 0);
    let result = call(id, op, &serde_json::to_vec(&opts).unwrap(), body);
    let value = if result.status == Status::Ok {
        // SAFETY: The handle remains alive until the immutable result is decoded.
        let bytes = unsafe { std::slice::from_raw_parts(result.data, result.len) };
        Ok(serde_json::from_slice(bytes).unwrap())
    } else {
        Err(result.status)
    };
    assert_eq!(coderim_apple_v1_release(id), Status::Ok);
    value
}
#[test]
fn phone_handle_serializes_pending_requests_and_forgets_expired_login() {
    let session = apple(2, json!({"action":"open"}), &[]).unwrap()["session"]
        .as_u64()
        .unwrap();
    let setup = json!({"session":session,"action":"begin","intent":{"kind":"restore","stored":SAMPLE_LOGIN}});
    let begin = apple(2, setup.clone(), &[]).unwrap();
    assert_eq!(
        begin["work"]["request"]["url"],
        "https://fixture.invalid/v1/snapshot"
    );
    assert_eq!(apple(2, setup, &[]), Err(Status::InvalidHandle));
    let reply = json!({"session":session,"action":"received","status":200,"id":1,
        "context":{"now":1000,"foreground":true,"permitted":true}});
    let mut stale = reply.clone();
    stale["id"] = json!(2);
    assert_eq!(apple(2, stale, MOBILE_SAMPLE), Err(Status::InvalidHandle));
    let frame = apple(2, reply.clone(), MOBILE_SAMPLE).unwrap();
    assert_eq!(frame["screen"]["card"]["remaining"], "73%");
    assert_eq!(frame["work"]["activity"], "start");
    assert_eq!(
        frame["screen"]["choices"]["devices"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        !frame["screen"]
            .to_string()
            .contains("fixture-only-credential")
    );
    assert_eq!(apple(2, reply, MOBILE_SAMPLE), Err(Status::InvalidHandle));
    let _ = apple(
        2,
        json!({"session":session,"action":"begin","intent":{"kind":"refresh"}}),
        &[],
    )
    .unwrap();
    let expired = apple(
        2,
        json!({"session":session,"action":"received","status":401,"id":2}),
        &[],
    )
    .unwrap();
    assert_eq!(expired["work"]["vault"], json!({"stored":null}));
    assert_eq!(expired["work"]["activity"], "stop");
    assert!(expired["screen"]["connectionID"].is_null());
    assert!(expired["screen"]["card"].is_null());
    apple(
        2,
        json!({"session":session,"action":"saved","success":true,"id":3}),
        &[],
    )
    .unwrap();
    let close = json!({"session":session,"action":"close"});
    assert_eq!(
        apple(2, close.clone(), &[]).unwrap(),
        json!({"closed":true})
    );
    assert_eq!(apple(2, close, &[]), Err(Status::InvalidHandle));
}

#[test]
fn live_phase_respects_local_readings_without_authorizing_limits() {
    let mut state = serde_json::from_slice::<Value>(MOBILE_SAMPLE).unwrap()["state"].take();
    state["workingCount"] = json!(0);
    state["sessions"] = json!([]);
    state["providers"][0]["state"] = json!("unavailable");
    state["providers"][0]["windows"] = json!([]);
    state["providers"][0]["updatedAt"] = Value::Null;
    let render = |state: &Value, ko, stale| {
        apple(
            3,
            json!({"action":"card","now":1000,"stale":stale,"korean":ko}),
            &serde_json::to_vec(state).unwrap(),
        )
        .unwrap()
    };
    for local in ["ready", "partial"] {
        state["providers"][0]["localState"] = json!(local);
        for ko in [false, true] {
            let reading = render(&state, ko, false);
            assert_eq!(reading["phase"], if ko { "대기 중" } else { "Idle" });
            assert_ne!(reading["today"], "—");
            assert_eq!(reading["remaining"], "—");
            let offline = render(&state, ko, true);
            assert_eq!(offline["phase"], if ko { "오프라인" } else { "Offline" });
            assert_eq!(offline["today"], "—");
        }
    }
    state["providers"][0]["localState"] = json!("stale");
    let stale = render(&state, false, false);
    assert_eq!(stale["today"], "—");
    assert_eq!(stale["phase"], "Waiting for usage");
    state["providers"][0]["localState"] = json!("ready");
    state["providers"][0]["todayTokens"] = json!(0);
    assert_eq!(render(&state, false, false)["phase"], "Idle");
    state["providers"][0]["state"] = json!("needsAuth");
    assert_eq!(render(&state, false, false)["phase"], "Sign in on desktop");
    state["waitingCount"] = json!(1);
    assert_eq!(render(&state, false, false)["phase"], "Needs input");
}

#[test]
fn live_content_limits_and_island_controls_bind_to_current_connection() {
    let mut state = serde_json::from_slice::<Value>(MOBILE_SAMPLE).unwrap()["state"].clone();
    state["providerPicker"]["isOpen"] = json!(true);
    let body = serde_json::to_vec(&state).unwrap();
    let card = |now: u32| {
        apple(
            3,
            json!({"action":"card","now":now,"stale":false,"korean":false}),
            &body,
        )
        .unwrap()
    };
    let current = card(1000);
    assert_eq!(current["remaining"], "73%");
    assert_eq!(
        current["controls"]["choices"][1]["spoken"],
        "Show Claude Code"
    );
    assert_eq!(current["controls"]["actions"][0]["name"], "Unpin");
    let command: Value = serde_json::from_str(
        current["controls"]["choices"][1]["command"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let binding = coderim_mobile::Credential::from_storage(SAMPLE_LOGIN)
        .unwrap()
        .connection_id();
    let prepare = |id: &str, cmd: &Value| {
        apple(
            3,
            json!({"action":"prepare","stored":SAMPLE_LOGIN,"command":cmd,"connectionID":id}),
            &[],
        )
    };
    let call = prepare(&binding, &command).unwrap();
    assert_eq!(call["url"], "https://fixture.invalid/v1/view");
    let nav: Value = serde_json::from_str(call["body"].as_str().unwrap()).unwrap();
    assert_eq!(nav["providerID"], "claude");
    assert_eq!(nav["deviceID"], "computer-1");
    assert_eq!(nav["expectedRevision"], 3);
    assert_eq!(prepare("old", &command), Err(Status::InvalidHandle));
    assert_eq!(
        prepare(&binding, &json!({"kind":"deleteAccount"})),
        Err(Status::InvalidRequest)
    );
    state["viewRevision"] = json!(9);
    let old = apple(
        3,
        json!({"action":"receive","command":command,"status":200,"previous":state}),
        MOBILE_SAMPLE,
    )
    .unwrap();
    assert_eq!(old, json!({"accepted":false,"state":null}));
    let stale = card(1660);
    assert_eq!(stale["remaining"], "—");
    assert_eq!(stale["today"], "—");
    assert!(stale["sessions"].as_array().unwrap().is_empty());
}

#[test]
fn island_quick_pin_catalog_groups_and_flat_pages_use_wire_commands() {
    let mut state = serde_json::from_slice::<Value>(MOBILE_SAMPLE).unwrap()["state"].clone();
    state["focus"]["providerCount"] = json!(100);
    state["providerPicker"]["isOpen"] = json!(true);
    let render = |state: &Value| {
        let bytes = serde_json::to_vec(state).unwrap();
        apple(
            3,
            json!({"action":"card","now":1000,"stale":false,"korean":true}),
            &bytes,
        )
        .unwrap()["controls"]
            .clone()
    };
    let navigation = |button: &Value| {
        let command: Value = serde_json::from_str(button["command"].as_str().unwrap()).unwrap();
        assert_eq!(command["kind"], "navigate");
        let value = &command["navigation"];
        assert_eq!(value["expectedRevision"], 3);
        assert_eq!(value["pickerVersion"], 2);
        value.clone()
    };

    let quick = render(&state);
    assert_eq!(quick["caption"], "빠른 선택");
    assert_eq!(navigation(&quick["actions"][0])["axis"], "provider-all");
    assert_eq!(navigation(&quick["actions"][1])["axis"], "provider-pin");
    assert_eq!(quick["actions"][1]["name"], "고정 해제");
    assert_eq!(quick["choices"][0]["pinned"], true);
    assert_eq!(quick["choices"][0]["phase"], "working");
    state["providerPicker"]["isCurrentPinned"] = json!(false);
    assert_eq!(render(&state)["actions"][1]["name"], "고정");
    state["providerPicker"]["canPinCurrent"] = json!(false);
    let full = render(&state);
    assert_eq!(full["caption"], "고정 3개 사용 중");
    assert_eq!(full["actions"].as_array().unwrap().len(), 1);

    state["providerPicker"] = json!({
        "isOpen":true,"mode":"all","options":[],"page":0,"pageCount":34,"canGoBack":true,
        "groups":[
            {"id":"2.1.0","firstName":"Service 81","lastName":"Service 84","count":4},
            {"id":"2.1.1","firstName":"Service 85","lastName":"Service 88","count":4},
            {"id":"2.1.2","firstName":"Service 89","lastName":"Service 91","count":3}
        ]
    });
    let catalog = render(&state);
    assert_eq!(catalog["choices"].as_array().unwrap().len(), 3);
    assert_eq!(navigation(&catalog["actions"][0])["axis"], "provider-back");
    let first = navigation(&catalog["choices"][0]);
    assert_eq!(first["axis"], "provider-group");
    assert_eq!(first["groupID"], "2.1.0");
    assert_eq!(catalog["choices"][0]["spoken"], "Service 81–Service 84 · 4");
    state["providerPicker"] = json!({"isOpen":true,"page":22,"pageCount":34,"options":[]});
    let flat = render(&state);
    assert_eq!(flat["caption"], "23 / 34");
    for (index, delta) in [-1, 1].into_iter().enumerate() {
        let page = navigation(&flat["actions"][index]);
        assert_eq!(page["axis"], "provider-page");
        assert_eq!(page["direction"], delta);
    }
}

#[test]
fn mobile_activity_checkpoint_stays_out_of_the_display_and_is_removed_with_the_account() {
    let session = apple(2, json!({"action":"open"}), &[]).unwrap()["session"]
        .as_u64()
        .unwrap();
    let event = |mut value: Value, body: &[u8]| {
        value["session"] = json!(session);
        value["korean"] = json!(true);
        value["context"] = json!({"now":1000,"foreground":true,"permitted":true});
        apple(2, value, body).unwrap()
    };
    let begin = |intent| event(json!({"action":"begin","intent":intent}), &[]);
    let reply = |id: u64, status: u16, body: &[u8]| {
        event(json!({"action":"received","status":status,"id":id}), body)
    };
    begin(json!({"kind":"restore","stored":SAMPLE_LOGIN}));
    let running = reply(1, 200, MOBILE_SAMPLE);
    assert!(running["activityRecord"].is_string());
    assert!(running["screen"].get("activityRecord").is_none());
    let stopped = begin(json!({"kind":"stop"}));
    assert_ne!(stopped["activityRecord"], running["activityRecord"]);
    reply(2, 0, &[]);
    begin(
        json!({"kind":"connect","payload":"CODERIM-PAIR-1\nhttps://fixture.invalid\nfixture-pairing-id\nfixture-pairing-secret"}),
    );
    let current = reply(3, 401, br#"{"error":"pairing_expired"}"#);
    assert_eq!(current["activityRecord"], stopped["activityRecord"]);
    assert!(
        current["screen"]["notice"]
            .as_str()
            .unwrap()
            .contains("기존 연결은 유지")
    );
    assert_eq!(current["screen"]["warning"], true);
    assert!(current["work"]["vault"].is_null());
    begin(json!({"kind":"deleteAccount"}));
    let retry = reply(4, 503, &[]);
    assert_eq!(retry["activityRecord"], stopped["activityRecord"]);
    begin(json!({"kind":"deleteAccount"}));
    let deleted = reply(5, 200, br#"{"ok":true}"#);
    assert!(deleted["activityRecord"].is_null());
    assert_eq!(deleted["work"]["activity"], "stop");
    event(json!({"action":"close"}), &[]);
}
