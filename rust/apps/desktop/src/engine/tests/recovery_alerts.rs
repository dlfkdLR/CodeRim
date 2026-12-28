//! Offline desktop scenarios. All profile identities and readings are synthetic.
use super::*;
use coderim_providers::MeasuredAccount;
use coderim_runtime::refresh::AccountHistory;

fn quota(id: &str, at: i64, five: f64, week: f64) -> Provider {
    let mut row = Provider::new(id, true).unwrap();
    row.limits.state = State::Ready;
    row.limits.updated_at = Timestamp::from_millisecond(at).ok();
    for (key, name, used, duration, remaining) in [
        ("primary", "Private short", five, 300, 180),
        ("secondary", "Private weekly", week, 10080, 3600),
    ] {
        row.limits.windows.push(Window {
            id: key.into(),
            name: name.into(),
            duration_minutes: duration,
            used_percent: Some(used),
            resets_at: Timestamp::from_millisecond(at + remaining * 60_000).ok(),
            ..Window::default()
        });
    }
    row
}
fn owner(id: char) -> MeasuredAccount {
    MeasuredAccount::Verified(id.to_string().repeat(64))
}
fn send(
    app: &mut App,
    id: &str,
    owner: MeasuredAccount,
    value: std::result::Result<Provider, Failure>,
) {
    let ticket = app
        .services
        .get_mut(id)
        .unwrap()
        .request(Reason::User, Cadence::Manual, 0)
        .unwrap()
        .with_measured_account(owner);
    app.complete(Completed::Limit(id.into(), ticket, Box::new(value)))
        .unwrap();
}
fn toggle(app: &App, label: &str, state: &str) -> Action {
    let row = app
        .render()
        .rows
        .into_iter()
        .find(|r| r.title == format!("Notify once when available · {label}"))
        .unwrap();
    assert_eq!(row.detail, state);
    row.action.unwrap()
}

#[test]
fn external_switch_retains_device_history_but_rejects_prior_recovery_and_account_jobs() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        let local = app.services["codex"].provider.local_usage.clone();
        let ts = Timestamp::now();
        let now = ts.as_millisecond() + 100;
        let row = |delta, used| Ok(quota("codex", now + delta, used, 25.));
        send(&mut app, "codex", owner('a'), row(0, 100.));
        app.dispatch(toggle(&app, "Private short", "Off")).unwrap();
        command(&mut app, "history-consent");
        let date = ts.to_zoned(app.zone.clone()).date();
        let data = AccountHistory {
            daily: vec![(date, 771)],
            measured: ts,
            as_of: date,
            today: 771,
            week: 771,
            month: 771,
            all: 999_999,
        };
        let first = app.services.get_mut("codex").unwrap().account_job.begin();
        app.complete(Completed::History(
            first,
            Ok((data.clone(), "a".repeat(64))),
        ))
        .unwrap();
        assert_eq!(app.services["codex"].account.as_ref().unwrap().all, 999_999);
        let old = app.services.get_mut("codex").unwrap().account_job.begin();
        app.profile_retry = Some(Instant::now() + Duration::from_secs(900));
        send(&mut app, "codex", owner('b'), row(1, 10.));
        assert!(app.profile_retry.is_none());
        assert!(!old.active());
        app.complete(Completed::History(old, Ok((data.clone(), "a".repeat(64)))))
            .unwrap();
        let late = app.services.get_mut("codex").unwrap().account_job.begin();
        app.complete(Completed::History(late, Ok((data, "a".repeat(64)))))
            .unwrap();
        assert!(app.services["codex"].account.is_none());
        assert_eq!(app.services["codex"].provider.local_usage, local);
        assert!(app.alerts.cancel_action(&app.services["codex"]).is_none());
        assert!(app.render().notification.is_none());
        send(&mut app, "codex", owner('a'), row(2, 10.));
        assert!(app.render().notification.is_none());
        for path in [paths.snapshot, paths.root.join("notifications.json")] {
            let text = fs::read_to_string(path).unwrap();
            assert!(!text.contains(&"a".repeat(64)) && !text.contains(&"b".repeat(64)));
        }
        assert!(app.stop());
    }
}

#[test]
fn per_limit_selection_and_stale_or_hidden_cancellation_work_for_both_profiles() {
    for profile in [Profile::Mac, Profile::Windows] {
        for id in ["codex", "claude"] {
            let dir = tempfile::tempdir().unwrap();
            let mut app = build(paths(&dir, profile), Arc::default());
            app.dispatch(Action::Connect(id.into())).unwrap();
            pump(&mut app);
            let now = Timestamp::now().as_millisecond() + 100;
            let row = |offset, week| Ok(quota(id, now + offset, 100., week));
            send(&mut app, id, owner('a'), row(0, 100.));
            let request = toggle(&app, "Private weekly", "Off");
            app.dispatch(request.clone()).unwrap();
            send(
                &mut app,
                id,
                MeasuredAccount::Unreported,
                Err(Failure::Unavailable),
            );
            assert_eq!(app.services[id].provider.limits.state, State::Stale);
            app.dispatch(toggle(&app, "Private weekly", "On")).unwrap();
            app.dispatch(request.clone()).unwrap();
            send(&mut app, id, owner('a'), row(1, 20.));
            assert!(app.render().notification.is_none());
            send(&mut app, id, owner('a'), row(2, 100.));
            app.dispatch(request).unwrap();
            app.dispatch(toggle(&app, "Private weekly", "Off")).unwrap();
            command(&mut app, "extra");
            let clear = app
                .render()
                .rows
                .into_iter()
                .find(|r| r.title == "Cancel all recovery alerts")
                .unwrap();
            app.dispatch(clear.action.unwrap()).unwrap();
            assert!(app.alerts.cancel_action(&app.services[id]).is_none());
            command(&mut app, "extra");
            app.dispatch(toggle(&app, "Private weekly", "Off")).unwrap();
            app.dispatch(Action::SetPrivacy(true)).unwrap();
            assert!(!rendered(&app).contains("Private weekly"));
            toggle(&app, "Limit 2", "On");
            send(&mut app, id, owner('a'), row(3, 20.));
            let notice = app.render().notification.unwrap();
            assert_eq!(notice.body, "Limit 2 · Quota is available again.");
            send(&mut app, id, owner('a'), row(4, 10.));
            assert_eq!(app.render().notification.unwrap().serial, notice.serial);
            assert!(app.alerts.cancel_action(&app.services[id]).is_none());
            assert!(app.stop());
        }
    }
}

#[test]
fn unconfirmed_identity_disables_recovery_and_zero_points_is_neutral() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = build(paths(&dir, profile), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        if !app.prefs.pace {
            command(&mut app, "pace");
        }
        for (used, ko, message) in [
            (40., false, "0%p on pace"),
            (40.4, true, "0%p 균등 사용"),
            (39.6, false, "0%p on pace"),
        ] {
            app.prefs.ko = ko;
            let row = quota("codex", Timestamp::now().as_millisecond() + 1, used, 100.);
            send(&mut app, "codex", MeasuredAccount::Unknown, Ok(row));
            let rows = app.render().rows;
            assert!(rows.iter().any(|r| r.detail.ends_with(message)));
            assert!(rows.iter().all(
                |r| !matches!(&r.action,Some(Action::Command(cmd)) if cmd.starts_with("recover/"))
            ));
        }
        assert!(rendered(&app).contains("require a verified account and an identifiable limit"));
        assert!(app.stop());
    }
}

/// The only adapter exercised here reads its generated helper response.
/// Passing the synthetic scope prevents fallback to any installed profile.
#[derive(Default)]
struct HelperAccount(Mutex<String>);
impl Vault for HelperAccount {
    fn config(
        &self,
        id: &str,
        _: &coderim_runtime::settings::Monitor,
    ) -> std::result::Result<BTreeMap<String, String>, VaultError> {
        assert_eq!(id, "claude");
        Ok(BTreeMap::from([(
            "account_scope".into(),
            self.0.lock().unwrap().clone(),
        )]))
    }
    fn load(&self, _: &str, _: &str) -> std::result::Result<String, VaultError> {
        panic!("unexpected read")
    }
    fn store(&self, _: &str, _: &str, _: &str) -> std::result::Result<(), VaultError> {
        panic!("unexpected write")
    }
    fn remove(&self, _: &str, _: &str) -> std::result::Result<(), VaultError> {
        panic!("unexpected removal")
    }
}

#[test]
fn default_claude_helper_owner_reaches_the_desktop_through_real_worker() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = build(paths(&dir, profile), Arc::default());
        let account = Arc::new(HelperAccount::default());
        app.vault = account.clone();
        app.fetch = |request| {
            assert_eq!(request.id, "claude");
            assert!(
                request
                    .config
                    .get("account_scope")
                    .is_some_and(|s| s == "A".repeat(64).as_str() || s == "B".repeat(64).as_str())
            );
            providers::fetch(request)
        };
        let now = Timestamp::now();
        for (id, used, offset) in [("A", 100., -2), ("B", 10., -1)] {
            let scope = id.repeat(64);
            *account.0.lock().unwrap() = scope.clone();
            let at = Timestamp::from_second(now.as_second() + offset).unwrap();
            let (path, data) = match profile {
                Profile::Mac => (
                    "Claude/ClaudeLimits.json",
                    serde_json::json!({"accountScope":scope,"fetchedAt":at.as_second(),"fiveHour":{"usedPercentage":used}}),
                ),
                Profile::Windows => (
                    "claude-limits.json",
                    serde_json::json!({"accountScope":scope,"updatedAt":at.to_string(),"rate_limits":{"five_hour":{"used_percentage":used}}}),
                ),
            };
            let file = app.paths.root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, data.to_string()).unwrap();
            if id == "A" {
                app.dispatch(Action::Connect("claude".into())).unwrap();
            } else {
                app.dispatch(Action::Refresh).unwrap();
            }
            pump(&mut app);
            assert!(app.services["claude"].permits_history(&scope));
            assert_eq!(
                app.services["claude"].provider.limits.windows[0].used_percent,
                Some(used)
            );
            if id == "A" {
                app.dispatch(toggle(&app, "5 hours", "Off")).unwrap();
            }
        }
        assert!(app.render().notification.is_none());
        assert!(app.alerts.cancel_action(&app.services["claude"]).is_none());
        assert!(app.stop());
    }
}

#[test]
fn simultaneous_recoveries_are_counted_once_and_an_unsaved_request_never_arms() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = build(paths(&dir, profile), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        let now = Timestamp::now().as_millisecond() + 100;
        send(
            &mut app,
            "codex",
            owner('a'),
            Ok(quota("codex", now, 100., 100.)),
        );
        let arm = toggle(&app, "Private weekly", "Off");
        let ledger = app.paths.root.join("notifications.json");
        let backup = app.paths.root.join("saved");
        fs::rename(&ledger, &backup).unwrap();
        fs::create_dir(&ledger).unwrap();
        assert!(app.dispatch(arm.clone()).is_err());
        assert!(app.alerts.cancel_action(&app.services["codex"]).is_none());
        fs::remove_dir(&ledger).unwrap();
        fs::rename(&backup, &ledger).unwrap();
        app.dispatch(arm).unwrap();
        app.dispatch(toggle(&app, "Private short", "Off")).unwrap();
        send(
            &mut app,
            "codex",
            owner('a'),
            Ok(quota("codex", now + 1, 10., 20.)),
        );
        let notice = app.render().notification.unwrap();
        assert_eq!(
            notice.body,
            "Quota is available again for 2 selected limits."
        );
        send(
            &mut app,
            "codex",
            owner('a'),
            Ok(quota("codex", now + 2, 8., 10.)),
        );
        assert_eq!(app.render().notification.unwrap().serial, notice.serial);
        assert!(app.alerts.cancel_action(&app.services["codex"]).is_none());
        assert!(app.stop());
    }
}

mod thresholds;
