use std::cell::RefCell;

use coderim_contracts::{Profile, Snapshot as Companion};
use coderim_mobile::*;
use jiff::{Timestamp, tz::TimeZone};
use serde_json::{Value, json};

const BASE: i64 = 1_768_478_400;
const TOKEN: &str = "synthetic-desktop-grant-for-local-tests";
const RELAY: &str = "https://sample.invalid";
const QR: &str =
    "CODERIM-PAIR-1\nhttps://sample.invalid\nfixture-pairing-id\nfixture-pairing-secret";
fn now(s: i64) -> Timestamp {
    Timestamp::from_second(BASE + s).unwrap()
}
fn endpoint() -> Endpoint {
    Endpoint::parse(RELAY).unwrap()
}
fn source() -> Companion {
    Companion::decode(
        include_bytes!("../../../compat/baseline/macos/snapshot.json"),
        Profile::Mac,
    )
    .unwrap()
}
fn session() -> Session {
    Session {
        provider_id: "codex".into(),
        phase: Phase::Working,
        title: "PRIVATE TASK".into(),
        since: Some(BASE as f64),
    }
}
fn start() -> Value {
    json!({"id":"fixture-pairing-id","secret":"fixture-pairing-secret","expiresAt":BASE+300})
}
fn grant() -> Value {
    json!({"token":TOKEN,"expiresAt":BASE+86400,"deviceID":"fixture-mac"})
}
fn ok() -> Value {
    json!({"ok":true})
}
fn advance(desktop: &mut Desktop, sec: i64) -> Option<Job> {
    desktop.next(
        now(sec),
        Some(&source()),
        &[session()],
        false,
        &TimeZone::UTC,
    )
}
struct Fixture {
    call: RefCell<Option<Value>>,
    status: u16,
    body: Value,
}
impl Transport for Fixture {
    fn execute(&self, call: &Call) -> Result<(u16, Vec<u8>)> {
        assert!(!format!("{call:?}").contains("fixture-"));
        assert!(!format!("{call:?}").contains(TOKEN));
        *self.call.borrow_mut() = Some(
            json!({"method":call.method,"url":call.url(),"bearer":call.bearer(),
            "body":call.body().map(|s|serde_json::from_str::<Value>(s).unwrap()),"timeout":call.timeout}),
        );
        if self.status == 0 {
            return Err(Error::Offline);
        }
        Ok((self.status, serde_json::to_vec(&self.body).unwrap()))
    }
}
fn answer(job: Job, status: u16, body: Value) -> (Completion, Value) {
    let fixture = Fixture {
        call: RefCell::new(None),
        status,
        body,
    };
    let completion = job.run(&Relay::new(&fixture));
    (completion, fixture.call.into_inner().unwrap_or_default())
}
fn exchange(desktop: &mut Desktop, sec: i64, status: u16, body: Value, expected: Event) -> Value {
    let job = advance(desktop, sec).expect("expected job");
    assert!(desktop.is_busy());
    assert!(advance(desktop, sec).is_none());
    let (result, request) = answer(job, status, body);
    assert_eq!(desktop.complete(result, now(sec)), expected);
    request
}
fn restored() -> Desktop {
    let mut d = Desktop::new(Profile::Mac, "Sample");
    d.restore(Credential::new(endpoint(), TOKEN.into(), 1.).unwrap());
    d
}

#[test]
fn origin_and_pairing_are_canonical_bounded_and_never_custom_urls() {
    assert_eq!(
        Endpoint::parse(" https://SAMPLE.invalid:443/ ").unwrap(),
        endpoint()
    );
    assert_eq!(
        Endpoint::parse("https://sample.invalid:8443/")
            .unwrap()
            .as_str(),
        "https://sample.invalid:8443"
    );
    for url in [
        "http://sample.invalid",
        "https://",
        "https://name@sample.invalid",
        "https://sample.invalid/path",
        "https://sample.invalid?user",
        "https://sample.invalid#frag",
        "https://sample.invalid\\path",
        "https://sample.invalid/../",
        "https://sample.invalid:0",
        "https://sample.invalid//",
    ] {
        assert_eq!(Endpoint::parse(url), Err(Error::Origin));
    }
    let parsed = PairingLink::parse(&QR.replace(RELAY, "https://SAMPLE.invalid:443/")).unwrap();
    assert_eq!(parsed.payload(), QR);
    assert!(!format!("{parsed:?}").contains("fixture"));
    for bad in [
        QR.to_owned() + "\n",
        QR.replace(RELAY, &format!(" {RELAY}")),
        QR.replace("fixture-pairing-id", "x"),
        QR.replace("fixture-pairing-secret", "invalid secret !"),
        "coderim://pair".into(),
        "x".repeat(513),
    ] {
        assert!(PairingLink::parse(&bad).is_err());
    }
}
#[test]
fn grant_is_validated_before_use_and_vault_round_trips_expired_metadata() {
    let c = restored().credential().unwrap().clone();
    assert_eq!(
        Credential::from_storage(&c.to_storage().unwrap()).unwrap(),
        c
    );
    assert_eq!(c.connection_id().len(), 64);
    assert!(!format!("{c:?}").contains(TOKEN));
    for token in ["short".into(), "x".repeat(129), format!("{TOKEN}\nextra")] {
        assert_eq!(Credential::new(endpoint(), token, 1.), Err(Error::Invalid));
    }
    let mut d = Desktop::new(Profile::Mac, "Sample");
    d.start(endpoint()).unwrap();
    exchange(&mut d, 0, 200, start(), Event::OfferReady);
    exchange(
        &mut d,
        1,
        200,
        json!({"token":TOKEN,"expiresAt":BASE+367*86400}),
        Event::Expired,
    );
    assert!(!d.is_connected());
    exchange(&mut d, 2, 200, ok(), Event::None);
}
#[test]
fn pairing_polls_use_long_deadline_and_retry_lost_answers() {
    let mut d = Desktop::new(Profile::Mac, "  Sample Mac ");
    assert!(advance(&mut d, 0).is_none());
    d.start(endpoint()).unwrap();
    assert_eq!(d.start(endpoint()), Err(Error::Busy));
    let req = exchange(&mut d, 0, 200, start(), Event::OfferReady);
    assert_eq!(
        req,
        json!({"method":"POST","url":format!("{RELAY}/v1/pairing/start"),"bearer":null,
            "body":{"name":"Sample Mac","platform":"macOS"},"timeout":15})
    );
    assert_eq!(d.offer().unwrap().link.payload(), QR);
    let poll = exchange(
        &mut d,
        1,
        200,
        json!({"pending":true,"expiresAt":BASE+300}),
        Event::None,
    );
    assert_eq!(poll["timeout"], 30);
    assert_eq!(poll["bearer"], Value::Null);
    assert_eq!(poll["body"]["id"], "fixture-pairing-id");
    assert!(advance(&mut d, 1).is_none());
    exchange(&mut d, 2, 0, Value::Null, Event::Failed(Error::Offline));
    assert!(advance(&mut d, 3).is_none());
    exchange(&mut d, 5, 200, grant(), Event::Connected);
    assert!(d.is_connected() && !d.is_pairing() && d.offer().is_none());
    let rename = exchange(&mut d, 5, 200, ok(), Event::Renamed);
    assert_eq!(rename["method"], "PUT");
    assert_eq!(rename["bearer"], TOKEN);
    let snapshot = exchange(&mut d, 5, 200, ok(), Event::Published);
    assert_eq!(snapshot["body"]["sessions"][0]["title"], "");
    assert_eq!(snapshot["body"]["providers"][0]["todayTokens"], 1200);
    assert_eq!(
        snapshot["body"]["providers"][0]["windows"][0]["remainingPercent"],
        21.
    );
}
#[test]
fn cancel_ignores_late_poll_revokes_grant_and_preserves_new_offer() {
    let mut d = Desktop::new(Profile::Windows, "Sample PC");
    d.start(endpoint()).unwrap();
    let req = exchange(&mut d, 0, 200, start(), Event::OfferReady);
    assert_eq!(req["body"]["platform"], "windows");
    let old = advance(&mut d, 1).unwrap();
    d.cancel();
    assert!(d.offer().is_none());
    d.start(endpoint()).unwrap();
    let new = advance(&mut d, 2).unwrap();
    let (late, _) = answer(old, 200, grant());
    assert_eq!(d.complete(late, now(3)), Event::None);
    assert!(d.is_busy() && d.is_pairing() && !d.is_connected());
    let (ready, _) = answer(new, 200, start());
    assert_eq!(d.complete(ready, now(4)), Event::OfferReady);
    let revoke = exchange(&mut d, 4, 200, ok(), Event::None);
    assert_eq!(revoke["method"], "DELETE");
    assert_eq!(revoke["url"], format!("{RELAY}/v1/session"));
    assert_eq!(revoke["bearer"], TOKEN);
    assert!(d.offer().is_some());
}
#[test]
fn offer_expiry_is_capped_to_five_minutes_and_late_grants_are_revoked() {
    for late in [false, true] {
        let mut d = Desktop::new(Profile::Mac, "Mac");
        d.start(endpoint()).unwrap();
        let mut response = start();
        response["expiresAt"] = json!(BASE + 3600);
        exchange(&mut d, 0, 200, response, Event::OfferReady);
        assert_eq!(d.offer().unwrap().expires_at, (BASE + 300) as f64);
        if late {
            let (completion, _) = answer(advance(&mut d, 299).unwrap(), 200, grant());
            assert_eq!(d.complete(completion, now(300)), Event::Expired);
            exchange(&mut d, 301, 200, ok(), Event::None);
        } else {
            assert_eq!(
                exchange(&mut d, 300, 200, grant(), Event::Expired),
                Value::Null
            );
        }
        assert!(!d.is_connected() && !d.is_pairing());
    }
}
#[test]
fn sampling_follows_advertised_heartbeat_backoff_and_immediate_privacy_change() {
    let mut d = restored();
    exchange(&mut d, 0, 200, ok(), Event::Renamed);
    let full = d
        .next(now(0), Some(&source()), &[session()], true, &TimeZone::UTC)
        .unwrap();
    let (done, req) = answer(full, 200, ok());
    assert_eq!(req["body"]["sessions"][0]["title"], "PRIVATE TASK");
    assert_eq!(d.complete(done, now(0)), Event::Published);
    // Turning off titles does not wait for the next sampling interval.
    let redacted = exchange(&mut d, 1, 0, Value::Null, Event::Failed(Error::Offline));
    assert!(!redacted.to_string().contains("PRIVATE TASK"));
    assert!(advance(&mut d, 2).is_none());
    exchange(
        &mut d,
        16,
        200,
        json!({"ok":true,"interval":1,"notice":"Reduced"}),
        Event::Published,
    );
    assert_eq!(d.notice(), Some("Reduced"));
    for s in [17, 31, 46, 61, 75] {
        assert!(advance(&mut d, s).is_none());
    }
    exchange(&mut d, 76, 200, ok(), Event::Published);
    assert_eq!(d.last_sent_at(), Some(now(76)));
    assert!(d.notice().is_none());
    d.set_name("New device");
    let rename = exchange(
        &mut d,
        77,
        500,
        Value::Null,
        Event::Failed(Error::Rejected(500)),
    );
    assert_eq!(rename["body"]["name"], "New device");
    assert!(advance(&mut d, 78).is_none());
    exchange(&mut d, 92, 200, ok(), Event::Renamed);
}
#[test]
fn auth_expiry_stops_publication_disconnect_is_local_first() {
    let mut d = restored();
    exchange(&mut d, 0, 200, ok(), Event::Renamed);
    exchange(&mut d, 0, 401, Value::Null, Event::Expired);
    assert!(!d.is_connected());
    assert!(advance(&mut d, 16).is_none());
    let mut d = restored();
    exchange(&mut d, 0, 200, ok(), Event::Renamed);
    let (done, _) = answer(advance(&mut d, 0).unwrap(), 200, ok());
    d.disconnect();
    assert!(!d.is_connected());
    assert_eq!(d.complete(done, now(1)), Event::None);
    assert!(d.last_sent_at().is_none());
    let req = exchange(&mut d, 1, 0, Value::Null, Event::Unconfirmed);
    assert_eq!(req["method"], "DELETE");
    assert!(advance(&mut d, 2).is_none());
}
#[test]
fn relay_json_preserves_subsecond_provider_timestamps() {
    let mut review = Snapshot::project(&source(), Profile::Mac, &[], false, now(0), &TimeZone::UTC);
    // One ULP of drift here makes an unchanged phone preview appear different.
    review.providers[0].updated_at = Some(1_798_500_530.257_861_9);
    let wire = serde_json::to_vec(&review).unwrap();
    let decoded: Snapshot = serde_json::from_slice(&wire).unwrap();
    assert_eq!(decoded.providers, review.providers);
    assert!(decoded.same_content(&review));
}

#[test]
fn current_limits_expire_independently_of_device_usage() {
    let mut projected =
        Snapshot::project(&source(), Profile::Mac, &[], false, now(0), &TimeZone::UTC);
    let provider = &mut projected.providers[0];
    let at = provider.updated_at.unwrap();
    assert!(provider.limits_current(at + 300.));
    assert!(!provider.limits_current(at + 300.5));
    provider.windows[0].resets_at = Some(at + 10.);
    assert!(provider.limits_current(at + 9.));
    assert!(!provider.limits_current(at + 10.));
    assert_eq!(provider.today_tokens, Some(1200));
}

#[test]
fn local_tokens_preserve_measured_zero_and_never_fill_in_a_quota_clock() {
    use coderim_contracts::{Period, State, Tokens};
    let mut data = source();
    data.providers[0].limits = Default::default();
    let project = |data: &Companion| {
        Snapshot::project(data, Profile::Mac, &[], false, now(0), &TimeZone::UTC)
            .providers
            .remove(0)
    };
    let current = project(&data);
    assert_eq!(current.today_tokens, Some(1200));
    assert_eq!(current.updated_at, None);
    assert!(!current.limits_current(BASE as f64));
    for (state, expected) in [
        (State::Unavailable, None),
        (State::AccessDenied, None),
        (State::Disabled, None),
        (State::Ready, Some(0)),
    ] {
        let local = data.providers[0].local_usage.as_mut().unwrap();
        local.totals.insert(Period::Today, Tokens::default());
        local.state = state;
        let projected = project(&data);
        assert_eq!(projected.local_state, state);
        assert_eq!(projected.today_tokens, expected);
    }
}

#[test]
fn projection_limits_providers_sessions_and_unshared_fields() {
    let mut src = source();
    src.providers[0].plan = Some("PRIVATE PLAN".into());
    src.providers[0].limits.message = Some("PRIVATE MESSAGE".into());
    src.providers[1].enabled = false;
    let mut sessions = Vec::new();
    for i in 0..80 {
        sessions.push(Session {
            since: Some(i as f64),
            ..session()
        });
    }
    sessions.push(Session {
        phase: Phase::Waiting,
        title: "한".repeat(61),
        ..session()
    });
    sessions.push(Session {
        phase: Phase::Waiting,
        provider_id: "claude".into(),
        ..session()
    });
    let projected = Snapshot::project(&src, Profile::Mac, &sessions, false, now(0), &TimeZone::UTC);
    assert_eq!(projected.providers.len(), 1);
    assert_eq!(projected.sessions.len(), 64);
    assert_eq!(projected.sessions[0].phase, Phase::Waiting);
    assert_eq!(projected.sessions[1].since, Some(79.));
    let wire = serde_json::to_string(&projected).unwrap();
    for text in [
        "PRIVATE", "claude", "history", "plan", "scope", "message", "한",
    ] {
        assert!(!wire.contains(text));
    }
    let sharing = Snapshot::project(&src, Profile::Mac, &sessions, true, now(1), &TimeZone::UTC);
    assert_eq!(sharing.sessions[0].title.chars().count(), 60);
    assert!(!sharing.same_content(&projected));
}
