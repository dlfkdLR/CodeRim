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
        (
            "Set up Claude Code",
            Action::SelectProvider("claude".into()),
        ),
        ("Browse providers", Action::OpenSection(Section::Providers)),
    ] {
        assert!(
            page.rows
                .iter()
                .any(|row| row.title == label && row.action.as_ref() == Some(&action)),
            "{label}"
        );
    }
    for (ko, detail) in [
        (true, "Swift 기록을 가져오지 않고 사용량을 엽니다."),
        (false, "Open Usage without importing Swift history."),
    ] {
        app.prefs.ko = ko;
        let index = command_index(&app, "import-start");
        assert_eq!(app.render().rows[index].detail, detail);
    }
    command(&mut app, "import-start");
    assert_eq!(app.section, Section::Usage);
    assert!(app.banner.is_empty());
    assert!(app.services.is_empty());
    assert!(app.stop());
    drop(app);
    let mut second = create();
    assert!(second.services.is_empty());
    assert!(second.render().request.is_none());
    assert!(second.stop());
}

#[test]
fn update_menu_follows_sparkle_without_changing_refresh_or_local_preferences() {
    use coderim_presentation::focus::UpdateMode::{Install, Manual, Notify};
    let tmp = tempfile::tempdir().unwrap();
    let mut app = build(paths(&tmp, Profile::Mac), Arc::default());
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    for ko in [false, true] {
        app.prefs.ko = ko;
        let previous = app.prefs.clone();
        for (mode, expected, english, korean) in [
            (Manual, 0, "Manual", "수동 확인"),
            (Notify, 1, "Notify me", "새 버전 알림"),
            (Install, 2, "Auto-install", "자동 설치"),
        ] {
            app.dispatch(Action::SystemStatus(SystemStatus {
                automatic_updates: Some(mode),
                ..Default::default()
            }))
            .unwrap();
            for query in ["", "automatic updates", "업데이트 설치"] {
                app.dispatch(Action::Search(query.into())).unwrap();
                let page = app.render();
                let index = page
                    .rows
                    .iter()
                    .position(|row| row.action == Some(Action::CheckUpdates))
                    .unwrap();
                assert!(!page.form.switches.contains_key(&index));
                let menu = &page.form.menus[&index];
                assert_eq!(menu.selection, expected);
                assert_eq!(menu.labels[expected], if ko { korean } else { english });
                assert_eq!(menu.labels.len(), 3);
                assert!(!menu.segmented);
                assert!(!page.rows[index].detail.is_empty());
                assert_eq!(app.prefs, previous);
            }
        }
        app.dispatch(Action::Search(String::new())).unwrap();
        app.dispatch(Action::SystemStatus(SystemStatus::default()))
            .unwrap();
        let page = app.render();
        let index = page
            .rows
            .iter()
            .position(|row| row.action == Some(Action::CheckUpdates))
            .unwrap();
        assert!(!page.form.menus.contains_key(&index));
    }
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
        "sound",
        "placement",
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
        assert!(!app.render().form.switches[&command_index(&app, "completion")]);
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
fn mac_notch_keeps_shared_sound_and_limit_alerts_available_without_task_alerts() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = build(paths(&tmp, Profile::Mac), Arc::default());
    app.dispatch(Action::OpenSection(Section::Notch)).unwrap();
    app.prefs.completion = false;
    app.prefs.play_sound = true;
    app.prefs.thresholds = true;
    let primary = [
        Action::ToggleVisible,
        Action::ToggleHover,
        Action::Command("completion".into()),
        Action::Command("sound".into()),
        Action::ToggleAlerts,
    ];
    let task = ["completion-peek", "completion-banners"];
    let chimes = ["finished-chime", "waiting-chime", "child-sound"];
    for ko in [false, true] {
        app.prefs.ko = ko;
        app.prefs.save(&app.paths.root).unwrap();
        let original = app.prefs.clone();
        for key in ["sound", "completion", "sound", "completion"] {
            command(&mut app, key);
            let page = app.render();
            for (index, action) in primary.iter().enumerate() {
                assert_eq!(page.rows[index].action.as_ref(), Some(action));
                assert!(page.form.switches.contains_key(&index));
            }
            assert_eq!(page.form.switches[&2], app.prefs.completion);
            assert_eq!(page.form.switches[&3], app.prefs.play_sound);
            assert!(page.form.switches[&4]);
            assert!(
                page.rows[3]
                    .title
                    .contains(if ko { "소리" } else { "sounds" })
            );
            let shown = |key: &str| {
                page.rows
                    .iter()
                    .any(|row| row.action == Some(Action::Command(key.into())))
            };
            for option in task {
                assert_eq!(shown(option), app.prefs.completion, "{option}");
            }
            for option in chimes {
                assert_eq!(
                    shown(option),
                    app.prefs.completion && app.prefs.play_sound,
                    "{option}"
                );
            }
            assert!(shown("notification-settings"));
            assert!(
                page.rows
                    .iter()
                    .any(|r| r.action == Some(Action::OpenSection(Section::Providers)))
            );
            if !app.prefs.completion {
                assert_eq!(command_index(&app, "placement"), primary.len());
            }
        }
        // Preferences hidden by a parent switch are restored unchanged.
        assert_eq!(app.prefs, original);
    }
    assert!(app.stop());
}

#[test]
fn mac_notch_sound_switch_controls_limit_notifications_while_tasks_are_off() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = build(paths(&tmp, Profile::Mac), Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Notch)).unwrap();
    app.dispatch(Action::ToggleAlerts).unwrap();
    assert!(app.prefs.thresholds && !app.prefs.completion);
    let now = Timestamp::now().as_millisecond() + 100;
    for (used, expected) in [
        (80., NotificationSound::Silent),
        (100., NotificationSound::System),
    ] {
        let sound = app.render().rows[command_index(&app, "sound")]
            .action
            .clone()
            .unwrap();
        app.dispatch(sound).unwrap();
        let ticket = app
            .services
            .get_mut("codex")
            .unwrap()
            .request(Reason::User, Cadence::Manual, 0)
            .unwrap();
        let row = recovery_alerts::quota("codex", now + used as i64, used, 25.);
        app.complete(Completed::Limit(
            "codex".into(),
            ticket,
            Box::new(Ok(row)),
            None,
        ))
        .unwrap();
        let notice = app.render().notification.unwrap();
        assert!(!notice.task && notice.banner && !app.prefs.completion);
        assert_eq!(notice.sound, expected);
    }
    assert!(app.stop());
}

#[test]
fn windows_notch_keeps_the_existing_task_and_placement_controls() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = build(paths(&tmp, Profile::Windows), Arc::default());
    app.dispatch(Action::OpenSection(Section::Notch)).unwrap();
    app.prefs.completion = false;
    app.prefs.play_sound = false;
    let page = app.render();
    for (index, key) in ["completion", "completion-peek", "sound", "child-sound"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            page.rows[2 + index].action,
            Some(Action::Command(key.into()))
        );
    }
    assert_eq!(page.rows[6].action, Some(Action::ToggleAlerts));
    assert_eq!(page.rows[14].action, Some(Action::SetOffset(0.)));
    assert_eq!(command_index(&app, "placement"), 15);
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
    let page = app.render();
    assert_eq!(command_index(&app, "import"), 0);
    let records = command_index(&app, "records-expand/codex");
    assert_eq!(page.rows[records].button_title(false), "Expand");
    let initial = rendered(&app);
    assert!(initial.contains("Source checked"));
    assert!(!initial.contains("First · latest") && !initial.contains("Log source"));
    assert!(!initial.contains("Clear local history") && !initial.contains("Rebuild history"));
    let cli = command_index(&app, "cli");
    assert!(records > 0 && records < cli);
    assert_eq!(page.rows[records].title, "Codex");
    assert_eq!(page.rows[cli].button_title(false), "Install");
    assert_eq!(page.rows[cli + 1].title, "CLI snapshot exported");
    assert_eq!(page.rows[cli + 2].title, "Add a widget");
    let logging = command_index(&app, "debug-log");
    assert!(logging > cli);
    assert_eq!(page.form.switches.get(&logging), Some(&false));
    let logs = command_index(&app, "open-log");
    assert!(logs > logging && page.rows[logs].detail.contains("128"));
    command(&mut app, "records-expand/codex");
    assert!(rendered(&app).contains("Log source") && rendered(&app).contains("Rebuild history"));
    let collapse = command_index(&app, "records-collapse/codex");
    assert_eq!(app.render().rows[collapse].button_title(false), "Collapse");
    command(&mut app, "records-collapse/codex");
    assert!(!rendered(&app).contains("First · latest"));
    assert!(rendered(&app).contains("Source checked"));
    command(&mut app, "records-expand/codex");
    assert!(rendered(&app).contains("First · latest"));
    assert!(rendered(&app).contains("Open log folder"));
    app.dispatch(Action::OpenSection(Section::Information))
        .unwrap();
    let page = app.render();
    assert_eq!(page.rows[0].title, "CodeRim Preview");
    assert!(page.rows[0].detail.contains(env!("CARGO_PKG_VERSION")));
    assert!(page.rows[0].detail.contains(&diagnostics::apple_build()));
    assert!(page.rows[0].detail.contains(std::env::consts::ARCH));
    assert!(page.rows[1].detail.contains("Manual checks"));
    assert_eq!(page.rows[1].action, Some(Action::CheckUpdates));
    assert_eq!(command_index(&app, "project"), 2);
    assert_eq!(command_index(&app, "releases"), 3);
    assert_eq!(command_index(&app, "licenses"), 4);
    for text in [
        "dlfkdLR/CodeRim",
        "Codenotch",
        "© 2026 Vinz",
        "MIT License",
        "OpenAI",
        "Anthropic",
    ] {
        assert!(rendered(&app).contains(text), "{text}");
    }
    app.prefs.ko = true;
    let page = app.render();
    assert!(page.rows[0].detail.contains("빌드"));
    assert!(page.rows[1].detail.contains("수동 확인"));
    assert!(rendered(&app).contains("© 2026 Vinz · MIT License"));
    app.prefs.ko = false;
    assert!(app.stop());
}

#[test]
fn diagnostics_keep_coverage_and_interrupted_deletions_visible_after_collapse() {
    let tmp = tempfile::tempdir().unwrap();
    let fixture = paths(&tmp, Profile::Mac);
    input(&fixture);
    let mut app = build(fixture, Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Diagnostics))
        .unwrap();
    command(&mut app, "records-expand/codex");
    command(&mut app, "records-collapse/codex");
    let stats = app.stats.get_mut("codex").unwrap();
    stats.unavailable = 2;
    stats.files = 0;
    let before = rendered(&app);
    assert!(before.contains("Unreadable sources") && before.contains("Source checked"));
    assert!(!before.contains("No source files") && !before.contains("Clear local history"));
    app.stats.get_mut("codex").unwrap().unavailable = 0;
    assert!(rendered(&app).contains("No source files"));
    app.incomplete_clear.insert("codex".into());
    for (ko, title, verb) in [
        (true, "중단된 기록 삭제 재시도", "재시도"),
        (false, "Retry interrupted deletion", "Retry"),
    ] {
        app.prefs.ko = ko;
        let row = &app.render().rows[command_index(&app, "clear/codex")];
        assert_eq!(row.title, title);
        assert_eq!(row.button_title(ko), verb);
    }
    app.incomplete_clear.clear();
    assert!(app.stop());
}

#[test]
fn diagnostics_and_about_keep_windows_install_guidance_and_navigation() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = build(paths(&tmp, Profile::Windows), Arc::default());
    app.dispatch(Action::OpenSection(Section::Diagnostics))
        .unwrap();
    let page = app.render();
    assert_eq!(command_index(&app, "open-log"), 0);
    assert_eq!(page.rows[1].title, "Add to PATH in the installer");
    assert_eq!(command_index(&app, "debug-log"), 2);
    assert_eq!(page.rows[3].title, "Local diagnostics");
    assert_eq!(page.rows[4].title, "CLI snapshot exported");
    assert_eq!(page.rows[5].title, "Local data location");
    assert!(!rendered(&app).contains("Install CLI"));
    app.dispatch(Action::OpenSection(Section::Information))
        .unwrap();
    let page = app.render();
    assert_eq!(page.rows[1].action, Some(Action::CheckUpdates));
    assert!(page.rows[1].detail.is_empty());
    assert_eq!(page.rows[2].detail, "GitHub · dlfkdLR/CodeRim");
    assert_eq!(command_index(&app, "releases"), 3);
    assert_eq!(command_index(&app, "licenses"), 4);
    assert!(app.stop());
}

#[test]
fn notch_selection_survives_restart_without_disconnecting_or_changing_collection() {
    let tmp = tempfile::tempdir().unwrap();
    let home = paths(&tmp, Profile::Mac);
    let mut app = build(home.clone(), Arc::default());
    for id in ["codex", "claude"] {
        app.dispatch(Action::Connect(id.into())).unwrap();
        pump(&mut app);
    }
    app.dispatch(Action::OpenSection(Section::Notch)).unwrap();
    let initial = app.prefs.clone();
    let shown = |a: &App| {
        a.render()
            .notch_rings()
            .map(|r| r.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(&app), ["codex", "claude"]);
    let lookup = |a: &App, id: &str| {
        a.render().form.switches[&command_index(a, &format!("notch-provider/{id}"))]
    };
    assert!(lookup(&app, "claude"));
    command(&mut app, "notch-hide/claude");
    command(&mut app, "notch-hide/claude"); // a delayed menu item can only hide
    command(&mut app, "notch-provider/absent");
    assert_eq!(shown(&app), ["codex"]);
    assert!(lookup(&app, "codex") && !lookup(&app, "claude"));
    let mut expected = initial.clone();
    expected.notch_providers = Some(["codex".to_owned()].into_iter().collect());
    assert_eq!(app.prefs, expected);
    assert_eq!(Settings::existing(&home.root).unwrap(), expected);
    assert_eq!(app.snapshot(Timestamp::now()).providers.len(), 2);
    assert_eq!(app.render().rings.len(), 2);
    assert!(app.stop());
    drop(app);

    let mut app = build(home, Arc::default());
    assert_eq!(shown(&app), ["codex"]);
    app.dispatch(Action::SelectProvider("claude".into()))
        .unwrap();
    assert!(!lookup(&app, "claude"));
    command(&mut app, "notch-provider/codex");
    assert!(!app.render().notch_visible() && app.prefs.visible);
    assert_eq!(app.render().rings.len(), 2);
    command(&mut app, "notch-provider/claude");
    assert_eq!(shown(&app), ["claude"]);
    app.dispatch(Action::ToggleVisible).unwrap();
    assert!(!app.render().notch_visible());
    app.dispatch(Action::ToggleVisible).unwrap();
    assert!(app.render().notch_visible());
    assert_eq!(shown(&app), ["claude"]);
    command(&mut app, "notch-all");
    assert!(app.prefs.notch_providers.is_none());
    assert_eq!(shown(&app), ["codex", "claude"]);
    assert!(app.stop());
}

#[test]
fn hidden_notch_provider_still_delivers_its_enabled_notifications_without_expanding() {
    use coderim_runtime::activity::{Phase, Session, Snapshot as Activity};
    let tmp = tempfile::tempdir().unwrap();
    let home = paths(&tmp, Profile::Mac);
    input(&home);
    let mut app = build(home, Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    command(&mut app, "completion");
    command(&mut app, "notch-hide/codex");
    for phase in [Phase::Running, Phase::Waiting] {
        let ticket = app.activity.job.begin();
        let item = Session {
            id: "bed73309-1440-4ad5-b292-756fe06baa7f".into(),
            key: "first".into(),
            provider: "codex",
            phase,
            ..Session::default()
        };
        app.apply_activity(
            ticket,
            Activity {
                sessions: vec![item],
                ..Activity::default()
            },
        );
    }
    let state = app.render();
    assert!(state.notification.is_some());
    assert!(state.expand_serial.is_none());
    assert!(!state.notch_visible());
    assert!(app.stop());
}
