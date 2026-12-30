//! These tests never spawn an installed CLI or read a real user home.
use super::*;
use providers::Identity;
mod first_use;
mod races;

fn local_probe(request: &providers::Request) -> std::result::Result<Identity, Failure> {
    assert_eq!(request.profile, Profile::Mac);
    assert!(!request.allow_paid && !request.require_codex_account_id);
    assert_eq!(request.config.len(), 1);
    let key = if request.id == "codex" {
        "codex_home"
    } else {
        "claude_profile"
    };
    assert!(PathBuf::from(&request.config[key]).starts_with(request.data_root.parent().unwrap()));
    probe_fixture(request)
}

fn new(paths: Paths, vault: Arc<Memory>) -> App {
    let mut app = App::open(paths, mpsc::channel().0, Some(vault), |_| {
        panic!("Local discovery must never enable a quota request")
    })
    .unwrap();
    app.prefs.ko = false;
    app.prefs.save(&app.paths.root).unwrap();
    app.probe = local_probe;
    app.local_profiles.lookup = Some(|r| local_probe(r).map(providers::LocalSignIn::Account));
    app
}

fn fixture(path: &std::path::Path, label: &str) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("identity.mock"), label).unwrap();
}

#[test]
fn first_launch_finds_profiles_without_saving_or_exporting_their_names() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let vault = Arc::new(Memory::default());
    fixture(&p.codex, "a@example.invalid");
    fixture(&p.claude, "b@example.invalid");
    input(&p);
    let mut app = new(p.clone(), vault.clone());
    app.start();
    assert!(app.local_profiles.checking("codex"));
    assert!(app.local_profiles.checking("claude"));
    assert!(rendered(&app).contains("Checking this Mac"));
    pump(&mut app);
    assert_eq!(app.section, Section::General);
    assert_eq!(app.prefs.ordered, ["codex", "claude"]);
    assert_eq!(app.source, Source::Codex);
    assert!(app.stats["codex"].events > 0);
    for (id, label) in [
        ("codex", "a@example.invalid"),
        ("claude", "b@example.invalid"),
    ] {
        assert!(app.prefs.collects(id));
        assert!(!app.prefs.allows_limits(id));
        let monitor = &app.prefs.monitors[id];
        assert!(
            !monitor.paused
                && !monitor.account_history
                && monitor.accounts.is_empty()
                && monitor.selected.is_none()
                && monitor.fields.is_empty()
        );
        let manage = Action::OpenAccounts(id.into());
        assert!(
            app.render()
                .rows
                .iter()
                .any(|r| r.action.as_ref() == Some(&manage) && r.detail.contains(label))
        );
        app.dispatch(manage).unwrap();
        let panel = app.render().accounts.unwrap();
        let local = panel.local.as_ref().unwrap();
        assert!(local.verified);
        assert_eq!(local.profile.title, label);
        assert_eq!(local.profile.detail, "Private Team");
        assert!(!format!("{panel:?}").contains(label));
        assert!(
            panel.rows.iter().all(|r| r.action.is_some()),
            "A first-run account card must not repeat sign-in or monitoring notes"
        );
        command(&mut app, "account-close");
    }
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    pump(&mut app);
    assert!(app.render().usage.unwrap().tabs[0].selected);
    for file in [p.root.join("preferences.json"), p.snapshot.clone()] {
        let text = fs::read_to_string(file).unwrap();
        assert!(!text.contains("example.invalid") && !text.contains("Private Team"));
    }
    assert!(vault.0.lock().unwrap().is_empty());
    assert!(app.stop());
}

#[test]
fn external_login_changes_and_sign_out_replace_the_live_row_without_pinning() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let vault = Arc::new(Memory::default());
    fixture(&p.codex, "a@example.invalid");
    let mut app = new(p.clone(), vault.clone());
    app.start();
    pump(&mut app);
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    let prefs = app.prefs.clone();
    fixture(&p.codex, "b@example.invalid");
    command(&mut app, "account-detect");
    assert!(app.local_profiles.checking("codex"));
    pump(&mut app);
    let view = rendered(&app);
    assert!(!view.contains("a@example.invalid") && view.contains("b@example.invalid"));
    fs::remove_file(p.codex.join("identity.mock")).unwrap();
    command(&mut app, "account-detect");
    pump(&mut app);
    let language = app.prefs.ko;
    for (ko, expected) in [
        (false, "Usage collection is on for this Mac."),
        (true, "이 Mac의 사용 기록 수집이 켜져 있습니다."),
    ] {
        app.prefs.ko = ko;
        let local = app.render().accounts.unwrap().local.unwrap();
        assert!(!local.verified);
        assert_eq!(local.profile.detail, expected);
    }
    app.prefs.ko = language;
    assert!(!rendered(&app).contains("example.invalid"));
    assert!(!visible(&app, "account-save"));
    assert_eq!(app.prefs, prefs);
    assert!(vault.0.lock().unwrap().is_empty());
    assert!(app.stop());
}

#[test]
fn empty_roots_are_ignored_and_a_later_archived_log_needs_no_login() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    fs::create_dir_all(p.codex.join("sessions")).unwrap();
    fs::write(p.codex.join("sessions/empty.jsonl"), b"").unwrap();
    fs::write(p.codex.join("sessions/notes.txt"), b"test").unwrap();
    fs::create_dir_all(&p.claude).unwrap();
    #[cfg(unix)]
    {
        let outside = dir.path().join("unrelated");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("session.jsonl"), b"{}").unwrap();
        std::os::unix::fs::symlink(&outside, p.claude.join("projects")).unwrap();
        std::os::unix::fs::symlink(
            outside.join("session.jsonl"),
            p.codex.join("sessions/link.jsonl"),
        )
        .unwrap();
    }
    let mut app = new(p.clone(), Arc::default());
    app.start();
    pump(&mut app);
    assert!(app.services.is_empty());
    assert!(
        app.render()
            .rows
            .iter()
            .any(|r| r.action == Some(Action::Command("detect-local".into())))
    );
    let archive = p.codex.join("archived_sessions/2026/12/30");
    fs::create_dir_all(&archive).unwrap();
    fs::rename(input(&p), archive.join("sample.jsonl")).unwrap();
    command(&mut app, "detect-local");
    pump(&mut app);
    assert_eq!(app.prefs.ordered, ["codex"]);
    assert!(!app.prefs.allows_limits("codex"));
    assert!(app.local_profiles.identity("codex").is_none());
    assert!(app.stats["codex"].events > 0);
    assert!(app.stop());
}

#[test]
fn disconnect_and_disabling_both_sources_discard_pending_discovery_even_after_restart() {
    for disconnect in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        fixture(&p.codex, "a@example.invalid");
        let mut app = new(p.clone(), Arc::default());
        app.start();
        pump(&mut app);
        app.dispatch(Action::SelectProvider("codex".into()))
            .unwrap();
        app.discover_profile(Source::Codex, Duration::ZERO);
        let pending = loop {
            let result = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
            if matches!(&result, Completed::Detected(_)) {
                break result;
            }
            app.complete(result).unwrap();
        };
        if disconnect {
            app.dispatch(Action::Disconnect("codex".into())).unwrap();
        } else {
            command(&mut app, "pause/codex");
        }
        app.complete(pending).unwrap();
        assert!(app.local_profiles.identity("codex").is_none());
        assert!(app.stop());
        drop(app);
        let mut reopened = new(p, Arc::default());
        reopened.start();
        pump(&mut reopened);
        assert_eq!(reopened.services.contains_key("codex"), !disconnect);
        assert!(reopened.local_profiles.identity("codex").is_none());
        assert!(!reopened.local_profiles.checking("codex"));
        assert!(reopened.stop());
    }
}

fn account_button(app: &App, cmd: &str) -> Option<Action> {
    app.render()
        .accounts
        .unwrap()
        .rows
        .into_iter()
        .filter_map(|row| row.action)
        .find(|action| {
            matches!(action,Action::Command(key) if key == cmd
            || (cmd=="account-save" && key.starts_with("account-save/")))
        })
}

fn visible(app: &App, cmd: &str) -> bool {
    account_button(app, cmd).is_some()
}

fn save_current(app: &mut App) {
    let action = account_button(app, "account-save").unwrap();
    app.dispatch(action).unwrap();
}

#[test]
fn queued_refresh_never_dismisses_forget_or_open_cli_review() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    fixture(&p.codex, "a@example.invalid");
    let mut app = new(p, Arc::default());
    app.start();
    pump(&mut app);
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    save_current(&mut app);
    pump(&mut app);
    let key = app.prefs.monitors["codex"].accounts[0].clone();
    for prefix in ["account-launch", "account-remove"] {
        let scope = app.notch_scope("codex").unwrap();
        command(&mut app, &format!("{prefix}/{key}"));
        assert!(app.pending.is_some());
        let first = app.render().accounts.unwrap();
        assert!(
            first.reviewing
                && first
                    .rows
                    .iter()
                    .any(|row| row.action == Some(Action::Command("confirm".into())))
        );
        for action in [
            Action::Refresh,
            Action::Command(format!("ring-refresh/codex/{scope}")),
            Action::Command("usage-refresh/codex".into()),
            Action::Command("detect-local".into()),
        ] {
            app.dispatch(action).unwrap();
            let frame = app.render();
            assert!(app.pending.is_some());
            assert!(frame.accounts.as_ref() == Some(&first));
            assert!(frame.rings.iter().all(|ring| ring.card.refresh.is_none()));
            assert!(!app.services["codex"].local_job.busy());
        }
        command(&mut app, "account-cancel");
        assert!(app.pending.is_none() && !app.render().accounts.unwrap().reviewing);
        assert_eq!(app.prefs.monitors["codex"].accounts.len(), 1);
    }
    assert!(app.stop());
}

#[test]
fn saving_a_detected_login_is_explicit_and_forgetting_it_preserves_the_live_login() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let vault = Arc::new(Memory::default());
    fixture(&p.codex, "a@example.invalid");
    let mut app = new(p.clone(), vault.clone());
    app.start();
    pump(&mut app);
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    assert!(visible(&app, "account-save"));
    assert!(vault.0.lock().unwrap().is_empty());
    save_current(&mut app);
    pump(&mut app);
    let monitor = &app.prefs.monitors["codex"];
    assert_eq!(monitor.accounts.len(), 1);
    let key = monitor.accounts[0].clone();
    assert!(monitor.selected.is_none() && !app.prefs.allows_limits("codex"));
    assert!(!visible(&app, "account-save"));
    assert!(
        app.render()
            .accounts
            .unwrap()
            .local
            .unwrap()
            .profile
            .detail
            .contains("Saved")
    );
    assert!(visible(&app, &format!("account-more/{key}")));
    assert!(!visible(&app, &format!("account-switch/{key}")));
    for prefix in ["account-monitor", "account-remove", "account-launch"] {
        assert!(!visible(&app, &format!("{prefix}/{key}")));
    }
    command(&mut app, &format!("account-more/{key}"));
    assert!(!visible(&app, &format!("account-switch/{key}")));
    for prefix in ["account-monitor", "account-remove", "account-launch"] {
        assert!(visible(&app, &format!("{prefix}/{key}")));
    }
    command(&mut app, &format!("account-remove/{key}"));
    assert!(app.pending.is_some());
    let review = app.render().accounts.unwrap();
    assert!(review.reviewing && review.local.is_none());
    assert!(
        review
            .rows
            .iter()
            .any(|r| r.detail == "a@example.invalid · Private Team")
    );
    assert!(review.rows.iter().any(
        |r| r.title == "Forget profile" && r.action == Some(Action::Command("confirm".into()))
    ));
    command(&mut app, "confirm");
    pump(&mut app);
    assert!(app.prefs.monitors["codex"].accounts.is_empty());
    assert!(vault.0.lock().unwrap().is_empty());
    assert!(visible(&app, "account-save"));
    assert_eq!(
        app.render().accounts.unwrap().local.unwrap().profile.title,
        "a@example.invalid"
    );
    assert_eq!(
        fs::read_to_string(p.codex.join("identity.mock")).unwrap(),
        "a@example.invalid"
    );
    assert!(app.stop());
}

#[test]
fn discovery_does_not_extend_device_sharing_or_run_on_other_platforms() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, profile);
        fixture(&p.codex, "a@example.invalid");
        let mut app = build(p.clone(), Arc::default());
        app.local_profiles.lookup = Some(|r| local_probe(r).map(providers::LocalSignIn::Account));
        app.probe = local_probe;
        app.prefs.mobile_paired = true;
        app.prefs.save(&p.root).unwrap();
        app.dispatch(Action::OpenSection(Section::General)).unwrap();
        app.discover_local(Duration::ZERO);
        pump(&mut app);
        assert!(app.services.is_empty() && app.prefs.monitors.is_empty());
        assert_eq!(
            app.local_profiles.available("codex"),
            profile == Profile::Mac
        );
        if profile == Profile::Mac {
            assert!(rendered(&app).contains("Detected on this Mac"));
        }
        app.prefs.mobile_paired = false;
        app.prefs.save(&p.root).unwrap();
        assert!(app.stop());
    }
}

#[test]
fn pin_cannot_follow_an_unreviewed_default_account_change() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let vault = Arc::new(Memory::default());
    fixture(&p.codex, "a@example.invalid");
    let mut app = new(p.clone(), vault.clone());
    app.start();
    pump(&mut app);
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    assert!(visible(&app, "account-save"));
    fixture(&p.codex, "b@example.invalid");
    save_current(&mut app);
    pump(&mut app);
    assert!(vault.0.lock().unwrap().is_empty());
    assert!(app.prefs.monitors["codex"].accounts.is_empty());
    assert_eq!(
        app.render().accounts.unwrap().local.unwrap().profile.title,
        "b@example.invalid"
    );
    assert!(visible(&app, "account-save"));
    save_current(&mut app);
    pump(&mut app);
    assert_eq!(app.prefs.monitors["codex"].accounts.len(), 1);
    assert!(app.stop());
}

#[test]
fn claude_respects_an_explicit_config_root_even_when_named_like_the_default() {
    for explicit in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut p = paths(&dir, Profile::Mac);
        p.claude = p.home.join(".claude");
        p.claude_override = explicit;
        let metadata = |label: &str| {
            serde_json::json!({"oauthAccount":{
                "accountUuid":label, "organizationUuid":"test", "emailAddress":label
            }})
            .to_string()
        };
        fs::write(p.home.join(".claude.json"), metadata("a@example.invalid")).unwrap();
        if explicit {
            fs::create_dir_all(&p.claude).unwrap();
            fs::write(p.claude.join(".claude.json"), metadata("b@example.invalid")).unwrap();
        }
        let mut app = new(p.clone(), Arc::default());
        app.probe = providers::identity;
        app.local_profiles.lookup = Some(providers::local_sign_in);
        app.start();
        pump(&mut app);
        let expected = if explicit {
            "b@example.invalid"
        } else {
            "a@example.invalid"
        };
        assert_eq!(app.prefs.ordered, ["claude"]);
        assert_eq!(
            app.local_profiles.identity("claude").unwrap().label,
            expected
        );
        app.dispatch(Action::OpenAccounts("claude".into())).unwrap();
        assert_eq!(visible(&app, "account-save"), explicit);
        assert_eq!(p.claude.exists(), explicit);
        assert!(app.stop());
    }
}

#[test]
fn manual_refresh_includes_a_new_local_profile_even_during_startup() {
    for previously_started in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        let mut app = new(p.clone(), Arc::default());
        app.prefs.cadence = Cadence::Manual;
        app.prefs.save(&p.root).unwrap();
        if previously_started {
            app.start();
            pump(&mut app);
            assert!(app.services.is_empty());
        }
        input(&p);
        if !previously_started {
            app.start();
            assert!(app.local_profiles.checking("codex"));
        }
        app.dispatch(Action::Refresh).unwrap();
        pump(&mut app);
        assert_eq!(app.prefs.ordered, ["codex"]);
        assert!(!app.prefs.allows_limits("codex"));
        assert!(app.stats["codex"].events > 0);
        assert_eq!(app.prefs.cadence, Cadence::Manual);
        assert!(app.stop());
    }
}

#[test]
fn manual_mode_does_not_read_logs_until_asked_and_local_refresh_reads_the_new_login() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let mut app = new(p.clone(), Arc::default());
    input(&p);
    fixture(&p.codex, "a@example.invalid");
    app.prefs.cadence = Cadence::Manual;
    app.prefs.save(&p.root).unwrap();
    app.start();
    pump(&mut app);
    assert_eq!(
        app.local_profiles.identity("codex").unwrap().label,
        "a@example.invalid"
    );
    assert!(app.stats.is_empty() && !p.db(Source::Codex).exists());
    fixture(&p.codex, "b@example.invalid");
    app.refresh("codex", Reason::User);
    pump(&mut app);
    assert_eq!(
        app.local_profiles.identity("codex").unwrap().label,
        "b@example.invalid"
    );
    assert!(app.stats["codex"].events > 0);
    assert!(app.stop());
}

fn default_ticket(app: &mut App, account: &str) -> Ticket {
    app.services
        .get_mut("codex")
        .unwrap()
        .request(
            Reason::User,
            Cadence::Manual,
            Timestamp::now().as_millisecond(),
        )
        .unwrap()
        .with_measured_account(providers::MeasuredAccount::Verified(account.repeat(64)))
}

fn measurement(ticket: Ticket, account: &str) -> Completed {
    let row = recovery_alerts::quota("codex", Timestamp::now().as_millisecond(), 46., 19.);
    Completed::Limit(
        "codex".into(),
        ticket,
        Box::new(Ok(row)),
        Some(Identity {
            scope: account.repeat(64),
            workspace: "Private Team".into(),
            label: format!("{account}@example.invalid"),
        }),
    )
}

#[test]
fn default_measurements_update_the_live_row_without_a_second_probe_or_stale_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let vault = Arc::new(Memory::default());
    let mut app = new(p.clone(), vault.clone());
    fixture(&p.codex, "a@example.invalid");
    app.start();
    pump(&mut app);
    app.prefs.limits_disabled.clear();
    app.prefs.save(&p.root).unwrap();
    app.local_profiles.lookup = Some(|_| panic!("verified previews need no extra CLI"));
    let stale = default_ticket(&mut app, "a");
    let fresh = default_ticket(&mut app, "b");
    app.discover_profile(Source::Codex, Duration::ZERO);
    assert!(app.checking_login("codex"));
    assert!(!app.local_profiles.checking("codex"));
    app.complete(measurement(fresh, "b")).unwrap();
    app.complete(measurement(stale, "a")).unwrap();
    assert!(!app.checking_login("codex"));
    assert_eq!(
        app.local_profiles.identity("codex").unwrap().label,
        "b@example.invalid"
    );
    assert_eq!(app.services["codex"].provider.limits.state, State::Ready);
    assert!(vault.0.lock().unwrap().is_empty());
    for path in [p.root.join("preferences.json"), p.snapshot.clone()] {
        let contents = fs::read_to_string(path).unwrap();
        assert!(!contents.contains("example.invalid") && !contents.contains("Private Team"));
    }
    assert!(app.stop());
}

#[test]
fn standalone_discovery_retires_a_previous_accounts_limits_and_history_only() {
    use coderim_runtime::refresh::AccountHistory;
    for sign_out in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        let mut app = new(p.clone(), Arc::default());
        input(&p);
        fixture(&p.codex, "a@example.invalid");
        app.start();
        pump(&mut app);
        let usage = app.services["codex"].provider.local_usage.clone();
        assert!(usage.is_some());
        app.prefs.limits_disabled.clear();
        let monitor = app.prefs.monitor("codex").unwrap();
        monitor.account_history = true;
        monitor.profile_binding = Some("a".repeat(64));
        app.prefs.save(&p.root).unwrap();
        let current = default_ticket(&mut app, "a");
        app.complete(measurement(current, "a")).unwrap();
        let ts = Timestamp::now();
        let date = ts.to_zoned(app.zone.clone()).date();
        let service = app.services.get_mut("codex").unwrap();
        service.set_account_consent(true);
        let history = AccountHistory {
            daily: vec![(date, 10)],
            measured: ts,
            as_of: date,
            today: 10,
            week: 10,
            month: 10,
            all: 10,
        };
        service.account = Some(history.clone());
        let old_history = service.account_job.begin();
        app.profile_retry = Some(Instant::now() + Duration::from_secs(30));
        if sign_out {
            fs::remove_file(p.codex.join("identity.mock")).unwrap();
        } else {
            fixture(&p.codex, "b@example.invalid");
        }
        app.discover_profile(Source::Codex, Duration::ZERO);
        let old_quota = default_ticket(&mut app, "a");
        pump(&mut app);
        assert!(!old_quota.active() && !old_history.active());
        app.complete(measurement(old_quota, "a")).unwrap();
        app.complete(Completed::History(
            old_history,
            Ok((history, "a".repeat(64))),
        ))
        .unwrap();
        let service = &app.services["codex"];
        assert!(
            service.provider.limits.updated_at.is_none()
                && service.provider.limits.windows.is_empty()
        );
        assert!(service.account.is_none() && app.profile_retry.is_none());
        assert_eq!(service.provider.local_usage, usage);
        assert_eq!(
            app.local_profiles
                .identity("codex")
                .map(|i| i.label.as_str()),
            (!sign_out).then_some("b@example.invalid")
        );
        assert!(app.stop());
    }
}

#[test]
fn a_retained_save_button_cannot_save_the_next_login() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let vault = Arc::new(Memory::default());
    let mut app = new(p.clone(), vault.clone());
    fixture(&p.codex, "a@example.invalid");
    app.start();
    pump(&mut app);
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    let old = account_button(&app, "account-save").unwrap();
    fixture(&p.codex, "b@example.invalid");
    command(&mut app, "account-detect");
    pump(&mut app);
    assert_ne!(old, account_button(&app, "account-save").unwrap());
    app.dispatch(old).unwrap();
    command(&mut app, "account-save");
    assert!(!app.accounts.job.busy());
    assert!(vault.0.lock().unwrap().is_empty());
    save_current(&mut app);
    pump(&mut app);
    assert_eq!(app.prefs.monitors["codex"].accounts.len(), 1);
    assert!(app.stop());
}

#[test]
fn an_unnamed_login_enables_device_history_without_making_up_an_account() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    fs::create_dir_all(&p.codex).unwrap();
    let vault = Arc::new(Memory::default());
    let mut app = new(p.clone(), vault.clone());
    app.local_profiles.lookup = Some(|request| {
        assert!(!request.require_codex_account_id && !request.allow_paid);
        assert_eq!(request.id, "codex");
        Ok(providers::LocalSignIn::Method(
            providers::CodexSignIn::ApiKey,
        ))
    });
    app.start();
    pump(&mut app);
    assert_eq!(app.prefs.ordered, ["codex"]);
    assert!(app.local_profiles.available("codex"));
    assert!(app.local_profiles.identity("codex").is_none());
    assert!(app.prefs.collects("codex") && !app.prefs.allows_limits("codex"));
    assert_eq!(app.monitored_label("codex"), "API key connection");
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    let login = app.render().accounts.unwrap().local.unwrap();
    assert!(!login.verified && login.profile.title == "API key connection");
    assert!(!visible(&app, "account-save"));
    command(&mut app, "account-save/0");
    assert!(!app.accounts.job.busy());
    assert!(vault.0.lock().unwrap().is_empty());
    assert!(app.prefs.monitors["codex"].accounts.is_empty());
    app.prefs.ko = true;
    assert_eq!(app.monitored_label("codex"), "API 키 연결");
    assert!(app.stop());
}

#[test]
fn changing_to_an_unnamed_connection_retires_named_readings_and_old_save_actions() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let vault = Arc::new(Memory::default());
    let mut app = new(p.clone(), vault.clone());
    fixture(&p.codex, "a@example.invalid");
    input(&p);
    app.start();
    pump(&mut app);
    app.prefs.limits_disabled.clear();
    app.prefs.save(&p.root).unwrap();
    let current = default_ticket(&mut app, "a");
    app.complete(measurement(current, "a")).unwrap();
    let usage = app.services["codex"].provider.local_usage.clone();
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    let stale = account_button(&app, "account-save").unwrap();
    assert!(!app.services["codex"].provider.limits.windows.is_empty());
    app.local_profiles.lookup = Some(|_| {
        Ok(providers::LocalSignIn::Method(
            providers::CodexSignIn::ChatGpt,
        ))
    });
    app.discover_profile(Source::Codex, Duration::ZERO);
    pump(&mut app);
    assert_eq!(app.monitored_label("codex"), "ChatGPT sign-in");
    assert!(app.services["codex"].provider.limits.windows.is_empty());
    assert_eq!(app.services["codex"].provider.local_usage, usage);
    app.dispatch(stale).unwrap();
    assert!(!app.accounts.job.busy());
    assert!(vault.0.lock().unwrap().is_empty());
    assert!(app.stop());
}
