use super::*;
use serde_json::{Value, json};

const SRC: &[u8] = include_bytes!("../../../../compat/baseline/macos/snapshot.json");
const LIMITS: &str = "CodexMeterLimitsWidget";
const HISTORY: &str = "CodexMeterHistoryWidget";

fn snapshot() -> Value {
    let mut snapshot: Value = serde_json::from_slice(SRC).unwrap();
    let row = &mut snapshot["providers"][0];
    row["history"] = json!({
        "scope":"this-mac","state":"ready","updatedAt":"2026-01-15T12:00:00Z",
        "timeZoneIdentifier":"UTC","totalTokens":5200,"estimatedCostUSD":1.25,"costIsPartial":true,
        "days":[
            {"date":"2026-01-14T00:00:00Z","tokens":4000,"estimatedCostUSD":1.00,"costIsPartial":true},
            {"date":"2026-01-15T00:00:00Z","tokens":1200,"estimatedCostUSD":0.25,"costIsPartial":false}
        ]
    });
    for i in 1..=4 {
        row["limits"]["windows"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "id":format!("session-{i}"), "name":format!("Session {i}"), "usedPercent": 20.0
            }));
    }
    snapshot
}

fn entry(body: &Value, kind: &str, family: &str, ko: bool) -> Value {
    let options = json!({"kind":kind,"family":family, "provider":"codex",
        "ko":ko, "now":1768478400_i64, "zone":"UTC"});
    let data = timeline(
        &serde_json::to_vec(&options).unwrap(),
        &serde_json::to_vec(body).unwrap(),
        &AtomicBool::new(false),
    )
    .unwrap();
    serde_json::from_slice::<Value>(&data).unwrap()["entries"][0].take()
}

#[test]
fn usage_sizes_keep_omitted_window_count_and_restore_local_totals_or_chart() {
    let body = snapshot();
    let small = entry(&body, LIMITS, "small", false);
    assert_eq!(small["extraWindows"], 3);
    assert!(small["bars"].as_array().unwrap().is_empty());
    assert!(small["totals"].as_array().unwrap().is_empty());
    let medium = entry(&body, LIMITS, "medium", false);
    assert_eq!(medium["totals"][0]["value"], "1,200 tokens");
    assert_eq!(medium["extraWindows"], 3);
    assert!(medium["bars"].as_array().unwrap().is_empty());
    let large = entry(&body, LIMITS, "large", false);
    assert_eq!(large["extraWindows"], 1);
    assert_eq!(large["extraLabel"], "1 more limit in CodeRim");
    assert_eq!(large["windows"].as_array().unwrap().len(), 4);
    assert_eq!(large["bars"], json!([1.0, 0.3]));
    assert_eq!(large["totals"].as_array().unwrap().len(), 2);
    assert_eq!(large["totals"][1]["cost"], "≥ $1.25");
    assert!(large["note"].as_str().unwrap().contains("Unpriced"));
    assert!(large["chartLabel"].as_str().unwrap().contains("5,200"));
}

#[test]
fn stale_history_never_masquerades_as_a_fresh_quota_and_unsupported_cost_is_absent() {
    let mut body = snapshot();
    body["providers"][0]["history"]["state"] = "stale".into();
    let stale = entry(&body, LIMITS, "large", true);
    assert_eq!(stale["state"], "ready");
    assert_eq!(stale["historyStale"], true);
    assert_eq!(stale["totals"][0]["label"], "최근");
    assert!(stale["note"].as_str().unwrap().contains("마지막"));
    body["providers"][0]["history"] = Value::Null;
    let none = entry(&body, LIMITS, "large", true);
    assert!(none["bars"].as_array().unwrap().is_empty());
    assert_eq!(none["totals"][0]["value"], "1,200 토큰");
    assert!(none["totals"][0]["cost"].is_null());
    body["providers"][0]["enabled"] = false.into();
    let off = entry(&body, LIMITS, "large", true);
    assert!(off["totals"].as_array().unwrap().is_empty());
    assert_eq!(off["extraWindows"], 0);
}

#[test]
fn history_includes_local_calendar_labels_and_accessible_totals() {
    let mut body = snapshot();
    let english = entry(&body, HISTORY, "large", false);
    assert_eq!(english["chartDates"], json!(["Jan 14", "Jan 15"]));
    assert_eq!(english["totals"][2]["day"], "Jan 14");
    let korean = entry(&body, HISTORY, "large", true);
    assert_eq!(korean["chartDates"], json!(["1월 14일", "1월 15일"]));
    assert!(korean["chartLabel"].as_str().unwrap().contains("5,200"));
    body["providers"][0]["history"]["estimatedCostUSD"] = Value::Null;
    body["providers"][0]["history"]["costIsPartial"] = false.into();
    for day in body["providers"][0]["history"]["days"]
        .as_array_mut()
        .unwrap()
    {
        day["estimatedCostUSD"] = Value::Null;
        day["costIsPartial"] = false.into();
    }
    let free = entry(&body, HISTORY, "medium", false);
    assert_eq!(free["note"], "This Mac · 30 days");
}

#[test]
fn local_usage_timeline_ages_the_source_check_even_after_a_fresh_export() {
    for elapsed in [0, 299, 300, 301, 600] {
        let now = 1_768_478_400_i64 + elapsed;
        let mut body = snapshot();
        let current = Timestamp::from_second(now).unwrap().to_string();
        body["generatedAt"] = json!(current);
        let local = &mut body["providers"][0]["localUsage"];
        local["updatedAt"] = json!("2026-01-15T12:00:00Z");
        local["periodsAsOf"] = json!(current);
        let options = json!({"kind":"CodexMeterUsageWidget", "family":"small",
            "provider":"codex", "now":now, "zone":"UTC"});
        let data = timeline(
            &serde_json::to_vec(&options).unwrap(),
            &serde_json::to_vec(&body).unwrap(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let payload: Value = serde_json::from_slice(&data).unwrap();
        let entry = &payload["entries"][0];
        assert_eq!(
            entry["state"],
            if elapsed <= 300 { "ready" } else { "stale" }
        );
        assert_eq!(entry["updatedAt"], 1_768_478_400_i64);
        assert_eq!(entry["spokenValue"], "1,200");
    }
}
