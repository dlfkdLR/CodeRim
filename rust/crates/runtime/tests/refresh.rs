use coderim_contracts::{Profile, Provider, State, Timestamp, Window};
use coderim_domain::limits::{Alert, Cadence};
use coderim_providers::{Failure, MeasuredAccount};
use coderim_runtime::refresh::*;
use jiff::tz::TimeZone;

fn reading(id: &str, ms: i64, used: f64) -> Provider {
    let mut row = Provider::new(id, true).unwrap();
    row.limits.state = State::Ready;
    row.limits.windows.push(Window {
        id: format!("{id}|300|{}", ms + 18_000_000),
        name: "5h".into(),
        used_percent: Some(used),
        duration_minutes: 300,
        resets_at: Timestamp::from_millisecond(ms + 18_000_000).ok(),
        ..Window::default()
    });
    row.limits.updated_at = Timestamp::from_millisecond(ms).ok();
    row
}

static UTC: TimeZone = TimeZone::UTC;
fn evaluate(alerts: &mut Alerts, ms: i64) -> Evaluation<'_> {
    Evaluation {
        now: Timestamp::from_millisecond(ms).unwrap(),
        zone: &UTC,
        hidden_when_absent: false,
        thresholds: true,
        alerts,
    }
}

fn deliver(
    service: &mut Service,
    alerts: &mut Alerts,
    ms: i64,
    result: Result<Provider, Failure>,
) -> Outcome {
    let job = service
        .request(Reason::User, Cadence::Manual, ms)
        .unwrap()
        .with_measured_account(MeasuredAccount::Verified("a".repeat(64)));
    service.accept(&job, result, evaluate(alerts, ms))
}

fn arm(service: &Service, alerts: &mut Alerts, index: usize) {
    let choices = alerts.choices(
        service,
        &service.provider,
        service.provider.limits.updated_at.unwrap(),
    );
    let choice = choices[index].as_ref().expect("available limit");
    assert!(!choice.armed);
    assert!(alerts.change_recovery(
        service,
        &service.provider,
        service.provider.limits.updated_at.unwrap(),
        &choice.action
    ));
}

#[test]
fn shared_refresh_fixtures_run_through_the_publisher() {
    let inputs: Vec<serde_json::Value> = serde_json::from_str(include_str!(
        "../../../../Tests/Fixtures/provider-refresh-v1.json"
    ))
    .unwrap();
    assert_eq!(inputs.len(), 8);
    for profile in [Profile::Mac, Profile::Windows] {
        for item in &inputs {
            let id = item["provider"].as_str().unwrap();
            let mut service = Service::new(id, "acct", profile).unwrap();
            let mut alerts = Alerts::default();
            let failure = match item["failure"].as_str().unwrap() {
                "unavailable" => Failure::Unavailable,
                "error" => Failure::Invalid,
                "needsAuth" => Failure::NeedsAuth,
                "unsupported" => Failure::Unsupported,
                other => panic!("{other}"),
            };
            assert_eq!(
                deliver(&mut service, &mut alerts, 1, Ok(reading(id, 1, 30.))),
                Outcome::Accepted(None)
            );
            let mut context = evaluate(&mut alerts, 10);
            context.hidden_when_absent = item["hiddenWhenAbsent"].as_bool().unwrap();
            let ticket = service.request(Reason::User, Cadence::Manual, 10).unwrap();
            assert_eq!(
                service.accept(&ticket, Err(failure), context),
                Outcome::Accepted(None)
            );
            let expected = item["retainsReading"].as_bool().unwrap();
            let limits = &service.provider.limits;
            assert_eq!(limits.state == State::Stale, expected, "{}", item["name"]);
            assert_eq!(!limits.windows.is_empty(), expected);
            assert_eq!(
                limits.updated_at,
                expected.then(|| Timestamp::from_millisecond(1).unwrap())
            );
        }
    }
}

#[test]
fn manual_mode_suppresses_every_automatic_trigger() {
    let mut service = Service::new("codex", "acct", Profile::Mac).unwrap();
    for _ in 0..100 {
        for reason in [Reason::Timer, Reason::Wake, Reason::FileChanged] {
            assert!(service.request(reason, Cadence::Manual, 1).is_none());
        }
    }
    assert!(service.request(Reason::User, Cadence::Manual, 1).is_some());
    let ticket = service.request(Reason::User, Cadence::Manual, 2).unwrap();
    assert!(
        service
            .request(Reason::Timer, Cadence::Automatic, 3)
            .is_none()
    );
    service.cancel();
    assert!(!ticket.active());
}

#[test]
fn switched_accounts_ignore_late_results_and_do_not_share_backoff_or_recovery() {
    let mut service = Service::new("codex", "account-a", Profile::Mac).unwrap();
    let mut alerts = Alerts::default();
    assert_eq!(
        deliver(&mut service, &mut alerts, 1, Ok(reading("codex", 1, 100.))),
        Outcome::Accepted(Some(Alert::Threshold(100)))
    );
    arm(&service, &mut alerts, 0);
    deliver(&mut service, &mut alerts, 2, Err(Failure::RateLimited));
    assert!(
        service
            .request(Reason::Timer, Cadence::Automatic, 3)
            .is_none()
    );
    let pending = service
        .request(Reason::User, Cadence::Automatic, 3)
        .unwrap();
    let other = service.local_job.begin();
    let history = service.account_job.begin();
    service.invalidate("account-b", &mut alerts);
    assert_eq!(
        service.accept(
            &pending,
            Ok(reading("codex", 3, 10.)),
            evaluate(&mut alerts, 4)
        ),
        Outcome::Discarded
    );
    assert!(service.provider.limits.windows.is_empty());
    assert!(!other.active() && !history.active());
    assert!(
        service
            .request(Reason::Timer, Cadence::Automatic, 4)
            .is_some()
    );
    assert_eq!(
        deliver(&mut service, &mut alerts, 5, Ok(reading("codex", 5, 10.))),
        Outcome::Accepted(None)
    );
    service.invalidate("account-a", &mut alerts);
    assert_eq!(
        deliver(&mut service, &mut alerts, 6, Ok(reading("codex", 6, 10.))),
        Outcome::Accepted(None)
    );
    assert!(
        !serde_json::to_string(&alerts)
            .unwrap()
            .contains("account-a")
    );
}

#[test]
fn recovery_requires_same_fresh_success_and_is_one_shot() {
    let mut service = Service::new("codex", "scope", Profile::Mac).unwrap();
    let mut alerts = Alerts::default();
    deliver(
        &mut service,
        &mut alerts,
        10,
        Ok(reading("codex", 10, 100.)),
    );
    arm(&service, &mut alerts, 0);
    let mut partial = reading("codex", 11, 60.);
    partial.limits.state = State::Partial;
    for (ms, r) in [
        (11, Ok(partial)),
        (12, Err(Failure::Unavailable)),
        (400_000, Ok(reading("codex", 12, 5.))),
    ] {
        assert_eq!(
            deliver(&mut service, &mut alerts, ms, r),
            Outcome::Accepted(None)
        );
    }
    assert_eq!(
        deliver(
            &mut service,
            &mut alerts,
            400_001,
            Ok(reading("codex", 400_001, 50.))
        ),
        Outcome::Accepted(Some(Alert::Recovered))
    );
    assert_eq!(
        deliver(
            &mut service,
            &mut alerts,
            400_002,
            Ok(reading("codex", 400_002, 30.))
        ),
        Outcome::Accepted(None)
    );
}

#[test]
fn revoking_account_history_removes_memory_and_disqualifies_old_requests() {
    let mut s = Service::new("codex", "a", Profile::Mac).unwrap();
    let sample = AccountHistory {
        daily: Vec::new(),
        measured: Timestamp::UNIX_EPOCH,
        as_of: "2026-01-01".parse().unwrap(),
        today: 0,
        week: Default::default(),
        month: Default::default(),
        all: Default::default(),
    };
    s.set_account_consent(true);
    let first = s.account_job.begin();
    assert!(s.apply_account(&first, sample.clone()));
    let other = s.account_job.begin();
    s.set_account_consent(false);
    assert!(s.account.is_none());
    s.set_account_consent(true);
    assert!(!s.apply_account(&other, sample));
}

fn measured(
    service: &mut Service,
    alerts: &mut Alerts,
    ms: i64,
    owner: MeasuredAccount,
    value: Result<Provider, Failure>,
) -> Outcome {
    let job = service
        .request(Reason::User, Cadence::Manual, ms)
        .unwrap()
        .with_measured_account(owner);
    let mut context = evaluate(alerts, ms);
    context.thresholds = false;
    service.accept(&job, value, context)
}

fn owner(s: char) -> MeasuredAccount {
    MeasuredAccount::Verified(s.to_string().repeat(64))
}

fn two_limits(profile: Profile, id: &str, ms: i64, five: f64, week: f64) -> Provider {
    let mut row = reading(id, ms, five);
    let mut weekly = row.limits.windows[0].clone();
    if id == "claude" || profile == Profile::Windows {
        row.limits.windows[0].id = "primary".into();
        weekly.id = "secondary".into();
    } else {
        weekly.id = format!("codex|10080|{}", ms + 604_800_000);
    }
    weekly.duration_minutes = 10080;
    weekly.name = "Weekly".into();
    weekly.used_percent = Some(week);
    weekly.resets_at = Timestamp::from_millisecond(ms + 604_800_000).ok();
    row.limits.windows.push(weekly);
    row
}

#[test]
fn default_tool_owner_change_missing_identity_and_old_tickets_cannot_notify() {
    for profile in [Profile::Mac, Profile::Windows] {
        for id in ["codex", "claude"] {
            for changed in [
                owner('b'),
                MeasuredAccount::Unknown,
                MeasuredAccount::Unreported,
                MeasuredAccount::Verified(String::new()),
            ] {
                let mut alerts = Alerts::default();
                let mut service = Service::new(id, "monitor-default", profile).unwrap();
                let row = |at, used| Ok(two_limits(profile, id, at, used, 40.));
                measured(&mut service, &mut alerts, 10, owner('a'), row(10, 100.));
                arm(&service, &mut alerts, 0);
                let mut previous = service.request(Reason::User, Cadence::Manual, 11).unwrap();
                previous = previous.with_measured_account(owner('a'));
                let history = service.account_job.begin();
                let local = service.local_job.begin();
                assert_eq!(
                    measured(&mut service, &mut alerts, 20, changed, row(20, 10.)),
                    Outcome::Accepted(None)
                );
                assert!(local.active() && !history.active());
                assert!(alerts.cancel_action(&service).is_none());
                assert_eq!(
                    service.accept(&previous, row(21, 10.), evaluate(&mut alerts, 21)),
                    Outcome::Discarded
                );
                assert_eq!(
                    measured(&mut service, &mut alerts, 30, owner('a'), row(30, 10.)),
                    Outcome::Accepted(None)
                );
            }
        }
    }
}

#[test]
fn restart_retains_only_same_owner_and_window_no_raw_scope_in_ledger() {
    for profile in [Profile::Mac, Profile::Windows] {
        for id in ["codex", "claude"] {
            let mut service = Service::new(id, "monitor-default", profile).unwrap();
            let mut alerts = Alerts::default();
            let row = |ms, weekly| two_limits(profile, id, ms, 100., weekly);
            measured(&mut service, &mut alerts, 10, owner('a'), Ok(row(10, 100.)));
            arm(&service, &mut alerts, 1);
            let saved = serde_json::to_string(&alerts).unwrap();
            for raw in [
                "monitor-default",
                &"a".repeat(64),
                "Weekly",
                "primary",
                "secondary",
            ] {
                assert!(!saved.contains(raw));
            }
            for (next, expected) in [
                (owner('a'), Some(Alert::Recovered)),
                (owner('b'), None),
                (MeasuredAccount::Unknown, None),
            ] {
                let mut restored = Service::new(id, "monitor-default", profile).unwrap();
                let mut restored_alerts = serde_json::from_str(&saved).unwrap();
                let mut fresh = row(20, 20.);
                fresh.limits.windows.reverse();
                assert_eq!(
                    measured(&mut restored, &mut restored_alerts, 20, next, Ok(fresh)),
                    Outcome::Accepted(expected)
                );
                assert!(restored_alerts.cancel_action(&restored).is_none());
                assert_eq!(
                    measured(
                        &mut restored,
                        &mut restored_alerts,
                        30,
                        owner('a'),
                        Ok(row(30, 40.))
                    ),
                    Outcome::Accepted(None)
                );
            }
        }
    }
}

#[test]
fn secondary_recovery_survives_headline_changes_and_cancellation_is_independent() {
    for profile in [Profile::Mac, Profile::Windows] {
        let mut service = Service::new("codex", "monitor", profile).unwrap();
        let mut alerts = Alerts::default();
        let row = |at, five, week| Ok(two_limits(profile, "codex", at, five, week));
        measured(&mut service, &mut alerts, 1, owner('a'), row(1, 100., 100.));
        let old_arm = alerts.choices(
            &service,
            &service.provider,
            service.provider.limits.updated_at.unwrap(),
        )[1]
        .as_ref()
        .unwrap()
        .action
        .clone();
        arm(&service, &mut alerts, 0);
        arm(&service, &mut alerts, 1);
        assert_eq!(alerts.cancel_action(&service).unwrap().0, 2);
        measured(
            &mut service,
            &mut alerts,
            2,
            MeasuredAccount::Unreported,
            Err(Failure::Unavailable),
        );
        assert_eq!(service.provider.limits.state, State::Stale);
        let cancel = alerts.choices(
            &service,
            &service.provider,
            service.provider.limits.updated_at.unwrap(),
        )[0]
        .as_ref()
        .unwrap()
        .action
        .clone();
        assert!(alerts.change_recovery(
            &service,
            &service.provider,
            service.provider.limits.updated_at.unwrap(),
            &cancel
        ));
        assert!(!alerts.change_recovery(
            &service,
            &service.provider,
            service.provider.limits.updated_at.unwrap(),
            &cancel
        ));
        assert_eq!(alerts.cancel_action(&service).unwrap().0, 1);
        assert_eq!(
            measured(&mut service, &mut alerts, 3, owner('a'), row(3, 0., 100.)),
            Outcome::Accepted(None)
        );
        assert_eq!(
            measured(&mut service, &mut alerts, 4, owner('a'), row(4, 100., 10.)),
            Outcome::Accepted(Some(Alert::Recovered))
        );
        assert!(alerts.cancel_action(&service).is_none());
        measured(&mut service, &mut alerts, 5, owner('a'), row(5, 100., 100.));
        assert!(!alerts.change_recovery(
            &service,
            &service.provider,
            service.provider.limits.updated_at.unwrap(),
            &old_arm
        ));
    }
}

#[test]
fn unknown_identity_or_ambiguous_logical_limits_do_not_offer_recovery() {
    let mut alerts = Alerts::default();
    for id in ["codex", "claude", "copilot", "openai"] {
        let mut service = Service::new(id, "monitor", Profile::Mac).unwrap();
        let job = service.request(Reason::User, Cadence::Manual, 5).unwrap();
        assert_eq!(
            service.accept(&job, Ok(reading(id, 5, 100.)), evaluate(&mut alerts, 5)),
            Outcome::Accepted(Some(Alert::Threshold(100)))
        );
        assert!(
            alerts
                .choices(
                    &service,
                    &service.provider,
                    service.provider.limits.updated_at.unwrap()
                )
                .into_iter()
                .flatten()
                .next()
                .is_none()
        );
    }
    let mut service = Service::new("codex", "duplicate", Profile::Mac).unwrap();
    let mut row = reading("codex", 10, 100.);
    row.limits
        .windows
        .push(reading("codex", 11, 5.).limits.windows[0].clone());
    measured(&mut service, &mut alerts, 10, owner('a'), Ok(row));
    assert!(
        alerts
            .choices(
                &service,
                &service.provider,
                service.provider.limits.updated_at.unwrap()
            )
            .into_iter()
            .flatten()
            .next()
            .is_none()
    );
}

#[test]
fn changed_identity_does_not_retain_previous_limit_on_a_quota_error() {
    let mut service = Service::new("codex", "monitor", Profile::Mac).unwrap();
    let mut alerts = Alerts::default();
    measured(
        &mut service,
        &mut alerts,
        10,
        owner('a'),
        Ok(reading("codex", 10, 100.)),
    );
    arm(&service, &mut alerts, 0);
    measured(
        &mut service,
        &mut alerts,
        15,
        owner('b'),
        Err(Failure::Unavailable),
    );
    assert!(service.provider.limits.windows.is_empty());
    assert!(alerts.cancel_action(&service).is_none());
    assert!(service.permits_history(&"b".repeat(64)));
    assert!(!service.permits_history(&"a".repeat(64)));
}

#[test]
fn windows_readable_at_reset_does_not_mean_fresh_enough_for_recovery() {
    let mut service = Service::new("codex", "monitor", Profile::Windows).unwrap();
    let mut alerts = Alerts::default();
    let at = |ms| Timestamp::from_millisecond(ms).unwrap();
    let row = |ms, used, reset| {
        let mut row = reading("codex", ms, used);
        row.limits.windows[0].resets_at = Some(at(reset));
        Ok(row)
    };
    measured(&mut service, &mut alerts, 1, owner('a'), row(1, 100., 100));
    let arm_key = alerts.choices(&service, &service.provider, at(1))[0]
        .as_ref()
        .unwrap()
        .action
        .clone();
    assert!(!alerts.change_recovery(&service, &service.provider, at(100), &arm_key));
    arm(&service, &mut alerts, 0);
    assert_eq!(
        measured(
            &mut service,
            &mut alerts,
            100,
            owner('a'),
            row(50, 10., 100)
        ),
        Outcome::Accepted(None)
    );
    assert_eq!(service.provider.limits.state, State::Ready);
    assert!(alerts.cancel_action(&service).is_some());
    assert_eq!(
        measured(
            &mut service,
            &mut alerts,
            101,
            owner('a'),
            row(101, 20., 200)
        ),
        Outcome::Accepted(Some(Alert::Recovered))
    );
}

#[test]
fn remote_quota_recovery_requires_stable_owners_and_identifiable_limits() {
    for profile in [Profile::Mac, Profile::Windows] {
        for (id, key) in [
            ("zed", "edit-predictions"),
            ("ibmbob", "team-1"),
            ("litellm", "personal"),
            ("litellm", "team"),
            ("notion", "rolling"),
        ] {
            for (second, expected) in [
                (owner('a'), Some(Alert::Recovered)),
                (owner('b'), None),
                (MeasuredAccount::Unreported, None),
            ] {
                let mut s = Service::new(id, "service", profile).unwrap();
                let mut alerts = Alerts::default();
                let sample = |ms, used, days: i64| {
                    let mut row = reading(id, ms, used);
                    let window = &mut row.limits.windows[0];
                    window.id = key.to_string();
                    window.duration_minutes = if id == "zed" { days * 1440 } else { 300 };
                    Ok(row)
                };
                measured(&mut s, &mut alerts, 10, owner('a'), sample(10, 100., 31));
                arm(&s, &mut alerts, 0);
                assert_eq!(
                    measured(&mut s, &mut alerts, 20, second, sample(20, 50., 28)),
                    Outcome::Accepted(expected),
                    "{id} {key}"
                );
                assert!(alerts.cancel_action(&s).is_none());
            }
        }
        let mut service = Service::new("litellm", "service", profile).unwrap();
        let mut alerts = Alerts::default();
        let mut row = reading("litellm", 10, 100.);
        row.limits.windows[0].id = "key".into();
        measured(&mut service, &mut alerts, 10, owner('a'), Ok(row));
        let choices = alerts.choices(
            &service,
            &service.provider,
            Timestamp::from_millisecond(10).unwrap(),
        );
        assert!(choices.iter().all(Option::is_none));
    }
}

#[test]
fn coverage_follows_only_the_accepted_local_history() {
    use coderim_runtime::history::LocalCoverage;
    let mut service = Service::new("codex", "local", Profile::Mac).unwrap();
    let now = Timestamp::from_millisecond(12_345).unwrap();
    let earlier = Timestamp::from_millisecond(12_344).unwrap();
    let history = |id, at| {
        let mut row = Provider::new(id, true).unwrap();
        row.history = Some(coderim_contracts::History {
            updated_at: at,
            state: State::Partial,
            ..Default::default()
        });
        row
    };
    let expected = Some(LocalCoverage {
        periods: [false, true, true, true],
        week: Some([false, true, false, false, false, true, false]),
    });
    let other = Some(LocalCoverage {
        periods: [true; 4],
        week: Some([true; 7]),
    });
    let old = service.local_job.begin();
    let current = service.local_job.begin();
    assert!(!service.apply_local_with_coverage(&current, history("claude", now), other));
    assert!(service.apply_local_with_coverage(&current, history("codex", now), expected));
    assert!(!service.apply_local_with_coverage(&old, history("codex", earlier), other));
    assert_eq!(service.coverage_at(now), expected);
    assert_eq!(service.coverage_at(earlier), None);

    let replacement = service.local_job.begin();
    assert!(service.apply_local(&replacement, history("codex", now)));
    assert_eq!(service.coverage_at(now), None);
    let current = service.local_job.begin();
    assert!(service.apply_local_with_coverage(&current, history("codex", now), expected));
    service.invalidate_local();
    assert_eq!(service.coverage_at(now), None);
}
