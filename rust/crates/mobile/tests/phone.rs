use std::cell::RefCell;
use std::collections::VecDeque;

use coderim_mobile::*;
use serde_json::{Value, json};

const TOKEN: &str = "synthetic-phone-credential-for-local-tests";
const NEW_TOKEN: &str = "synthetic-candidate-for-local-tests";
const OLD: &str = "https://first.invalid";
const NEW: &str = "https://second.invalid";
fn link(origin: &str) -> PairingLink {
    PairingLink::parse(&format!(
        "CODERIM-PAIR-1\n{origin}\nfixture-pairing-id\nfixture-pairing-secret"
    ))
    .unwrap()
}
fn original() -> Credential {
    Credential::new(Endpoint::parse(OLD).unwrap(), TOKEN.into(), 1.).unwrap()
}
fn active() -> Phone {
    let mut phone = Phone::default();
    phone.restore(original());
    phone
}
fn grant() -> Value {
    json!({"token":NEW_TOKEN,"expiresAt":1_800_000_000})
}
fn claim() -> Value {
    json!({"deviceID":"computer-2","name":"Office","platform":"windows"})
}
fn ok() -> Value {
    json!({"ok":true})
}
fn fixture() -> SnapshotResponse {
    SnapshotResponse::parse(include_bytes!("../fixtures/phone.json")).unwrap()
}
struct TestRelay {
    sent: RefCell<Vec<(Method, String, Option<String>)>>,
    responses: RefCell<VecDeque<(u16, Value)>>,
}
fn queue(values: Vec<(u16, Value)>) -> Relay<TestRelay> {
    Relay::new(TestRelay {
        sent: RefCell::default(),
        responses: RefCell::new(values.into()),
    })
}
impl Transport for TestRelay {
    fn execute(&self, call: &Call) -> Result<(u16, Vec<u8>)> {
        self.sent.borrow_mut().push((
            call.method,
            call.url().to_string(),
            call.bearer().map(String::from),
        ));
        let (status, body) = self
            .responses
            .borrow_mut()
            .pop_front()
            .expect("unplanned relay call");
        if status == 0 {
            return Err(Error::Offline);
        }
        Ok((status, serde_json::to_vec(&body).unwrap()))
    }
}

#[test]
fn canonical_same_origin_labels_existing_account_without_replacement() {
    let mut phone = active();
    let generation = phone.generation();
    let relay = queue(vec![(200, claim())]);
    let result = phone
        .enroll(&relay, &link("https://FIRST.invalid:443/"), |_| {
            panic!("must not overwrite")
        })
        .unwrap();
    assert_eq!(result.device_id, "computer-2");
    assert_eq!(phone.generation(), generation);
    assert_eq!(phone.credential(), Some(&original()));
    assert_eq!(
        *relay.0.sent.borrow(),
        [(
            Method::Post,
            format!("{OLD}/v1/pairing/claim"),
            Some(TOKEN.into())
        )]
    );
}
#[test]
fn switched_relay_saves_before_retiring_old_and_never_forwards_old_token() {
    let mut phone = active();
    let relay = queue(vec![(200, grant()), (200, claim()), (0, Value::Null)]);
    phone
        .enroll(&relay, &link(NEW), |candidate| {
            assert_eq!(candidate.endpoint().as_str(), NEW);
            assert_eq!(relay.0.sent.borrow().len(), 2);
            Ok(())
        })
        .unwrap();
    assert_eq!(phone.credential().unwrap().endpoint().as_str(), NEW);
    assert_eq!(
        *relay.0.sent.borrow(),
        [
            (Method::Post, format!("{NEW}/v1/accounts"), None),
            (
                Method::Post,
                format!("{NEW}/v1/pairing/claim"),
                Some(NEW_TOKEN.into())
            ),
            (
                Method::Delete,
                format!("{OLD}/v1/session"),
                Some(TOKEN.into())
            ),
        ]
    );
    assert_eq!(
        Command::Claim {
            payload: link(NEW).payload()
        }
        .prepare(Some(&original()))
        .unwrap_err(),
        Error::Origin
    );
}
#[test]
fn rejected_claim_and_storage_failure_roll_back_only_candidate() {
    for (code, expected) in [
        (401, Error::Expired),
        (409, Error::Rejected(409)),
        (200, Error::Storage),
    ] {
        let mut phone = active();
        let relay = queue(vec![(200, grant()), (code, claim()), (200, ok())]);
        let generation = phone.generation();
        assert_eq!(
            phone.enroll(&relay, &link(NEW), |_| Err(Error::Storage)),
            Err(expected)
        );
        assert_eq!(phone.credential(), Some(&original()));
        assert_eq!(phone.generation(), generation);
        assert_eq!(
            relay.0.sent.borrow()[2],
            (
                Method::Delete,
                format!("{NEW}/v1/account"),
                Some(NEW_TOKEN.into())
            )
        );
    }
}
#[test]
fn destructive_delete_requires_confirmation_and_logout_is_local_first() {
    let mut phone = active();
    let relay = queue(vec![(0, Value::Null), (0, Value::Null), (200, ok())]);
    assert_eq!(phone.sign_out(&relay, true), Err(Error::Offline));
    assert_eq!(phone.credential(), Some(&original()));
    assert_eq!(phone.sign_out(&relay, false), Err(Error::Offline));
    assert!(phone.credential().is_none());
    phone.restore(original());
    phone.sign_out(&relay, true).unwrap();
    assert!(phone.credential().is_none());
}
#[test]
fn revision_data_and_evaluation_order_keep_phone_and_island_coherent() {
    let mut phone = active();
    let generation = phone.generation();
    let response = fixture();
    assert!(phone.apply(generation, response.clone(), None).unwrap());
    let mut next = response.clone();
    next.state.view_revision = Some(2);
    next.state.data_version = Some(1000.);
    assert!(!phone.apply(generation, next.clone(), None).unwrap());
    next.state.view_revision = Some(3);
    next.state.data_version = Some(5.);
    next.state.evaluated_at = Some(2000.);
    assert!(!phone.apply(generation, next.clone(), None).unwrap());
    next.state.data_version = Some(6.);
    next.state.evaluated_at = Some(900.);
    next.state.stale_at = 3000.;
    assert!(!phone.apply(generation, next.clone(), None).unwrap());
    next.state.evaluated_at = None;
    assert!(next.state.supersedes(&response.state));
    next.state.evaluated_at = Some(1200.);
    let mut island = next.state.clone();
    island.view_revision = Some(4);
    assert!(
        !phone
            .apply(generation, next.clone(), Some(&island))
            .unwrap()
    );
    assert_eq!(phone.response(), Some(&response));
    phone.restore(original());
    assert_eq!(phone.apply(generation, next, None), Err(Error::Cancelled));
}
#[test]
fn device_and_service_selection_guard_revision_device_and_eligible_ids() {
    let response = fixture();
    let chosen = Selection::Provider {
        id: "claude".into(),
    }
    .request(&response)
    .unwrap();
    assert_eq!(
        serde_json::to_value(&chosen).unwrap(),
        json!({"axis":"provider","providerID":"claude",
          "deviceID":"computer-1","expectedRevision":3,"direction":1})
    );
    assert!(!chosen.matches(&response.state));
    let mut next = response.state.clone();
    next.providers[0].id = "claude".into();
    assert!(chosen.matches(&next));
    next.focus.as_mut().unwrap().device_id = "computer-2".into();
    assert!(!chosen.matches(&next));
    let device = Selection::Device {
        id: "computer-2".into(),
    }
    .request(&response)
    .unwrap();
    assert_eq!(device.axis, "device-select");
    assert!(device.matches(&next));
    assert_eq!(
        Selection::Provider { id: "old".into() }.request(&response),
        Err(Error::Selection)
    );
    assert_eq!(
        Selection::Device {
            id: "missing".into()
        }
        .request(&response),
        Err(Error::Selection)
    );
}
#[test]
fn preferences_preserve_disconnected_choices_and_never_disable_everything() {
    let mut response = fixture();
    let all = response.preferences.clone();
    assert!(all.includes("future"));
    let selected = all
        .toggle(&response.available_providers, "codex", false)
        .unwrap();
    assert!(selected.includes("claude"));
    assert!(!selected.includes("codex"));
    assert!(
        selected
            .toggle(&response.available_providers, "claude", false)
            .is_err()
    );
    response.preferences.provider_ids = vec!["offline".into()];
    assert_eq!(response.filter_options().last().unwrap().id, "offline");
    assert!(
        response
            .preferences
            .toggle(&response.available_providers, "codex", true)
            .unwrap()
            .includes("offline")
    );
    for ids in [
        vec!["bad/path".into()],
        vec!["x".into(), "x".into()],
        (0..101).map(|n| n.to_string()).collect(),
    ] {
        assert!(Preference { provider_ids: ids }.validate().is_err());
    }
}
#[test]
fn manual_stop_is_sticky_until_idle_and_auto_activity_ends_after_two_minutes() {
    let mut policy = ActivityPolicy::default();
    let mut next = fixture();
    assert_eq!(
        policy.evaluate(&next, 1000., false, true, true),
        ActivityAction::Start
    );
    policy.stop();
    assert_eq!(
        policy.evaluate(&next, 1001., false, true, true),
        ActivityAction::None
    );
    next.state.working_count = 0;
    policy.evaluate(&next, 1002., false, true, true);
    next.state.working_count = 1;
    assert_eq!(
        policy.evaluate(&next, 1003., false, true, true),
        ActivityAction::Start
    );
    next.state.working_count = 0;
    assert_eq!(
        policy.evaluate(&next, 1004., true, true, true),
        ActivityAction::None
    );
    assert_eq!(
        policy.evaluate(&next, 1123., true, true, true),
        ActivityAction::None
    );
    assert_eq!(
        policy.evaluate(&next, 1124., true, true, true),
        ActivityAction::Stop
    );
    policy.resume();
    assert_eq!(
        policy.evaluate(&next, 1125., true, true, true),
        ActivityAction::None
    );
    assert_eq!(
        policy.evaluate(&next, 1400., true, true, true),
        ActivityAction::None
    );
}
#[test]
fn foreground_permissions_push_and_staleness_prevent_duplicate_activity_starts() {
    let mut policy = ActivityPolicy::default();
    let mut next = fixture();
    for (time, active, foreground, permitted) in [
        (1000., true, true, true),
        (1000., false, false, true),
        (1000., false, true, false),
        (1660., false, true, true),
    ] {
        assert_eq!(
            policy.evaluate(&next, time, active, foreground, permitted),
            ActivityAction::None
        );
    }
    next.push_configured = Some(true);
    assert_eq!(
        policy.evaluate(&next, 1000., false, true, true),
        ActivityAction::None
    );
    next.push_configured = None;
    next.state.connection = "offline".into();
    assert_eq!(
        policy.evaluate(&next, 1000., false, true, true),
        ActivityAction::None
    );
}
#[test]
fn phone_routes_keep_auth_origin_and_resume_separate_from_registration() {
    let account = original();
    let push = "a1".repeat(32);
    for (action, method, path) in [
        (Command::Refresh, Method::Get, "snapshot"),
        (
            Command::Preferences {
                preferences: Preference::default(),
            },
            Method::Put,
            "preferences",
        ),
        (
            Command::StartToken {
                push_token: push.clone(),
            },
            Method::Post,
            "push-to-start",
        ),
        (Command::ForgetStartToken, Method::Delete, "push-to-start"),
        (
            Command::Register {
                activity_id: "live-1".into(),
                push_token: push,
            },
            Method::Post,
            "activities",
        ),
        (Command::Stop, Method::Delete, "activities"),
        (Command::Resume, Method::Post, "activities/resume"),
        (
            Command::Remove {
                device_id: "computer-1".into(),
            },
            Method::Delete,
            "devices/computer-1",
        ),
    ] {
        let call = action.prepare(Some(&account)).unwrap();
        assert_eq!(call.url(), format!("{OLD}/v1/{path}"));
        assert_eq!(call.method, method);
        assert_eq!(call.bearer(), Some(TOKEN));
        assert_eq!(call.body().is_none(), method == Method::Get);
        assert_eq!(action.prepare(None).unwrap_err(), Error::Expired);
    }
    for action in [
        Command::Remove {
            device_id: "../user".into(),
        },
        Command::StartToken {
            push_token: "x".into(),
        },
        Command::Register {
            activity_id: "?".into(),
            push_token: "b".repeat(64),
        },
    ] {
        assert!(action.prepare(Some(&account)).is_err());
    }
}
#[test]
fn malformed_oversized_and_redirect_responses_are_rejected_without_body_details() {
    let refresh = Command::Refresh;
    assert!(matches!(
        refresh.receive(200, b"{private"),
        Err(Error::Invalid)
    ));
    assert!(matches!(
        refresh.receive(200, &vec![b' '; RESPONSE_LIMIT + 1]),
        Err(Error::TooLarge)
    ));
    for code in [302, 403, 409, 429, 503] {
        assert!(
            matches!(refresh.receive(code,b"private"),Err(Error::Rejected(status)) if status==code)
        );
    }
    let mut value = json!(fixture());
    value["state"]["providers"][0]["windows"][0]["remainingPercent"] = json!(101);
    assert!(SnapshotResponse::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    let mut response = fixture();
    response.devices = Some(vec![
        Device {
            id: "one".into(),
            ..Default::default()
        };
        17
    ]);
    assert!(response.validate().is_err());
}
#[test]
fn picker_targets_are_bounded_and_unambiguous_on_the_phone() {
    let mut value = fixture();
    let picker = value.state.provider_picker.as_mut().unwrap();
    picker.options[0].name = "⭐".repeat(32);
    assert!(value.validate().is_ok());
    let picker = value.state.provider_picker.as_mut().unwrap();
    picker.options[1].id = picker.options[0].id.clone();
    assert_eq!(value.validate(), Err(Error::Invalid));
    let picker = value.state.provider_picker.as_mut().unwrap();
    picker.options.clear();
    picker.groups = Some(vec![Group {
        id: "0.2.1".into(),
        first_name: "First".into(),
        last_name: "Last".into(),
        count: 6,
    }]);
    assert!(value.validate().is_ok());
    let picker = value.state.provider_picker.as_mut().unwrap();
    picker.groups.as_mut().unwrap()[0].id = "0.3.1".into();
    assert_eq!(value.validate(), Err(Error::Invalid));
    let mut value = fixture();
    value.state.sessions[0].title = "x".repeat(241);
    assert_eq!(value.validate(), Err(Error::Invalid));
    let mut value = fixture();
    value.state.providers[0].windows[0].resets_at = Some(f64::INFINITY);
    assert_eq!(value.validate(), Err(Error::Invalid));
    assert_eq!(
        Navigation {
            axis: "provider-picker".into(),
            direction: 1,
            device_id: Some("other".into()),
            expected_revision: 3,
            ..Default::default()
        }
        .validate(),
        Err(Error::Selection)
    );
}
#[test]
fn legacy_state_and_catalog_group_picker_both_round_trip() {
    let mut response = fixture();
    response.state.provider_picker = None;
    response.state.view_revision = None;
    response.state.evaluated_at = None;
    response.state.data_version = None;
    response.devices = None;
    response.display_providers = None;
    response.push_configured = None;
    assert_eq!(
        SnapshotResponse::parse(&serde_json::to_vec(&response).unwrap()).unwrap(),
        response
    );
    for axis in [
        "provider-picker",
        "provider-page",
        "provider-all",
        "provider-back",
        "provider-group",
        "provider-pin",
        "device",
        "provider",
    ] {
        let nav = Navigation {
            axis: axis.into(),
            direction: 1,
            expected_revision: 3,
            picker_version: Some(2),
            group_id: (axis == "provider-group").then(|| "0.1".into()),
            ..Default::default()
        };
        let call = Command::Navigate { navigation: nav }
            .prepare(Some(&original()))
            .unwrap();
        assert_eq!(call.url(), format!("{OLD}/v1/view"));
    }
    for bad in ["", ".", "0.3", "x.y"] {
        let nav = Navigation {
            axis: "provider-group".into(),
            direction: 1,
            group_id: Some(bad.into()),
            ..Default::default()
        };
        assert_eq!(nav.validate(), Err(Error::Selection));
    }
}
