//! Drive the same serial protocol the iOS host uses. The responses below are
//! synthetic. No platform store, push channel or HTTP service participates.
use coderim_mobile::*;
use serde_json::{Value, json};

const TOKEN: &str = "fixture-only-credential-do-not-connect";
const BODY: &[u8] = include_bytes!("../fixtures/phone.json");
const OK: &[u8] = br#"{"ok":true}"#;

fn cx() -> Context {
    Context {
        now: 1_000.,
        permitted: true,
        foreground: true,
        ..Default::default()
    }
}

fn start() -> (Controller, Dispatch) {
    let mut controller = Controller::default();
    let stored = Credential::new(
        Endpoint::parse("https://fixture.invalid").unwrap(),
        TOKEN.into(),
        1.,
    )
    .unwrap()
    .to_storage()
    .unwrap();
    let work = controller.begin(Intent::Restore { stored }, &cx()).unwrap();
    assert!(controller.is_busy());
    assert_eq!(route(&work), "/v1/snapshot");
    (controller, work)
}

fn connected() -> Controller {
    let (mut controller, work) = start();
    let done = controller.received(work.id, 200, BODY, &cx()).unwrap();
    assert_eq!(done.activity, ActivityAction::Start);
    assert!(done.update);
    assert!(!controller.is_busy());
    controller
}

fn route(work: &Dispatch) -> &str {
    let call = work.request.as_ref().unwrap();
    assert_eq!(call.bearer(), Some(TOKEN));
    assert!(work.vault.is_none());
    call.url().strip_prefix("https://fixture.invalid").unwrap()
}
fn payload(work: &Dispatch) -> Value {
    serde_json::from_str(work.request.as_ref().unwrap().body().unwrap()).unwrap()
}

#[test]
fn preferences_update_only_after_ack_and_refreshed_snapshot() {
    let mut controller = connected();
    let op = controller
        .begin(
            Intent::Toggle {
                id: "codex".into(),
                enabled: false,
            },
            &cx(),
        )
        .unwrap();
    assert_eq!(route(&op), "/v1/preferences");
    assert_eq!(payload(&op), json!({"providerIDs":["claude"]}));
    assert!(controller.response().unwrap().preferences.includes("codex"));
    assert!(matches!(
        controller.begin(Intent::ShowAll, &cx()),
        Err(Error::Busy)
    ));
    assert!(matches!(
        controller.saved(op.id, true),
        Err(Error::Cancelled)
    ));
    let read = controller.received(op.id, 200, OK, &cx()).unwrap();
    assert_eq!(route(&read), "/v1/snapshot");
    assert!(matches!(
        controller.received(op.id, 200, OK, &cx()),
        Err(Error::Cancelled)
    ));
    let mut next = SnapshotResponse::parse(BODY).unwrap();
    next.preferences.provider_ids = vec!["claude".into()];
    next.display_providers.as_mut().unwrap().remove(0);
    next.state.providers[0].id = "claude".into();
    next.state.view_revision = Some(4);
    let done = controller
        .received(read.id, 200, &serde_json::to_vec(&next).unwrap(), &cx())
        .unwrap();
    assert!(done.update);
    assert!(!controller.response().unwrap().preferences.includes("codex"));
    assert!(matches!(
        controller.begin(
            Intent::Toggle {
                id: "claude".into(),
                enabled: false
            },
            &cx()
        ),
        Err(Error::Selection)
    ));
    let all = controller.begin(Intent::ShowAll, &cx()).unwrap();
    assert_eq!(payload(&all), json!({"providerIDs":[]}));
}

#[test]
fn obsolete_island_retries_once_without_replaying_navigation() {
    let mut controller = connected();
    let mut context = cx();
    let mut newer = controller.response().unwrap().state.clone();
    newer.view_revision = Some(5);
    context.island = Some(newer);
    let choose = Intent::Select {
        selection: Selection::Provider {
            id: "claude".into(),
        },
    };
    let select = controller.begin(choose, &context).unwrap();
    assert_eq!(route(&select), "/v1/view");
    assert_eq!(payload(&select)["expectedRevision"], 3);
    let retry = controller.received(select.id, 200, BODY, &context).unwrap();
    assert_eq!(route(&retry), "/v1/snapshot");
    let stop = controller.received(retry.id, 200, BODY, &context).unwrap();
    assert!(!stop.update && !controller.is_busy());
    assert_eq!(controller.notice(), Some(&Notice::Error(Error::Selection)));
    assert_eq!(controller.response().unwrap().state.view_revision, Some(3));
}

#[test]
fn stop_is_local_even_offline_and_manual_start_requires_permission() {
    let mut controller = connected();
    let stop = controller.begin(Intent::Stop, &cx()).unwrap();
    assert_eq!(route(&stop), "/v1/activities");
    assert_eq!(stop.activity, ActivityAction::Stop);
    let done = controller.received(stop.id, 0, &[], &cx()).unwrap();
    assert!(done.request.is_none());
    assert_eq!(controller.notice(), Some(&Notice::StoppedOffline));
    let read = controller.begin(Intent::Refresh, &cx()).unwrap();
    let done = controller.received(read.id, 200, BODY, &cx()).unwrap();
    assert_eq!(done.activity, ActivityAction::None);
    let denied = controller
        .begin(
            Intent::Show,
            &Context {
                permitted: false,
                ..cx()
            },
        )
        .unwrap();
    assert!(denied.request.is_none());
    assert_eq!(controller.notice(), Some(&Notice::ActivityPermission));
    let show = controller.begin(Intent::Show, &cx()).unwrap();
    assert_eq!(route(&show), "/v1/activities/resume");
    let started = controller.received(show.id, 200, OK, &cx()).unwrap();
    assert_eq!(started.activity, ActivityAction::Start);
}

#[test]
fn confirmed_device_removal_scrubs_the_display_before_refresh() {
    let mut controller = connected();
    assert!(matches!(
        controller.begin(
            Intent::Remove {
                device_id: "unknown".into()
            },
            &cx()
        ),
        Err(Error::Selection)
    ));
    let remove = controller
        .begin(
            Intent::Remove {
                device_id: "computer-1".into(),
            },
            &cx(),
        )
        .unwrap();
    assert_eq!(route(&remove), "/v1/devices/computer-1");
    assert!(controller.response().is_some());
    let read = controller.received(remove.id, 200, OK, &cx()).unwrap();
    assert_eq!(route(&read), "/v1/snapshot");
    assert_eq!(read.activity, ActivityAction::Stop);
    assert!(controller.response().is_none());
    let done = controller.received(read.id, 0, &[], &cx()).unwrap();
    assert!(!done.update && controller.offline());
    assert!(controller.response().is_none() && controller.credential().is_some());
}

#[test]
fn deletion_requires_remote_confirmation_but_signout_clears_first() {
    let mut controller = connected();
    let delete = controller.begin(Intent::DeleteAccount, &cx()).unwrap();
    assert_eq!(route(&delete), "/v1/account");
    let failed = controller.received(delete.id, 503, &[], &cx()).unwrap();
    assert!(failed.vault.is_none() && controller.response().is_some());
    let delete = controller.begin(Intent::DeleteAccount, &cx()).unwrap();
    let forgotten = controller.received(delete.id, 200, OK, &cx()).unwrap();
    assert!(forgotten.vault.unwrap().stored.is_none());
    assert_eq!(forgotten.activity, ActivityAction::Stop);
    assert!(controller.credential().is_none() && controller.response().is_none());
    assert!(
        controller
            .saved(forgotten.id, true)
            .unwrap()
            .request
            .is_none()
    );

    let mut controller = connected();
    let local = controller.begin(Intent::SignOut, &cx()).unwrap();
    assert!(local.vault.unwrap().stored.is_none() && local.request.is_none());
    assert!(controller.credential().is_none() && controller.response().is_none());
    let revoke = controller.saved(local.id, true).unwrap();
    assert_eq!(route(&revoke), "/v1/session");
    let done = controller.received(revoke.id, 0, &[], &cx()).unwrap();
    assert!(done.request.is_none());
    assert_eq!(controller.notice(), Some(&Notice::SignedOutOffline));
}

#[test]
fn expired_current_claim_clears_locally_but_expired_candidate_keeps_original() {
    let mut controller = connected();
    let link = |host: &str| Intent::Connect {
        payload: format!(
            "CODERIM-PAIR-1\nhttps://{host}\nfixture-pairing-id\nfixture-pairing-secret"
        ),
    };
    let create = controller.begin(link("other.invalid"), &cx()).unwrap();
    let grant = br#"{"token":"replacement-credential-do-not-connect","expiresAt":3600}"#;
    let claim = controller.received(create.id, 200, grant, &cx()).unwrap();
    let rollback = controller.received(claim.id, 401, &[], &cx()).unwrap();
    assert_eq!(
        rollback.request.unwrap().url(),
        "https://other.invalid/v1/account"
    );
    let done = controller.received(rollback.id, 401, &[], &cx()).unwrap();
    assert!(done.vault.is_none() && controller.response().is_some());
    let same = controller.begin(link("fixture.invalid"), &cx()).unwrap();
    assert_eq!(route(&same), "/v1/pairing/claim");
    let expired = controller.received(same.id, 401, &[], &cx()).unwrap();
    assert!(expired.vault.unwrap().stored.is_none());
    assert_eq!(expired.activity, ActivityAction::Stop);
    assert!(controller.credential().is_none() && controller.response().is_none());
    assert_eq!(controller.notice(), Some(&Notice::Error(Error::Expired)));
}

fn restarted(
    saved: &str,
    record: &str,
    active: bool,
    now: f64,
    response: &SnapshotResponse,
) -> (Controller, ActivityAction) {
    let mut controller = Controller::default();
    let context = Context {
        active,
        now,
        saved_activity: Some(record.into()),
        ..cx()
    };
    let request = controller
        .begin(
            Intent::Restore {
                stored: saved.into(),
            },
            &context,
        )
        .unwrap();
    let frame = controller
        .received(
            request.id,
            200,
            &serde_json::to_vec(response).unwrap(),
            &context,
        )
        .unwrap();
    (controller, frame.activity)
}

fn idle() -> SnapshotResponse {
    let mut result = SnapshotResponse::parse(BODY).unwrap();
    result.state.sessions.clear();
    result.state.working_count = 0;
    result
}

#[test]
fn expired_second_offer_is_not_an_expired_login() {
    let mut phone = connected();
    let prior = phone.activity_record();
    let join = || Intent::Connect {
        payload:
            "CODERIM-PAIR-1\nhttps://fixture.invalid\nfixture-pairing-id\nfixture-pairing-secret"
                .into(),
    };
    let add = phone.begin(join(), &cx()).unwrap();
    let declined = phone
        .received(add.id, 401, br#"{"error":"pairing_expired"}"#, &cx())
        .unwrap();
    assert_eq!(phone.notice(), Some(&Notice::PairingExpired));
    assert_eq!(declined.activity, ActivityAction::None);
    assert!(declined.vault.is_none() && declined.request.is_none());
    assert_eq!(phone.activity_record(), prior);
    assert_eq!(
        phone
            .response()
            .unwrap()
            .state
            .focus
            .as_ref()
            .unwrap()
            .device_id,
        "computer-1"
    );
    let try_again = phone.begin(join(), &cx()).unwrap();
    assert_eq!(route(&try_again), "/v1/pairing/claim");
    let login_expired = phone
        .received(try_again.id, 401, br#"{"error":"sign_in_required"}"#, &cx())
        .unwrap();
    assert_eq!(login_expired.activity, ActivityAction::Stop);
    assert!(login_expired.vault.unwrap().stored.is_none());
    assert!(phone.activity_record().is_none());
}

#[test]
fn local_stop_survives_relaunch_and_offline_snapshots_until_fresh_idle_or_resume() {
    let mut phone = connected();
    let saved = phone.credential().unwrap().to_storage().unwrap();
    let working = SnapshotResponse::parse(BODY).unwrap();
    let stop = phone.begin(Intent::Stop, &cx()).unwrap();
    let record = phone.activity_record().unwrap();
    let _ = phone.received(stop.id, 0, &[], &cx()).unwrap();
    assert_eq!(phone.activity_record().as_deref(), Some(record.as_str()));
    let (reopened, action) = restarted(&saved, &record, false, 1001., &working);
    assert_eq!(action, ActivityAction::None);
    assert_eq!(reopened.activity_record(), Some(record.clone()));
    let (_, late) = restarted(&saved, &record, true, 1002., &working);
    assert_eq!(late, ActivityAction::Stop);
    let mut stale = idle();
    stale.state.connection = "offline".into();
    let (mut offline, _) = restarted(&saved, &record, false, 1003., &stale);
    assert_eq!(offline.activity_record(), Some(record.clone()));
    let open = offline.begin(Intent::Show, &cx()).unwrap();
    let resumed = offline.received(open.id, 200, OK, &cx()).unwrap();
    assert_eq!(resumed.activity, ActivityAction::Start);
    assert!(offline.activity_record().is_none());
    let (mut after, _) = restarted(&saved, &record, false, 1005., &idle());
    assert!(after.activity_record().is_none());
    let read = after.begin(Intent::Refresh, &cx()).unwrap();
    let frame = after.received(read.id, 200, BODY, &cx()).unwrap();
    assert_eq!(frame.activity, ActivityAction::Start);
}

#[test]
fn automatic_idle_deadline_survives_multiple_restarts_and_new_work_resets_it() {
    let phone = connected();
    let saved = phone.credential().unwrap().to_storage().unwrap();
    let automatic = phone.activity_record().unwrap();
    let (waiting, action) = restarted(&saved, &automatic, true, 1010., &idle());
    assert_eq!(action, ActivityAction::None);
    let timer = waiting.activity_record().unwrap();
    assert_ne!(automatic, timer);
    let (almost, action) = restarted(&saved, &timer, true, 1129., &idle());
    assert_eq!(action, ActivityAction::None);
    assert_eq!(almost.activity_record(), Some(timer.clone()));
    let (busy, action) = restarted(
        &saved,
        &timer,
        true,
        1130.,
        &SnapshotResponse::parse(BODY).unwrap(),
    );
    assert_eq!(action, ActivityAction::None);
    assert_eq!(busy.activity_record(), Some(automatic));
    let (ended, action) = restarted(&saved, &timer, true, 1130., &idle());
    assert_eq!(action, ActivityAction::Stop);
    assert!(ended.activity_record().is_none());
}

#[test]
fn switching_an_automatic_activity_to_an_idle_device_starts_a_new_grace_period() {
    let phone = connected();
    let saved = phone.credential().unwrap().to_storage().unwrap();
    let (first, _) = restarted(
        &saved,
        &phone.activity_record().unwrap(),
        true,
        1010.,
        &idle(),
    );
    let mut other = idle();
    let focus = other.state.focus.as_mut().unwrap();
    focus.device_id = "computer-2".into();
    focus.device_index = 2;
    other.state.view_revision = Some(4);
    other.devices.as_mut().unwrap()[1].online = true;
    // The selected device can change via the Island while the phone app
    // is not running. Do not inherit computer-1's deadline on return.
    let (second, action) = restarted(
        &saved,
        &first.activity_record().unwrap(),
        true,
        1130.,
        &other,
    );
    assert_eq!(action, ActivityAction::None);
    let record = second.activity_record().unwrap();
    let (_, almost) = restarted(&saved, &record, true, 1249., &other);
    assert_eq!(almost, ActivityAction::None);
    let (_, ended) = restarted(&saved, &record, true, 1250., &other);
    assert_eq!(ended, ActivityAction::Stop);
}

#[test]
fn only_an_accepted_device_change_replaces_the_current_stop_policy() {
    let mut phone = connected();
    let stop = phone.begin(Intent::Stop, &cx()).unwrap();
    let _ = phone.received(stop.id, 200, OK, &cx()).unwrap();
    let prior = phone.activity_record().unwrap();
    let select = || Intent::Select {
        selection: Selection::Device {
            id: "computer-2".into(),
        },
    };
    let nav = phone.begin(select(), &cx()).unwrap();
    let rejected = phone.received(nav.id, 200, BODY, &cx()).unwrap();
    assert_eq!(rejected.activity, ActivityAction::None);
    assert_eq!(phone.activity_record(), Some(prior.clone()));
    let nav = phone.begin(select(), &cx()).unwrap();
    let mut other = SnapshotResponse::parse(BODY).unwrap();
    let focus = other.state.focus.as_mut().unwrap();
    focus.device_id = "computer-2".into();
    focus.device_index = 2;
    other.state.view_revision = Some(4);
    other.devices.as_mut().unwrap()[1].online = true;
    let accepted = phone
        .received(nav.id, 200, &serde_json::to_vec(&other).unwrap(), &cx())
        .unwrap();
    assert_eq!(accepted.activity, ActivityAction::Start);
    let next = phone.activity_record().unwrap();
    assert_ne!(next, prior);
    let remove = phone
        .begin(
            Intent::Remove {
                device_id: "computer-1".into(),
            },
            &cx(),
        )
        .unwrap();
    let read = phone.received(remove.id, 200, OK, &cx()).unwrap();
    assert_eq!(read.activity, ActivityAction::None);
    assert_eq!(phone.activity_record(), Some(next));
    other.devices.as_mut().unwrap().remove(0);
    let _ = phone
        .received(read.id, 200, &serde_json::to_vec(&other).unwrap(), &cx())
        .unwrap();
    let current = phone
        .begin(
            Intent::Remove {
                device_id: "computer-2".into(),
            },
            &cx(),
        )
        .unwrap();
    let read = phone.received(current.id, 200, OK, &cx()).unwrap();
    assert_eq!(read.activity, ActivityAction::Stop);
    assert!(phone.activity_record().is_none());
    let _ = phone.received(read.id, 0, &[], &cx()).unwrap();
    assert!(phone.response().is_none() && phone.activity_record().is_none());
}

#[test]
fn signout_and_replacement_login_have_independent_local_lifecycles() {
    let mut phone = connected();
    let stop = phone.begin(Intent::Stop, &cx()).unwrap();
    let _ = phone.received(stop.id, 200, OK, &cx()).unwrap();
    let prior = phone.activity_record().unwrap();
    let _ = phone.begin(Intent::SignOut, &cx()).unwrap();
    assert!(phone.activity_record().is_none());
    let next = Credential::new(
        Endpoint::parse("https://fixture.invalid").unwrap(),
        "replacement-credential-do-not-connect".into(),
        3000.,
    )
    .unwrap()
    .to_storage()
    .unwrap();
    for record in [&prior[..], "{", r#"{"version":99}"#] {
        let (_, action) = restarted(
            &next,
            record,
            false,
            1001.,
            &SnapshotResponse::parse(BODY).unwrap(),
        );
        assert_eq!(action, ActivityAction::Start);
    }
}

fn push_body() -> SnapshotResponse {
    let mut reply = SnapshotResponse::parse(BODY).unwrap();
    reply.push_configured = Some(true);
    reply
}

fn refresh_phone(
    phone: &mut Controller,
    context: &Context,
    snapshot: &SnapshotResponse,
) -> Dispatch {
    let read = phone.begin(Intent::Refresh, context).unwrap();
    assert_eq!(route(&read), "/v1/snapshot");
    phone
        .received(
            read.id,
            200,
            &serde_json::to_vec(snapshot).unwrap(),
            context,
        )
        .unwrap()
}

#[test]
fn interrupted_stop_retries_after_reconnect_and_ack_survives_relaunch() {
    let mut phone = connected();
    let saved = phone.credential().unwrap().to_storage().unwrap();
    let body = push_body();
    let mut context = Context {
        supports_push: true,
        active: true,
        ..cx()
    };
    assert!(refresh_phone(&mut phone, &context, &body).request.is_none());
    let stop = phone.begin(Intent::Stop, &context).unwrap();
    let record = phone.activity_record().unwrap();
    let _ = phone.received(stop.id, 0, &[], &context).unwrap();
    assert_eq!(phone.notice(), Some(&Notice::StoppedOffline));

    // The previously requested activity may still arrive after local Stop.
    // Restart while offline, then receive a fresh update for the same task.
    let mut restored = Controller::default();
    context.saved_activity = Some(record);
    let read = restored
        .begin(
            Intent::Restore {
                stored: saved.clone(),
            },
            &context,
        )
        .unwrap();
    let _ = restored.received(read.id, 0, &[], &context).unwrap();
    let replay = refresh_phone(&mut restored, &context, &body);
    assert_eq!(replay.activity, ActivityAction::Stop);
    assert!(
        replay.request.is_some(),
        "an offline Stop never reached the push relay"
    );
    assert_eq!(route(&replay), "/v1/activities");
    assert_eq!(replay.request.as_ref().unwrap().method, Method::Delete);
    let _ = restored.received(replay.id, 503, &[], &context).unwrap();
    context.active = false;
    context.now += 5.;
    assert!(
        refresh_phone(&mut restored, &context, &body)
            .request
            .is_none()
    );
    context.now += 60.;
    let retry = refresh_phone(&mut restored, &context, &body);
    assert_eq!(route(&retry), "/v1/activities");
    let ack = restored.received(retry.id, 200, OK, &context).unwrap();
    assert!(ack.request.is_none());
    assert!(restored.notice().is_none());
    context.saved_activity = restored.activity_record();
    let mut again = Controller::default();
    let read = again
        .begin(Intent::Restore { stored: saved }, &context)
        .unwrap();
    let after = again
        .received(read.id, 200, &serde_json::to_vec(&body).unwrap(), &context)
        .unwrap();
    assert_eq!(after.activity, ActivityAction::None);
    assert!(after.request.is_none());
}

#[test]
fn interrupted_stop_does_not_cross_a_new_device_a_fresh_idle_or_an_explicit_resume() {
    for scenario in ["idle", "device", "resume", "server-disabled", "stale"] {
        let mut phone = connected();
        let mut response = push_body();
        let context = Context {
            supports_push: true,
            ..cx()
        };
        let _ = refresh_phone(&mut phone, &context, &response);
        let stop = phone.begin(Intent::Stop, &context).unwrap();
        let _ = phone.received(stop.id, 0, &[], &context).unwrap();
        match scenario {
            "idle" => {
                response.state.working_count = 0;
                response.state.sessions.clear();
            }
            "device" => {
                response.state.focus.as_mut().unwrap().device_id = "computer-2".into();
                response.state.view_revision = Some(4);
            }
            "resume" => {
                let resume = phone.begin(Intent::Show, &context).unwrap();
                let _ = phone.received(resume.id, 200, OK, &context).unwrap();
            }
            "server-disabled" => response.push_configured = Some(false),
            "stale" => response.state.connection = "offline".into(),
            _ => unreachable!(),
        }
        let refreshed = refresh_phone(&mut phone, &context, &response);
        assert!(refreshed.request.is_none(), "{scenario}");
        if matches!(scenario, "idle" | "device" | "resume") {
            assert!(phone.notice().is_none(), "{scenario}");
            assert!(phone.activity_record().is_none(), "{scenario}");
        }
    }
}

#[test]
fn recovered_foreground_refresh_clears_its_own_error_but_not_a_user_action_notice() {
    let mut phone = connected();
    for status in [429, 503, 200] {
        let read = phone.begin(Intent::Refresh, &cx()).unwrap();
        let _ = phone.received(read.id, status, b"{}", &cx()).unwrap();
        assert!(matches!(phone.notice(), Some(Notice::Error(_))));
        let _ = refresh_phone(&mut phone, &cx(), &SnapshotResponse::parse(BODY).unwrap());
        assert!(
            phone.notice().is_none(),
            "recovered HTTP {status} still shows a failure"
        );
    }
    let _ = phone
        .begin(
            Intent::Show,
            &Context {
                permitted: false,
                ..cx()
            },
        )
        .unwrap();
    let _ = refresh_phone(&mut phone, &cx(), &SnapshotResponse::parse(BODY).unwrap());
    assert_eq!(phone.notice(), Some(&Notice::ActivityPermission));
}

#[test]
fn foreground_interval_adapts_to_a_failed_read_and_relay_capacity() {
    let mut phone = connected();
    assert_eq!(phone.refresh_seconds(), 5);
    let mut healthy = push_body();
    for (status, wait) in [(0, 20), (429, 60), (503, 60)] {
        let read = phone.begin(Intent::Refresh, &cx()).unwrap();
        let _ = phone.received(read.id, status, &[], &cx()).unwrap();
        assert_eq!(phone.refresh_seconds(), wait);
        let _ = refresh_phone(&mut phone, &cx(), &healthy);
        assert_eq!(phone.refresh_seconds(), 5);
    }
    healthy.notice = Some("Busy".into());
    let _ = refresh_phone(&mut phone, &cx(), &healthy);
    assert_eq!(phone.refresh_seconds(), 60);
}

#[test]
fn cold_offline_launch_can_stop_the_existing_island_before_the_first_read() {
    let (mut phone, read) = start();
    let mut active = push_body();
    active.state.sessions[0].title = "Do not retain this text".into();
    let context = Context {
        supports_push: true,
        active: true,
        island: Some(active.state.clone()),
        ..cx()
    };
    let _ = phone.received(read.id, 0, &[], &context).unwrap();
    assert!(phone.response().is_none());
    let stop = phone.begin(Intent::Stop, &context).unwrap();
    assert_eq!(stop.activity, ActivityAction::Stop);
    let record = phone.activity_record().unwrap();
    assert!(!record.contains("Do not retain") && !record.contains(TOKEN));
    let _ = phone.received(stop.id, 0, &[], &context).unwrap();
    let replay = refresh_phone(&mut phone, &context, &active);
    assert_eq!(route(&replay), "/v1/activities");
    assert_eq!(replay.activity, ActivityAction::Stop);
}

#[test]
fn failed_remote_start_registration_falls_back_only_when_permitted_in_foreground() {
    let body = push_body();
    let mut context = Context {
        supports_push: true,
        push_start_failed: true,
        ..cx()
    };
    for (foreground, permitted, want) in [
        (false, true, ActivityAction::None),
        (true, false, ActivityAction::None),
        (true, true, ActivityAction::Start),
    ] {
        let (mut phone, read) = start();
        context.foreground = foreground;
        context.permitted = permitted;
        let end = phone
            .received(read.id, 200, &serde_json::to_vec(&body).unwrap(), &context)
            .unwrap();
        assert_eq!(end.activity, want);
        assert!(!phone.activity_suppressed());
    }
    let mut phone = connected();
    let stop = phone.begin(Intent::Stop, &context).unwrap();
    let _ = phone.received(stop.id, 0, &[], &context).unwrap();
    let retry = refresh_phone(&mut phone, &context, &body);
    assert_eq!(retry.activity, ActivityAction::None);
    assert!(phone.activity_suppressed());
    assert_eq!(route(&retry), "/v1/activities");
    assert_eq!(retry.request.unwrap().method, Method::Delete);
}

#[test]
fn upgrading_an_acknowledged_v1_stop_does_not_replay_it() {
    let mut phone = connected();
    let saved = phone.credential().unwrap().to_storage().unwrap();
    let stop = phone.begin(Intent::Stop, &cx()).unwrap();
    let _ = phone.received(stop.id, 200, OK, &cx()).unwrap();
    let mut v1: Value = serde_json::from_str(&phone.activity_record().unwrap()).unwrap();
    let policy = v1["policy"].as_object_mut().unwrap();
    assert_eq!(policy.remove("pendingStop"), Some(json!(false)));
    let context = Context {
        saved_activity: Some(v1.to_string()),
        supports_push: true,
        ..cx()
    };
    let mut next = Controller::default();
    let read = next
        .begin(Intent::Restore { stored: saved }, &context)
        .unwrap();
    let after = next
        .received(
            read.id,
            200,
            &serde_json::to_vec(&push_body()).unwrap(),
            &context,
        )
        .unwrap();
    assert!(next.activity_suppressed());
    assert_eq!(after.activity, ActivityAction::None);
    assert!(after.request.is_none());
    let local = refresh_phone(&mut next, &cx(), &SnapshotResponse::parse(BODY).unwrap());
    assert_eq!(local.activity, ActivityAction::None);
    assert!(local.request.is_none());
}

#[test]
fn failed_signout_cleanup_can_retry_without_restoring_the_saved_connection() {
    for episode in ["offline", "revoked", "deleted", "expired"] {
        let mut phone = connected();
        let saved = phone.credential().unwrap().to_storage().unwrap();
        let local = match episode {
            "deleted" => {
                let request = phone.begin(Intent::DeleteAccount, &cx()).unwrap();
                phone.received(request.id, 200, OK, &cx()).unwrap()
            }
            "expired" => {
                let request = phone.begin(Intent::Refresh, &cx()).unwrap();
                phone.received(request.id, 401, &[], &cx()).unwrap()
            }
            _ => phone.begin(Intent::SignOut, &cx()).unwrap(),
        };
        let revoke = phone.saved(local.id, false).unwrap();
        if matches!(episode, "offline" | "revoked") {
            assert_eq!(route(&revoke), "/v1/session");
            let _ = phone
                .received(
                    revoke.id,
                    if episode == "offline" { 0 } else { 200 },
                    OK,
                    &cx(),
                )
                .unwrap();
        } else {
            assert!(revoke.request.is_none());
        }
        assert_eq!(phone.notice(), Some(&Notice::StorageNotCleared));
        assert!(phone.credential().is_none() && phone.response().is_none());
        let checkpoint = phone
            .activity_record()
            .expect("saved login would be used at relaunch");
        assert!(!checkpoint.contains(TOKEN));
        let retry = phone.begin(Intent::SignOut, &cx()).unwrap();
        assert!(retry.vault.unwrap().stored.is_none() && retry.request.is_none());
        let _ = phone.saved(retry.id, true).unwrap();
        assert!(phone.activity_record().is_none());
        let warning = (episode == "offline").then_some(Notice::SignedOutOffline);
        assert_eq!(phone.notice(), warning.as_ref());

        let mut restarted = Controller::default();
        let cx = Context {
            saved_activity: Some(checkpoint),
            ..cx()
        };
        let sweep = restarted
            .begin(Intent::Restore { stored: saved }, &cx)
            .unwrap();
        assert!(sweep.request.is_none() && sweep.vault.unwrap().stored.is_none());
        assert!(restarted.credential().is_none() && restarted.response().is_none());
        let done = restarted.saved(sweep.id, true).unwrap();
        assert!(done.request.is_none() && restarted.activity_record().is_none());
        assert_eq!(restarted.notice(), warning.as_ref());
    }
}

#[test]
fn pending_signout_never_overwrites_or_deletes_a_new_connection() {
    let mut previous = connected();
    let logout = previous.begin(Intent::SignOut, &cx()).unwrap();
    let revoke = previous.saved(logout.id, false).unwrap();
    let _ = previous.received(revoke.id, 0, &[], &cx()).unwrap();
    let record = previous.activity_record().unwrap();
    assert!(previous.needs_removal());
    assert!(matches!(
        previous.begin(Intent::Refresh, &cx()),
        Err(Error::Storage)
    ));
    assert!(!previous.is_busy());
    let retry = previous.begin(Intent::SignOut, &cx()).unwrap();
    let _ = previous.saved(retry.id, false).unwrap();
    assert_eq!(previous.activity_record().as_ref(), Some(&record));
    let different = Credential::new(
        Endpoint::parse("https://fixture.invalid").unwrap(),
        "new-connection-for-a-different-user".into(),
        9000.,
    )
    .unwrap();
    let mut fresh = Controller::default();
    let context = Context {
        saved_activity: Some(record),
        ..cx()
    };
    let read = fresh
        .begin(
            Intent::Restore {
                stored: different.to_storage().unwrap(),
            },
            &context,
        )
        .unwrap();
    assert!(!fresh.needs_removal());
    assert!(read.vault.is_none() && read.request.is_some());
    assert_eq!(fresh.credential(), Some(&different));
}
