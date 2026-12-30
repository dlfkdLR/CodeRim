//! Account review uses explicit local checks even when there are no consumers
//! of the activity panel. Both identities and all activity files are synthetic.
use super::*;
use std::path::Path;

struct Trial {
    app: App,
    current: PathBuf,
    target: PathBuf,
    switch: String,
    _dir: tempfile::TempDir,
}

fn identity(request: &providers::Request) -> std::result::Result<providers::Identity, Failure> {
    // The standard CLI profile file lives beside ~/.claude. Synthetic
    // account identities, like all custom profiles, stay inside the folder.
    let mut id = if request.id == "claude"
        && request.config.get("claude_profile").is_some_and(|p| {
            Path::new(p)
                .parent()
                .is_some_and(|d| d.join(".claude/identity.mock").exists())
        }) {
        let folder = Path::new(&request.config["claude_profile"])
            .parent()
            .unwrap()
            .join(".claude");
        let label = fs::read_to_string(folder.join("identity.mock")).unwrap();
        providers::Identity {
            scope: label[..1].repeat(64),
            workspace: String::new(),
            label,
        }
    } else {
        probe_fixture(request)?
    };
    id.workspace = match id.label.as_str() {
        "a-current" => "Fixture team A",
        "b-next" => "Fixture team B",
        _ => "Fixture team C",
    }
    .into();
    // Same visible account in different workspaces.
    id.label = "Shared synthetic account".into();
    Ok(id)
}

mod official;

fn trial(profile: Profile, id: &str) -> Trial {
    trial_at(profile, id, false)
}

fn trial_at(profile: Profile, id: &str, standard: bool) -> Trial {
    let dir = tempfile::tempdir().unwrap();
    let mut p = paths(&dir, profile);
    if standard {
        p.codex = p.home.join(".codex");
        p.claude = p.home.join(".claude");
    }
    let current = if id == "codex" {
        p.codex.clone()
    } else {
        p.claude.clone()
    };
    let target = dir.path().join("private-test-profile");
    fs::create_dir_all(&current).unwrap();
    fs::create_dir_all(&target).unwrap();
    fs::write(current.join("identity.mock"), "a-current").unwrap();
    fs::write(target.join("identity.mock"), "b-next").unwrap();
    let mut app = build(p, Arc::default());
    app.probe = identity;
    app.prefs.visible = false;
    app.prefs.thresholds = false;
    app.prefs.completion = false;
    app.prefs.save(&app.paths.root).unwrap();
    app.dispatch(Action::Connect(id.into())).unwrap();
    pump(&mut app);
    command(&mut app, "accounts");
    command(&mut app, "account-add");
    let serial = app.render().request.unwrap().serial;
    app.dispatch(Action::Reply(
        serial,
        Reply::Text(target.display().to_string()),
    ))
    .unwrap();
    pump(&mut app);
    let key = app.prefs.monitors[id].accounts[0].clone();
    let switch = if id == "codex" && profile == Profile::Mac && !standard {
        assert!(can(&app, &format!("account-switch/{key}")));
        command(&mut app, &format!("account-more/{key}"));
        format!("account-monitor/{key}")
    } else {
        format!("account-switch/{key}")
    };
    assert!(can(&app, &switch));
    assert_quiet(&app);
    Trial {
        app,
        current,
        target,
        switch,
        _dir: dir,
    }
}

fn account_rows(app: &App) -> Vec<coderim_presentation::Row> {
    let state = app.render();
    match app.paths.profile {
        Profile::Mac => state.accounts.expect("independent account window").rows,
        Profile::Windows => state.rows,
    }
}
fn can(app: &App, cmd: &str) -> bool {
    account_rows(app)
        .into_iter()
        .any(|r| r.action == Some(Action::Command(cmd.into())))
}

fn assert_quiet(app: &App) {
    assert!(!app.mobile.client.is_connected());
    assert!(app.activity.next.is_none());
    assert!(!app.activity.job.busy());
    assert!(app.activity.current.sessions.is_empty());
    assert!(app.activity.current.catalog.is_empty());
    assert!(app.notice.is_none());
    let frame = rendered(app);
    for private in ["private-test-profile", "private-project", "private-session"] {
        assert!(!frame.contains(private));
    }
}

fn status(root: &Path, id: &str, state: &str) -> PathBuf {
    use serde_json::json;
    let sessions = root.join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    let now = Timestamp::now();
    if id == "codex" {
        let path = sessions.join("fixture.jsonl");
        let phase = match state {
            "busy" => "task_started",
            "waiting" => "approval_requested",
            "idle" => "task_complete",
            _ => unreachable!(),
        };
        let meta = json!({"type":"session_meta","payload":{"id":"private-session","cwd":"/private-project"}});
        let event =
            json!({"timestamp":now.to_string(),"type":"event_msg","payload":{"type":phase}});
        fs::write(&path, format!("{meta}\n{event}\n")).unwrap();
        path
    } else {
        // Only this synthetic test process can match the live registration.
        let path = sessions.join("fixture.json");
        let registration = json!({
            "pid":std::process::id(), "sessionId":"private-session", "cwd":"/private-project",
            "status":state, "statusUpdatedAt":now.as_millisecond(),
        });
        fs::write(&path, registration.to_string()).unwrap();
        path
    }
}

#[test]
fn hidden_activity_blocks_review_for_either_profile_and_both_tools() {
    for profile in [Profile::Mac, Profile::Windows] {
        for id in ["codex", "claude"] {
            let Trial {
                mut app,
                current,
                target,
                switch,
                _dir,
            } = trial(profile, id);
            let original = app.prefs.clone();
            status(&current, id, "busy");
            command(&mut app, &switch);
            pump(&mut app);
            let rows = account_rows(&app);
            assert!(rows.iter().any(|r| r.title == "Current profile"
                && r.detail.contains("Default login")
                && r.detail.contains("Fixture team A")));
            assert!(rows.iter().any(|r| r.title == "Switch to"
                && r.detail.contains("Saved profile")
                && r.detail.contains("Fixture team B")));
            let tool = if id == "codex" {
                "Codex"
            } else {
                "Claude Code"
            };
            assert!(rows.iter().any(|r| r.title == "Sessions to close"
                && r.detail.contains(tool)
                && r.detail.contains("Finish")));
            assert!(
                rows.iter()
                    .any(|r| r.detail.contains("Local history stays"))
            );
            assert!(rows.iter().any(|r| {
                r.detail
                    .contains("default login and open apps stay unchanged")
            }));
            assert_quiet(&app);
            assert!(can(&app, "account-recheck") && !can(&app, "account-confirm"));
            command(&mut app, "account-confirm");
            assert!(!app.accounts.job.busy());
            assert_eq!(app.prefs, original);
            status(&current, id, "idle");
            status(&target, id, "waiting");
            command(&mut app, "account-recheck");
            pump(&mut app);
            assert!(can(&app, "account-recheck") && !can(&app, "account-confirm"));
            assert_quiet(&app);
            command(&mut app, "account-cancel");
            assert_eq!(Settings::load(&app.paths.root).unwrap().0, original);
            assert!(app.accounts.review.is_none());
            assert!(app.stop());
        }
    }
}

#[test]
fn new_work_between_review_and_confirmation_blocks_the_switch_until_rechecked() {
    for (profile, id) in [(Profile::Mac, "claude"), (Profile::Windows, "codex")] {
        let Trial {
            mut app,
            current,
            target,
            switch,
            _dir,
        } = trial(profile, id);
        // An unrelated tool must not block this profile.
        let other = if id == "claude" { "codex" } else { "claude" };
        status(&app.paths.home.join(other), other, "busy");
        command(&mut app, &switch);
        pump(&mut app);
        assert!(can(&app, "account-confirm"));
        let before = app.prefs.clone();
        let limits = app.services[id].provider.limits.clone();
        app.selection.session = Some("previous-session".into());
        app.selection.project = Some("previous-project".into());
        let chosen = app.selection.clone();
        let active = status(&target, id, "busy");
        let original = fs::read(&active).unwrap();
        command(&mut app, "account-confirm");
        assert!(!can(&app, "account-confirm"));
        pump(&mut app);
        assert!(can(&app, "account-recheck") && !can(&app, "account-confirm"));
        assert_eq!(fs::read(active).unwrap(), original);
        assert_eq!(app.prefs, before);
        assert_eq!(app.services[id].provider.limits, limits);
        assert_eq!(app.selection, chosen);
        assert_quiet(&app);
        status(&target, id, "idle");
        command(&mut app, "account-recheck");
        pump(&mut app);
        assert!(can(&app, "account-confirm"));
        let published = app.render().widget_revision.publication;
        command(&mut app, "account-confirm");
        pump(&mut app);
        assert!(app.render().widget_revision.invalidation > published);
        assert_eq!(app.profile_roots[id], target);
        assert_eq!(app.selection, Selection::default());
        assert_eq!(
            fs::read_to_string(current.join("identity.mock")).unwrap(),
            "a-current"
        );
        assert_eq!(
            fs::read_to_string(target.join("identity.mock")).unwrap(),
            "b-next"
        );
        assert!(app.pending.is_none() && !app.launch_job.busy());
        // Return-to-default also checks the selected saved profile.
        status(&target, id, "waiting");
        command(&mut app, "account-default");
        pump(&mut app);
        assert!(can(&app, "account-recheck") && !can(&app, "account-confirm"));
        assert!(
            account_rows(&app)
                .iter()
                .any(|r| r.title == "Current profile" && r.detail.contains("Fixture team B"))
        );
        status(&target, id, "idle");
        command(&mut app, "account-recheck");
        pump(&mut app);
        command(&mut app, "account-confirm");
        pump(&mut app);
        assert!(app.prefs.monitors[id].selected.is_none());
        assert_quiet(&app);
        assert!(app.stop());
    }
}

fn pending_response(app: &App) -> Completed {
    let pending = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(&pending, Completed::Account(_)));
    pending
}

#[test]
fn pending_reviews_and_confirmations_cannot_outlive_navigation_or_dismissal() {
    let Trial {
        mut app,
        switch,
        _dir,
        ..
    } = trial(Profile::Mac, "codex");
    command(&mut app, &switch);
    let late = pending_response(&app);
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    app.complete(late).unwrap();
    pump(&mut app);
    assert!(!app.accounts.visible && app.accounts.review.is_none());
    app.dispatch(Action::SelectProvider("codex".into()))
        .unwrap();
    // A queued command from the old review cannot start a hidden scan.
    command(&mut app, &switch);
    assert!(!app.accounts.job.busy());
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    command(&mut app, &switch);
    pump(&mut app);
    assert!(can(&app, "account-confirm"));
    command(&mut app, "account-confirm");
    let late = pending_response(&app);
    command(&mut app, "account-close");
    app.complete(late).unwrap();
    assert!(app.prefs.monitors["codex"].selected.is_none());
    assert!(app.accounts.names.is_empty() && app.accounts.review.is_none());
    assert!(!rendered(&app).contains("Fixture team"));
    assert!(!rendered(&app).contains("Shared synthetic account"));
    command(&mut app, "account-confirm");
    assert!(!app.accounts.job.busy());
    assert_quiet(&app);
    assert!(app.stop());
}

#[test]
fn a_late_confirmation_cannot_replace_a_new_blocked_review() {
    let Trial {
        mut app,
        current,
        switch,
        _dir,
        ..
    } = trial(Profile::Windows, "codex");
    command(&mut app, &switch);
    pump(&mut app);
    command(&mut app, "account-confirm");
    let late = pending_response(&app);
    command(&mut app, "account-cancel");
    status(&current, "codex", "busy");
    command(&mut app, &switch);
    pump(&mut app);
    assert!(can(&app, "account-recheck"));
    app.complete(late).unwrap();
    assert!(can(&app, "account-recheck") && !can(&app, "account-confirm"));
    assert!(app.prefs.monitors["codex"].selected.is_none());
    assert_quiet(&app);
    assert!(app.stop());
}

#[test]
fn current_identity_change_invalidates_the_confirmation_in_korean_too() {
    let Trial {
        mut app,
        current,
        switch,
        _dir,
        ..
    } = trial(Profile::Mac, "claude");
    app.prefs.ko = true;
    app.prefs.save(&app.paths.root).unwrap();
    command(&mut app, &switch);
    pump(&mut app);
    let review = rendered(&app);
    for text in [
        "현재 선택",
        "전환할 계정",
        "Fixture team A",
        "Fixture team B",
        "Claude Code",
        "기본 로그인과 실행 중인 앱",
        "로컬 사용량 기록",
    ] {
        assert!(review.contains(text), "missing {text}");
    }
    fs::write(current.join("identity.mock"), "c-replaced").unwrap();
    command(&mut app, "account-confirm");
    pump(&mut app);
    assert!(app.accounts.review.is_none());
    assert!(app.prefs.monitors["claude"].selected.is_none());
    assert!(app.banner.contains("이전 선택"));
    assert!(app.stop());
}

#[test]
fn missing_activity_store_does_not_authorize_a_switch_or_recreate_records() {
    let Trial {
        mut app,
        current,
        switch,
        _dir,
        ..
    } = trial(Profile::Mac, "codex");
    status(&current, "codex", "waiting");
    // A simulated unavailable reader, independent of the display cache.
    let db = app.paths.db(Source::Codex);
    let original = db.with_extension("held");
    fs::rename(&db, &original).unwrap();
    command(&mut app, &switch);
    pump(&mut app);
    assert!(!db.exists());
    assert!(can(&app, "account-recheck") && !can(&app, "account-confirm"));
    assert!(rendered(&app).contains("Could not check activity"));
    fs::rename(original, &db).unwrap();
    command(&mut app, "account-recheck");
    pump(&mut app);
    assert!(rendered(&app).contains("Finish the active task"));
    assert!(app.prefs.monitors["codex"].selected.is_none());
    assert_quiet(&app);
    assert!(app.stop());
}

#[test]
fn stale_idle_results_require_another_check_at_both_steps() {
    let Trial {
        mut app,
        switch,
        _dir,
        ..
    } = trial(Profile::Mac, "codex");
    for cmd in [switch.as_str(), "account-confirm"] {
        assert!(can(&app, cmd));
        command(&mut app, cmd);
        let Completed::Account(mut delayed) = pending_response(&app) else {
            unreachable!()
        };
        delayed.sampled -= activity::SCAN_INTERVAL;
        app.complete(Completed::Account(delayed)).unwrap();
        assert!(app.prefs.monitors["codex"].selected.is_none());
        assert!(can(&app, "account-recheck") && !can(&app, "account-confirm"));
        assert!(rendered(&app).contains("result arrived late"));
        command(&mut app, "account-recheck");
        pump(&mut app);
        assert_quiet(&app);
    }
    assert!(app.stop());
}

#[test]
fn inconclusive_live_registration_requires_recheck_without_resuming_monitoring() {
    let Trial {
        mut app,
        current,
        switch,
        _dir,
        ..
    } = trial(Profile::Windows, "claude");
    app.prefs.monitor("claude").unwrap().paused = true;
    app.prefs.save(&app.paths.root).unwrap();
    app.stats.clear();
    status(&current, "claude", "legacy");
    command(&mut app, &switch);
    pump(&mut app);
    assert!(can(&app, "account-recheck") && !can(&app, "account-confirm"));
    assert!(rendered(&app).contains("Could not check activity"));
    status(&current, "claude", "waiting");
    command(&mut app, "account-recheck");
    pump(&mut app);
    assert!(rendered(&app).contains("Finish the active task"));
    assert!(!can(&app, "account-confirm"));
    assert!(app.prefs.monitors["claude"].paused && app.stats.is_empty());
    assert_quiet(&app);
    assert!(app.stop());
}

#[test]
fn isolated_lookup_preserves_usage_selection_publication_and_alerts() {
    let Trial {
        mut app,
        switch,
        _dir,
        ..
    } = trial(Profile::Mac, "codex");
    let action = format!("account-view/{}", switch.split_once('/').unwrap().1);
    command(&mut app, "account-close");
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    pump(&mut app);
    app.prefs.show_time = false;
    app.prefs.save(&app.paths.root).unwrap();
    let settings = app.prefs.clone();
    let publication = fs::read(&app.paths.snapshot).unwrap();
    let widgets = app.widget_revision;
    let live = app.services["codex"].provider.clone();
    let account = app.services["codex"].account_consent;
    let before = app.render().usage.map(|u| u.destination);
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    assert!(app.render().accounts.is_some());
    assert_eq!(app.section, Section::Usage);
    app.fetch = |req| {
        assert!(req.config["codex_home"].ends_with("private-test-profile"));
        assert!(!req.config.contains_key("profile_token"));
        let mut value = sample(req)?;
        value.plan = Some("Different plan".into());
        value.limits.windows[0].used_percent = Some(99.);
        Ok(value)
    };
    command(&mut app, &action);
    pump(&mut app);
    let state = app.render();
    assert!(!format!("{state:?}").contains("Different plan"));
    let panel = state.accounts.unwrap();
    let measured = app.time(app.accounts.viewed.as_ref().unwrap().1.limits.updated_at);
    assert_ne!(measured, "—");
    assert!(
        panel
            .rows
            .iter()
            .any(|r| { r.title == "Account limits · measured" && r.detail.contains(&measured) })
    );
    assert!(state.rings.iter().all(|ring| ring.card.measured.is_none()));
    assert!(
        panel
            .rows
            .iter()
            .any(|row| row.detail.contains("Different plan"))
    );
    assert!(
        panel
            .rows
            .iter()
            .any(|row| row.detail.contains("Fixture team B"))
    );
    assert!(
        state
            .rows
            .iter()
            .all(|row| !row.detail.contains("Different plan"))
    );
    assert_eq!(state.usage.map(|u| u.destination), before);
    assert_eq!(app.services["codex"].provider, live);
    assert_eq!(app.services["codex"].account_consent, account);
    assert_eq!(app.prefs, settings);
    assert_eq!(state.widget_revision, widgets);
    assert_eq!(fs::read(&app.paths.snapshot).unwrap(), publication);
    assert_quiet(&app);
    command(&mut app, "account-close");
    assert!(app.render().accounts.is_none() && app.accounts.viewed.is_none());
    assert_eq!(app.section, Section::Usage);
    assert!(app.stop());
}

#[test]
fn view_discards_changed_login_closed_window_and_cancelled_requests() {
    let Trial {
        mut app,
        switch,
        target,
        _dir,
        ..
    } = trial(Profile::Mac, "codex");
    let action = format!("account-view/{}", switch.split_once('/').unwrap().1);
    fs::write(target.join("identity.mock"), "c-changed").unwrap();
    command(&mut app, &action);
    pump(&mut app);
    assert!(app.accounts.viewed.is_none());
    fs::write(target.join("identity.mock"), "b-next").unwrap();
    for step in ["account-cancel", "account-close"] {
        app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
        command(&mut app, &action);
        let late = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(late, Completed::Viewed(_)));
        command(&mut app, step);
        app.complete(late).unwrap();
        assert!(app.accounts.viewed.is_none());
        assert!(app.prefs.monitors["codex"].selected.is_none());
    }
    assert!(app.render().accounts.is_none());
    assert!(app.stop());
}

#[test]
fn revoking_limit_access_also_invalidates_isolated_account_readings() {
    let Trial {
        mut app,
        switch,
        _dir,
        ..
    } = trial(Profile::Mac, "codex");
    let action = format!("account-view/{}", switch.split_once('/').unwrap().1);
    command(&mut app, &action);
    pump(&mut app);
    assert!(app.accounts.viewed.is_some());
    command(&mut app, "local-limits/codex");
    assert!(app.accounts.viewed.is_none());
    command(&mut app, "local-limits/codex");
    pump(&mut app);
    command(&mut app, &action);
    let old = app.accounts.view_lookup.clone().unwrap();
    command(&mut app, "local-limits/codex");
    assert!(!old.active());
    command(&mut app, "local-limits/codex");
    pump(&mut app);
    while let Ok(event) = app.results.try_recv() {
        app.complete(event).unwrap();
    }
    assert!(app.accounts.viewed.is_none());
    assert!(app.stop());
}
