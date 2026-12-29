use super::*;

const EPOCH: f64 = 1_768_478_400.;
struct NoBindings;
impl Platform for NoBindings {
    fn invoke(&self, _: &'static str, _: Value) -> Result<Value> {
        panic!("pure protocol test invoked a binding")
    }
}

fn snapshot() -> Value {
    serde_json::from_str(include_str!("../test/clients/windows-snapshot.json")).unwrap()
}

#[test]
fn escaped_surrogates_round_trip_without_changing_escapes_or_pairs() {
    let bytes = br#"["\\ud800","\ud800","\ud83d\ude00","\udc00","\u0041"]"#;
    assert_eq!(
        model::parse_json(bytes).unwrap(),
        json!([r"\ud800", "�", "😀", "�", "A"])
    );
    for broken in [
        br#""\ud800\q""#.as_slice(),
        br#""\uG000""#,
        br#"{"token":"\udc00""#,
    ] {
        assert!(model::parse_json(broken).is_err());
    }
    assert_eq!(model::text(&json!("a😀"), 2), "a�");
    assert_eq!(model::text(&json!("\u{202e} TASK\n\u{0000}"), 20), "TASK");
}

#[test]
fn publish_is_allowlisted_and_preserves_unknowns() {
    let mut input = snapshot();
    input["secret"] = json!("synthetic-only");
    input["providers"][0]["accountEmail"] = json!("synthetic-only");
    input["providers"][0]["windows"][0]["remainingPercent"] = json!(125);
    input["providers"][0]["todayTokens"] = json!(9_007_199_254_740_992_u64);
    input["sessions"][0]["prompt"] = json!("synthetic-only");
    let safe = model::sanitize(&input, EPOCH).unwrap();
    assert!(!safe.to_string().contains("synthetic-only"));
    assert!(safe["providers"][0]["windows"][0]["remainingPercent"].is_null());
    assert!(safe["providers"][0]["todayTokens"].is_null());
    assert_eq!(safe["providers"][1]["todayTokens"], 206);
    assert_eq!(safe["sessions"][0]["title"], "");
}

#[test]
fn snapshot_rejects_duplicates_unknown_session_providers_and_clock_skew() {
    let source = snapshot();
    let mut next = source.clone();
    next["providers"][0]["id"] = json!("claude");
    assert_eq!(model::sanitize(&next, EPOCH), Err(INVALID));
    next = source.clone();
    next["sessions"][0]["providerID"] = json!("missing");
    assert_eq!(model::sanitize(&next, EPOCH), Err(INVALID));
    assert!(model::sanitize(&source, EPOCH + 120.).is_ok());
    assert_eq!(
        model::sanitize(&source, EPOCH - 121.).unwrap_err().code,
        "invalid_timestamp"
    );
}

#[test]
fn freshness_and_connection_run_on_independent_clocks() {
    let base = snapshot();
    let prefs = json!({"providerIDs":["codex"]});
    let state =
        |offset: f64| model::content(&base, &prefs, EPOCH, EPOCH + offset, model::ONLINE_WINDOW);
    assert_eq!(state(240.)["providers"][0]["state"], "ready");
    assert_eq!(model::fresh_until(&state(120.), EPOCH + 120.), EPOCH + 241.);
    assert_eq!(state(241.)["providers"][0]["state"], "stale");
    assert!(model::working(&state(659.)));
    assert!(!model::working(&state(660.)));
}

#[test]
fn reservations_and_revisions_are_bound_to_the_active_computer() {
    let devices = [json!({"id":"a","snapshot":snapshot(),"receivedAt":timestamp(EPOCH)})];
    let relay = Relay::new(NoBindings);
    let check = |body: Value| {
        picker::navigate(
            &relay.store,
            &devices,
            &json!({"providerIDs":[]}),
            &json!({"revision":2}),
            &body,
            EPOCH,
        )
    };
    assert_eq!(
        check(json!({"axis":"provider","direction":1,"expectedRevision":1})).unwrap(),
        None
    );
    assert_eq!(
        check(json!({"axis":"provider","providerID":"claude","deviceID":"b","expectedRevision":2}))
            .unwrap_err()
            .code,
        "display_changed"
    );
    let view =
        check(json!({"axis":"provider","providerID":"claude","deviceID":"a","expectedRevision":2}))
            .unwrap()
            .unwrap();
    assert_eq!(view["revision"], 3);
    assert_eq!(view["providerHistory"]["a"]["recent"], json!(["claude"]));
}

#[test]
fn published_activity_uses_seconds_and_an_explicit_byte_limit() {
    let state = json!({"staleAt":timestamp(EPOCH+60.5)});
    let end = model::payload(&state, EPOCH + 0.75, "end", &json!({})).unwrap();
    assert_eq!(end["aps"]["timestamp"], timestamp(EPOCH));
    assert_eq!(end["aps"]["dismissal-date"], timestamp(EPOCH));
    let huge = json!({"staleAt":0,"text":"🌊".repeat(1200)});
    assert_eq!(
        model::payload(&huge, EPOCH, "update", &json!({}))
            .unwrap_err()
            .code,
        "activity_too_large"
    );
}

#[test]
fn only_valid_http_json_reaches_the_typed_router() {
    assert_eq!(
        model::wire("GET", "/health", true, 0).unwrap_err().code,
        "invalid_path"
    );
    assert_eq!(
        model::wire("POST", "/v1/accounts", false, 262145)
            .unwrap_err()
            .status,
        413
    );
    assert!(model::wire("POST", "/v1/accounts", false, 262144).is_ok());
    assert_eq!(
        model::decode("[]", "application/json").unwrap_err().code,
        "invalid_json"
    );
    assert_eq!(model::decode("{}", "text/plain").unwrap_err().status, 415);
    let request = json!({"op":"decode","args":{"data":"{}","mime":"application/json","authorization":"Basic fixture"}});
    let result = Relay::new(NoBindings).execute(&request).unwrap();
    assert_eq!(result, json!({"body":{},"token":null}));
}

#[test]
fn registration_rate_limits_expire_at_the_exact_deadline() {
    let mut budget = budget::Budget::default();
    for _ in 0..5 {
        budget.limit("fixture".into(), 5, 300., EPOCH).unwrap();
    }
    assert_eq!(
        budget.limit("fixture".into(), 5, 300., EPOCH + 299.),
        Err(LIMIT)
    );
    budget
        .limit("fixture".into(), 5, 300., EPOCH + 300.)
        .unwrap();
}

#[test]
fn apns_hosts_are_fixed_even_when_a_transport_supplies_extra_fields() {
    let mut engine = Relay::new(NoBindings);
    let mut input = json!({"op":"apns","now":timestamp(EPOCH),"args":{"environment":"sandbox","priority":5,
        "token":"a".repeat(64),"teamID":"TEAM","keyID":"KEY","bundleID":"dev.coderim.mobile","host":"https://relay.test"}});
    let request = engine.execute(&input).unwrap();
    assert!(string(&request["url"]).starts_with("https://api.sandbox.push.apple.com/3/device/"));
    assert_eq!(request["headers"]["apns-priority"], "5");
    input["args"]["environment"] = json!("unconfigured");
    assert_eq!(engine.execute(&input), Err(INVALID));
}

#[test]
fn unknown_commands_and_bad_private_data_never_echo_back_to_clients() {
    let request = json!({"op":"no-such-command","args":{"secret":"synthetic-only"}});
    let response = Relay::new(NoBindings).reply(&request);
    assert_eq!(
        response["error"],
        json!({"code":"internal_error","status":500})
    );
    assert!(!response.to_string().contains("synthetic-only"));
}
