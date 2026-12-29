//! Value-level simulation. No System Settings, login item, notification
//! center, sound, network or other live state is accessed by these tests.
use super::*;
use coderim_presentation::focus::{Authorization, SystemStatus};

fn command_index(app: &App, key: &str) -> usize {
    app.render()
        .rows
        .iter()
        .position(|row| row.action == Some(Action::Command(key.into())))
        .unwrap_or_else(|| panic!("missing {key}"))
}

#[test]
fn startup_choices_have_distinct_destinations_and_start_empty_stays_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = paths(&tmp, Profile::Mac);
    let create = || {
        App::open(
            paths.clone(),
            mpsc::channel().0,
            Some(Arc::new(Memory::default())),
            sample,
        )
        .unwrap()
    };
    let mut app = create();
    app.prefs.ko = false;
    app.prefs.save(&paths.root).unwrap();
    let page = app.render();
    for (label, action) in [
        ("Review Swift migration", Action::Command("import".into())),
        ("Start fresh", Action::Command("import-start".into())),
        ("Set up Codex", Action::SelectProvider("codex".into())),
        ("Browse providers", Action::OpenSection(Section::Providers)),
    ] {
        assert!(
            page.rows
                .iter()
                .any(|row| row.title == label && row.action.as_ref() == Some(&action)),
            "{label}"
        );
    }
    command(&mut app, "import-start");
    assert_eq!(app.section, Section::Usage);
    assert!(app.services.is_empty());
    assert!(app.stop());
    drop(app);
    let mut second = create();
    assert!(second.services.is_empty());
    assert!(second.render().request.is_none());
    assert!(second.stop());
}

#[test]
fn update_switches_follow_sparkle_without_changing_refresh_or_local_preferences() {
    use coderim_presentation::focus::UpdateMode::{Install, Manual, Notify};
    let tmp = tempfile::tempdir().unwrap();
    let mut app = build(paths(&tmp, Profile::Mac), Arc::default());
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    let previous = app.prefs.clone();
    for (mode, checks, install) in [
        (Manual, false, false),
        (Notify, true, false),
        (Install, true, true),
    ] {
        app.dispatch(Action::SystemStatus(SystemStatus {
            automatic_updates: Some(mode),
            ..Default::default()
        }))
        .unwrap();
        let page = app.render();
        assert_eq!(
            page.form.switches[&command_index(&app, "automatic-updates")],
            checks
        );
        assert_eq!(
            page.form.switches[&command_index(&app, "install-updates")],
            install
        );
        assert!(
            page.rows
                .iter()
                .any(|row| row.action == Some(Action::CheckUpdates))
        );
        assert_eq!(app.prefs, previous);
    }
    app.dispatch(Action::SystemStatus(SystemStatus::default()))
        .unwrap();
    assert!(
        !app.render()
            .rows
            .iter()
            .any(|row| matches!(row.action.as_ref(),
        Some(Action::Command(key)) if key == "automatic-updates" || key == "install-updates"))
    );
    assert!(app.stop());
}

#[test]
fn approval_settings_and_external_changes_do_not_replace_a_prompt_or_enable_alerts() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = build(paths(&tmp, Profile::Mac), Arc::default());
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    assert!(command_index(&app, "login") < command_index(&app, "cadence"));
    assert!(command_index(&app, "cadence") < command_index(&app, "language"));
    assert!(rendered(&app).contains("Task monitoring and iPhone sharing"));
    let previous = app.prefs.clone();
    command(&mut app, "login");
    let serial = app.render().request.unwrap().serial;
    app.dispatch(Action::Reply(serial, Reply::NeedsApproval))
        .unwrap();
    assert!(app.login_pending && !app.prefs.launch_at_login);
    command(&mut app, "login-settings");
    let req = app.render().request.unwrap();
    assert_eq!(
        req.effect,
        Effect::Open("x-apple.systempreferences:com.apple.LoginItems-Settings.extension".into())
    );
    let status = SystemStatus {
        login: Some(true),
        notifications: Authorization::Denied,
        automatic_updates: Some(coderim_presentation::focus::UpdateMode::Install),
        ..Default::default()
    };
    app.dispatch(Action::SystemStatus(status)).unwrap();
    assert_eq!(app.render().request.unwrap().serial, req.serial);
    app.dispatch(Action::Reply(req.serial, Reply::Success))
        .unwrap();
    assert!(!app.login_pending && app.prefs.launch_at_login);
    assert!(Settings::existing(&app.paths.root).unwrap().launch_at_login);
    app.pending = Some(Pending::Clear("codex".into()));
    app.dispatch(Action::SystemStatus(SystemStatus {
        login: Some(false),
        ..status
    }))
    .unwrap();
    assert!(matches!(app.pending, Some(Pending::Clear(_))));
    assert!(!app.prefs.launch_at_login);
    command(&mut app, "cancel");
    assert_eq!(app.prefs, previous);
    app.dispatch(Action::OpenSection(Section::Notch)).unwrap();
    let keys = [
        "completion",
        "completion-peek",
        "completion-banners",
        "sound",
        "notification-settings",
        "style",
    ];
    assert!(
        keys.windows(2)
            .all(|keys| command_index(&app, keys[0]) < command_index(&app, keys[1]))
    );
    for (authorization, hint) in [
        (Authorization::Denied, "blocked"),
        (Authorization::NoBanners, "Banners are off"),
        (Authorization::Ask, "first banner"),
        (Authorization::Allowed, "allows banners"),
    ] {
        app.dispatch(Action::SystemStatus(SystemStatus {
            notifications: authorization,
            login: None,
            ..status
        }))
        .unwrap();
        assert!(rendered(&app).contains(hint), "{hint}");
        assert!(!app.prefs.completion);
        assert!(rendered(&app).contains("Task alerts are off"));
    }
    let can_ask = |app: &App| {
        app.render()
            .rows
            .iter()
            .any(|r| r.action == Some(Action::Command("notification-request".into())))
    };
    assert!(!can_ask(&app));
    app.dispatch(Action::SystemStatus(SystemStatus {
        notifications: Authorization::Ask,
        login: None,
        ..status
    }))
    .unwrap();
    assert_eq!(can_ask(&app), app.prefs.thresholds);
    command(&mut app, "completion");
    assert_eq!(
        can_ask(&app),
        app.prefs.thresholds || app.prefs.completion_banners
    );
    app.dispatch(Action::SystemStatus(SystemStatus {
        notifications: Authorization::Denied,
        login: None,
        ..status
    }))
    .unwrap();
    assert!(!can_ask(&app));
    command(&mut app, "completion");
    command(&mut app, "notification-settings");
    assert_eq!(
        app.render().request.unwrap().effect,
        Effect::Open("x-apple.systempreferences:com.apple.Notifications-Settings.extension".into())
    );
    app.dispatch(Action::ToggleVisible).unwrap();
    assert!(!app.prefs.visible && rendered(&app).contains("Notch hidden"));
    assert_eq!(app.prefs.thresholds, previous.thresholds);
    assert_eq!(app.prefs.play_sound, previous.play_sound);
    assert_eq!(app.prefs.mobile_paired, previous.mobile_paired);
    assert!(app.stop());
}

#[test]
fn diagnostics_prioritize_entry_points_and_keep_record_recovery_reachable() {
    let tmp = tempfile::tempdir().unwrap();
    let p = paths(&tmp, Profile::Mac);
    input(&p);
    let mut app = build(p, Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    let row = app
        .render()
        .rows
        .into_iter()
        .find(|r| r.title == "Active history")
        .unwrap();
    assert_eq!(row.action, Some(Action::OpenSection(Section::Diagnostics)));
    app.dispatch(row.action.unwrap()).unwrap();
    assert_eq!(command_index(&app, "open-log"), 0);
    assert_eq!(command_index(&app, "cli"), 1);
    assert_eq!(app.render().rows[2].title, "Add a widget");
    assert!(command_index(&app, "records-collapse/codex") < command_index(&app, "import"));
    command(&mut app, "records-collapse/codex");
    assert!(!rendered(&app).contains("First · latest"));
    command(&mut app, "records-expand/codex");
    assert!(rendered(&app).contains("First · latest"));
    assert!(rendered(&app).contains("Open log folder"));
    app.dispatch(Action::OpenSection(Section::Information))
        .unwrap();
    let page = app.render();
    assert_eq!(page.rows[0].title, "CodeRim Preview");
    assert!(page.rows[2].detail.contains("Manual checks"));
    assert_eq!(page.rows[3].action, Some(Action::CheckUpdates));
    assert_eq!(command_index(&app, "project"), 4);
    assert!(app.stop());
}
