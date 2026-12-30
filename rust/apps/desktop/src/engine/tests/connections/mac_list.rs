//! The provider list, notch and account menu all consume the same stored order.
use super::*;

fn connected(paths: Paths, vault: Arc<Memory>) -> App {
    input(&paths);
    let mut app = build(paths, vault);
    for id in ["codex", "claude"] {
        app.dispatch(Action::SelectProvider(id.into())).unwrap();
        app.dispatch(Action::Connect(id.into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Providers))
            .unwrap();
    }
    app
}

fn check_order(app: &App, ids: [&str; 2]) {
    let state = app.render();
    let expected = ids.map(str::to_owned);
    assert_eq!(state.added_providers.as_deref(), Some(&expected[..]));
    assert_eq!(
        state
            .rows
            .iter()
            .filter_map(|row| match &row.action {
                Some(Action::SelectProvider(id)) => Some(id.as_str()),
                _ => None,
            })
            .take(2)
            .collect::<Vec<_>>(),
        ids
    );
    assert_eq!(state.rings.len(), ids.len());
    for (ring, id) in state.rings.iter().zip(ids) {
        assert_eq!(ring.id, id);
        assert_eq!(ring.card.account, Some(Action::OpenAccounts(id.into())));
    }
    let snapshot = contract::read_snapshot(&app.paths.snapshot, Profile::Mac).unwrap();
    assert_eq!(
        snapshot
            .providers
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        ids
    );
}

#[test]
fn mac_ring_refresh_rechecks_provider_and_account_before_starting_a_job() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(paths(&dir, Profile::Mac), Arc::default());
    let busy = |app: &App, id: &str| {
        let s = &app.services[id];
        s.busy() || s.local_job.busy()
    };
    let action = app.render().rings[0].card.refresh.clone().unwrap();
    let scope = app.notch_scope("codex").unwrap();
    for invalid in [
        "ring-refresh/codex".to_owned(),
        format!("ring-refresh/claude/{scope}"),
        format!("ring-refresh/codex/{scope}/extra"),
    ] {
        command(&mut app, &invalid);
        assert!(!busy(&app, "codex") && !busy(&app, "claude"));
    }
    app.prefs.visible = false;
    app.dispatch(action.clone()).unwrap();
    assert!(!busy(&app, "codex"));
    app.prefs.visible = true;
    app.prefs.monitors.get_mut("codex").unwrap().paused = true;
    app.dispatch(action.clone()).unwrap();
    assert!(!busy(&app, "codex"));
    app.prefs.monitors.get_mut("codex").unwrap().paused = false;
    app.reset_activity();
    pump(&mut app);
    app.dispatch(action).unwrap();
    assert!(!busy(&app, "codex"));
    let fresh = app.render().rings[0].card.refresh.clone().unwrap();
    app.dispatch(fresh).unwrap();
    assert!(busy(&app, "codex") && !busy(&app, "claude"));
    pump(&mut app);
    assert!(app.stop());
}

#[test]
fn mac_provider_reorder_restores_list_notch_and_account_actions_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let vault = Arc::default();
    let mut app = connected(paths.clone(), Arc::clone(&vault));
    check_order(&app, ["codex", "claude"]);
    // Moving the first down and moving the second up reach the same result.
    for (key, ids) in [
        ("reorder/codex/claude", ["claude", "codex"]),
        ("reorder/codex/claude", ["codex", "claude"]),
        ("reorder/claude/codex", ["claude", "codex"]),
    ] {
        command(&mut app, key);
        check_order(&app, ids);
    }
    assert!(app.stop());
    drop(app);
    let mut app = build(paths, vault);
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Providers))
        .unwrap();
    check_order(&app, ["claude", "codex"]);
    assert!(app.stop());
}

#[test]
fn mac_provider_diagnostics_share_scan_export_and_log_source_with_common_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(paths(&dir, Profile::Mac), Arc::default());
    // Model an inaccessible source alongside the log read by the worker.
    let stats = app.stats.get_mut("codex").unwrap();
    assert!(stats.scanned && stats.files == 1 && stats.events > 0);
    stats.unavailable = 2;
    stats.size_bytes = 1_572_864;
    pump(&mut app);
    for id in ["codex", "claude"] {
        app.dispatch(Action::SelectProvider(id.into())).unwrap();
        command(&mut app, "expand/storage");
        let shortcut = app
            .render()
            .rows
            .into_iter()
            .find(|row| row.title == "Device diagnostics")
            .unwrap();
        app.dispatch(shortcut.action.unwrap()).unwrap();
        let via_provider = app.render();
        assert_eq!(via_provider.section, Section::Diagnostics);
        let rows = via_provider.rows;
        let name = contract::provider(id).unwrap().display_name();
        let summary = rows.iter().find(|r| r.title == name).unwrap();
        assert_eq!(summary.detail, shortcut.detail);
        assert_eq!(
            summary.action,
            Some(Action::Command(format!("records-collapse/{id}")))
        );
        let methods = rows.iter().find(|r| r.title == "Data sources").unwrap();
        assert_eq!(methods.detail, "Codex · app-server\nClaude · statusLine");
        if id == "codex" {
            assert!(summary.detail.starts_with("1 file at last scan"));
            assert!(summary.detail.ends_with("1.5 MiB"));
            assert!(
                rows.iter()
                    .any(|r| r.title == "Unreadable sources" && r.detail.starts_with("2 · "))
            );
            for name in ["First · latest", "Source checked", "CLI snapshot exported"] {
                assert!(
                    rows.iter().any(|r| r.title == name
                        && !r.detail.is_empty()
                        && !r.detail.contains('—')),
                    "{name}"
                );
            }
        }
        assert!(rows.iter().any(|r| r.title == "Log source"));
        app.dispatch(Action::OpenSection(Section::Providers))
            .unwrap();
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        assert_eq!(app.render().rows, rows);
    }
    assert!(app.stop());
}

fn row_detail(frame: &DesktopState, id: &str) -> String {
    frame
        .rows
        .iter()
        .find(|row| row.action == Some(Action::SelectProvider(id.into())))
        .expect("provider list row")
        .detail
        .clone()
}

#[test]
fn paired_sharing_is_disclosed_before_add_or_connect_only() {
    use coderim_presentation::provider::Status;
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    let original = app.prefs.clone();
    app.usage.failed_add = Some("codex".into());
    for (ko, cue, paid) in [
        (false, "Adds this service to iPhone sharing.", "billable"),
        (true, "iPhone 공유 대상에 추가됩니다.", "유료"),
    ] {
        app.prefs.ko = ko;
        app.selected = None;
        app.prefs.mobile_paired = false;
        let before = app.render().provider_choices;
        app.prefs.mobile_paired = true;
        let paired = app.render().provider_choices;
        assert!(paired.iter().any(|c| c.status == Status::SaveFailed));
        assert!(paired.iter().any(|c| c.status == Status::Ready));
        for (unpaired, choice) in before.iter().zip(&paired) {
            assert!(!unpaired.detail.contains(cue));
            assert_eq!(choice.status, unpaired.status);
            assert!(choice.detail.starts_with(&unpaired.detail));
            assert_eq!(
                choice.detail.ends_with(cue),
                matches!(choice.status, Status::Ready | Status::SaveFailed)
            );
        }
        for id in ["codex", "claude", "bedrock"] {
            app.selected = Some(id.into());
            for linked in [false, true] {
                app.prefs.mobile_paired = linked;
                let row = app
                    .render()
                    .rows
                    .into_iter()
                    .find(|r| r.action == Some(Action::Connect(id.into())))
                    .unwrap();
                assert_eq!(row.detail.ends_with(cue), linked);
                if id == "bedrock" {
                    assert!(row.detail.contains(paid));
                }
            }
        }
    }
    assert!(app.services.is_empty());
    app.prefs = original;
    assert!(app.stop());
}

#[test]
fn reconnect_describes_the_retained_local_source_choices() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    let original = app.prefs.clone();
    app.prefs.disconnect("codex").unwrap();
    app.selected = Some("codex".into());
    for (usage, limits, detail) in [
        (true, true, "Read local usage logs and account limits."),
        (true, false, "Collect device usage only."),
        (false, true, "Check account limits only."),
        (false, false, "Device usage and account limits stay off."),
    ] {
        app.prefs.collection_disabled = (!usage).then(|| "codex".into()).into_iter().collect();
        app.prefs.limits_disabled = (!limits).then(|| "codex".into()).into_iter().collect();
        assert!(app.render().rows.iter().any(|row| {
            row.action == Some(Action::Connect("codex".into())) && row.detail == detail
        }));
    }
    app.prefs = original;
    assert!(app.stop());
}

#[test]
fn device_only_setup_is_explicit_before_the_first_check_even_when_paired() {
    for (id, ko) in [("codex", false), ("claude", true)] {
        let dir = tempfile::tempdir().unwrap();
        let fixture = paths(&dir, Profile::Mac);
        input(&fixture);
        let mut app = build(fixture.clone(), Arc::default());
        app.prefs.ko = ko;
        app.prefs.mobile_paired = true;
        app.prefs.save(&fixture.root).unwrap();
        app.dispatch(Action::SelectProvider(id.into())).unwrap();
        let only = Action::Command(format!("connect-device/{id}"));
        let both = Action::Connect(id.into());
        let rows = app.render().rows;
        let choices: Vec<_> = rows
            .iter()
            .filter(|r| r.action.as_ref().is_some_and(|a| a == &only || a == &both))
            .collect();
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].action.as_ref(), Some(&only));
        assert!(choices[0].title.contains(if ko {
            "기기 사용량만"
        } else {
            "Device usage only"
        }));
        assert!(choices[1].title.contains(if ko {
            "계정 한도"
        } else {
            "account limits"
        }));
        let verbs = if ko {
            ["기록만 사용", "한도도 조회"]
        } else {
            ["Use logs only", "Include limits"]
        };
        for (row, verb) in choices.into_iter().zip(verbs) {
            assert!(row.detail.contains("iPhone"));
            assert_eq!(row.button_title(ko), verb);
        }
        assert!(app.services.is_empty());
        app.dispatch(only.clone()).unwrap();
        assert!(!app.services[id].busy());
        pump(&mut app);
        let (stored, _) = Settings::load(&fixture.root).unwrap();
        assert!(stored.collects(id) && !stored.allows_limits(id));
        assert!(!stored.monitors[id].account_history);
        assert!(stored.monitors[id].selected.is_none() && stored.mobile_paired);
        assert!(app.services[id].provider.limits.updated_at.is_none());
        if id == "codex" {
            assert!(app.stats[id].events > 0);
        }
        let toggle = Action::Command(format!("local-limits/{id}"));
        assert!(
            app.render()
                .rows
                .iter()
                .any(|row| row.action.as_ref() == Some(&toggle))
        );
        app.dispatch(toggle).unwrap();
        pump(&mut app);
        assert!(app.services[id].provider.limits.updated_at.is_some());
        app.dispatch(only).unwrap();
        assert!(app.prefs.allows_limits(id));
        assert!(app.stop());
    }
}

#[test]
fn device_setup_only_runs_for_the_open_mac_provider() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = build(paths(&dir, profile), Arc::default());
        app.dispatch(Action::SelectProvider("codex".into()))
            .unwrap();
        command(&mut app, "connect-device/claude");
        assert!(app.services.is_empty());
        if profile == Profile::Windows {
            command(&mut app, "connect-device/codex");
            assert!(app.services.is_empty());
        }
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        assert!(app.prefs.allows_limits("codex"));
        assert!(app.services["codex"].provider.limits.updated_at.is_some());
        assert!(app.stop());
    }
}

#[test]
fn saving_the_codex_path_before_connecting_does_not_opt_in_to_limits() {
    for command_id in ["set/codex_path", "edit-connection"] {
        let dir = tempfile::tempdir().unwrap();
        let fixture = paths(&dir, Profile::Mac);
        let mut app = build(fixture.clone(), Arc::default());
        app.dispatch(Action::SelectProvider("codex".into()))
            .unwrap();
        command(&mut app, "expand/connection");
        command(&mut app, command_id);
        let request = app.render().request.unwrap();
        let serial = request.serial;
        let path = "/synthetic/bin/codex".to_string();
        let reply = if command_id == "edit-connection" {
            assert!(
                matches!(request.effect, Effect::Connection { detail, fields, .. }
                if detail.contains("full path") && fields.len() == 1 && !fields[0].1)
            );
            Reply::Fields(vec![path])
        } else {
            assert!(matches!(
                request.effect,
                Effect::ChoosePath {
                    directory: false,
                    ..
                }
            ));
            Reply::Text(path)
        };
        app.dispatch(Action::Reply(serial, reply)).unwrap();
        assert!(app.services.is_empty());
        let (saved, _) = Settings::load_for(&fixture.root, Profile::Mac).unwrap();
        assert!(saved.monitors["codex"].fields.contains("codex_path"));
        assert!(!saved.allows_limits("codex"));
        assert!(
            app.render()
                .rows
                .iter()
                .any(|r| r.action == Some(Action::Command("erase/codex_path".into())))
        );
        assert!(!rendered(&app).contains("/synthetic/bin/codex"));
        app.dispatch(Action::OpenSection(Section::Providers))
            .unwrap();
        assert!(app.render().provider_choices.iter().any(|choice|
            choice.id == "codex" && choice.detail == "Collect device usage only."));
        command(&mut app, "picker-add/codex");
        assert!(!app.services["codex"].busy());
        pump(&mut app);
        assert!(!app.prefs.allows_limits("codex"));
        assert!(app.stop());
    }
}

#[test]
fn local_setup_keeps_the_choices_and_auto_detection_above_optional_settings() {
    let has = |screen: &DesktopState, key: &str| {
        screen
            .rows
            .iter()
            .any(|row| row.action == Some(Action::Command(key.into())))
    };
    for ko in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = build(paths(&dir, Profile::Mac), Arc::default());
        app.prefs.ko = ko;
        app.prefs.save(&app.paths.root).unwrap();
        app.local_profiles.lookup = Some(|_| Err(Failure::NeedsAuth));
        for (id, disclosure) in [("codex", "connection"), ("claude", "statusline")] {
            app.dispatch(Action::SelectProvider(id.into())).unwrap();
            pump(&mut app);
            let first = app.render();
            assert!(has(&first, &format!("connect-device/{id}")));
            assert!(
                first
                    .rows
                    .iter()
                    .any(|r| r.action == Some(Action::Connect(id.into())))
            );
            let detect = first
                .rows
                .iter()
                .position(|r| r.action == Some(Action::Command(format!("auto-detect/{id}"))))
                .unwrap();
            assert_eq!(first.form.switches.get(&detect), Some(&true));
            let show = format!("expand/{disclosure}");
            assert!(has(&first, &show));
            for key in [
                "edit-connection",
                "set/codex_path",
                "claude-hook",
                "claude-replace",
                "claude-remove",
            ] {
                assert!(!has(&first, key), "{key}");
            }
            command(&mut app, &show);
            let open = app.render();
            if id == "codex" {
                assert!(has(&open, "set/codex_path"));
                assert!(has(&open, "edit-connection"));
                assert!(!has(&open, "erase/codex_path"));
                assert!(!open.rows.iter().any(|r| r.detail.starts_with("0 / 1")));
            } else {
                assert!(has(&open, "claude-hook"));
                assert!(has(&open, "expand/statusline-management"));
                assert!(!has(&open, "claude-replace") && !has(&open, "claude-remove"));
                command(&mut app, "expand/statusline-management");
                for key in ["claude-replace", "claude-remove"] {
                    assert!(has(&app.render(), key));
                    command(&mut app, key);
                    assert!(matches!(
                        app.pending,
                        Some(Pending::ReplaceHook | Pending::RemoveHook)
                    ));
                    command(&mut app, "cancel");
                    assert!(!app.hook_busy);
                }
            }
            command(&mut app, &format!("collapse/{disclosure}"));
            assert_eq!(app.render().rows, first.rows);
        }
        assert!(app.services.is_empty());
        assert!(app.stop());
    }
}

#[test]
fn claude_limit_recovery_shows_connect_and_leaves_replacement_for_review() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = build(paths(&dir, profile), Arc::default());
        app.fetch = |_| Err(Failure::Waiting);
        app.dispatch(Action::SelectProvider("claude".into()))
            .unwrap();
        app.dispatch(Action::Connect("claude".into())).unwrap();
        pump(&mut app);
        let rows = app.render().rows;
        let visible = |key: &str| {
            rows.iter()
                .any(|r| r.action == Some(Action::Command(key.into())))
        };
        assert!(visible("claude-hook"));
        assert_eq!(
            visible("expand/statusline-management"),
            profile == Profile::Mac
        );
        for key in ["claude-replace", "claude-remove"] {
            assert_eq!(visible(key), profile == Profile::Windows);
        }
        assert!(app.stop());
    }
}

#[test]
fn local_usage_does_not_show_account_failures_or_stale_limits_as_current() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(paths(&dir, Profile::Mac), Arc::default());
    let original = app.prefs.clone();
    assert!(row_detail(&app.render(), "codex").contains("60%"));
    app.prefs.limits_disabled.push("codex".into());
    app.services.get_mut("codex").unwrap().failure = Some(Failure::NeedsAuth);
    for (ko, usage, off, paused) in [
        (
            false,
            "Device usage only · Account limits off",
            "Device usage and account limits off",
            "Paused",
        ),
        (
            true,
            "기기 사용량만 표시 · 계정 한도 조회 꺼짐",
            "기기 사용량 수집 및 계정 한도 조회 꺼짐",
            "일시 정지",
        ),
    ] {
        app.prefs.ko = ko;
        let frame = app.render();
        assert_eq!(row_detail(&frame, "codex"), usage);
        assert!(row_detail(&frame, "claude").contains("60%"));
        let choice = frame
            .provider_choices
            .iter()
            .find(|c| c.id == "codex")
            .unwrap();
        assert!(choice.is_added() && choice.detail.contains(usage) && choice.retry.is_none());
        app.prefs.collection_disabled.push("codex".into());
        assert_eq!(row_detail(&app.render(), "codex"), off);
        app.prefs.collection_disabled.pop();
        app.prefs.monitors.get_mut("codex").unwrap().paused = true;
        assert_eq!(row_detail(&app.render(), "codex"), paused);
        app.prefs.monitors.get_mut("codex").unwrap().paused = false;
    }
    app.prefs = original;
    assert!(app.stop());
}

#[test]
fn local_identity_is_limited_to_the_monitored_list_row_and_honors_profile_selection() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    fs::create_dir_all(&fixture.codex).unwrap();
    fs::write(
        fixture.codex.join("identity.mock"),
        "a-device@example.invalid",
    )
    .unwrap();
    let mut app = build(fixture, Arc::default());
    app.probe = probe_fixture;
    app.local_profiles.lookup = Some(|r| probe_fixture(r).map(providers::LocalSignIn::Account));
    app.discover_profile(Source::Codex, Duration::ZERO);
    pump(&mut app);
    let frame = app.render();
    let reading = row_detail(&frame, "codex");
    assert!(reading.contains("Device usage only"));
    assert!(reading.contains("This Mac · a-device@example.invalid · Private Team"));
    assert!(
        frame
            .provider_choices
            .iter()
            .all(|choice| !choice.detail.contains("@example.invalid"))
    );
    assert!(!format!("{frame:?}").contains("@example.invalid"));
    let original = app.prefs.clone();
    let key = "saved-profile".to_string();
    app.prefs.monitors.get_mut("codex").unwrap().selected = Some(key.clone());
    app.catalog
        .names
        .insert("codex".into(), (key, "b-selected@example.invalid".into()));
    let selected = row_detail(&app.render(), "codex");
    assert!(selected.contains("b-selected@example.invalid"));
    assert!(!selected.contains("a-device") && !selected.contains("This Mac"));
    app.prefs = original;
    app.catalog.names.remove("codex");
    app.dispatch(Action::Search("a-device@example.invalid".into()))
        .unwrap();
    assert!(
        app.render()
            .rows
            .iter()
            .all(|row| !matches!(row.action, Some(Action::SelectProvider(_))))
    );
    assert!(app.stop());
}

#[test]
fn localized_alias_filters_match_catalog_and_keep_hidden_reorder_slots_fixed() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    for id in ["ollama-local", "codex", "ollama"] {
        app.dispatch(Action::Connect(id.into())).unwrap();
    }
    app.dispatch(Action::OpenSection(Section::Providers))
        .unwrap();
    pump(&mut app);
    for (query, id) in [
        ("Z.ai", "glm"),
        ("Chat GPT", "codex"),
        ("클로드 코드", "claude"),
        ("Gemini CLI", "gemini-cli"),
        ("팩토리", "factory"),
        ("올라마", "ollama-local"),
    ] {
        app.dispatch(Action::Search(query.into())).unwrap();
        assert!(!row_detail(&app.render(), id).is_empty());
    }
    command(&mut app, "reorder/ollama/ollama-local");
    assert_eq!(app.prefs.ordered, ["ollama", "codex", "ollama-local"]);
    command(&mut app, "reorder/ollama/codex");
    assert_eq!(app.prefs.ordered, ["ollama", "codex", "ollama-local"]);
    assert!(app.stop());
}

#[test]
fn history_opt_in_remains_visible_when_limits_and_device_usage_are_off() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(paths(&dir, Profile::Mac), Arc::default());
    let original = app.prefs.clone();
    app.prefs.limits_disabled.push("codex".into());
    app.services.get_mut("codex").unwrap().account_consent = true;
    for (ko, incomplete, both, only) in [
        (
            false,
            "Finish ChatGPT history setup",
            "Device usage and ChatGPT history",
            "ChatGPT history only",
        ),
        (
            true,
            "ChatGPT 이력 설정 필요",
            "기기 사용량 및 ChatGPT 이력",
            "ChatGPT 이력만 표시",
        ),
    ] {
        app.prefs.ko = ko;
        app.prefs.visible = true;
        for (configured, device, title) in [
            (false, false, incomplete),
            (true, true, both),
            (true, false, only),
        ] {
            let monitor = app.prefs.monitor("codex").unwrap();
            monitor.fields.clear();
            if configured {
                monitor
                    .fields
                    .extend(["profile_token".to_owned(), "profile_account".to_owned()]);
            }
            app.prefs.collection_disabled = if device { vec![] } else { vec!["codex".into()] };
            app.section = Section::Providers;
            let frame = app.render();
            assert!(row_detail(&frame, "codex").contains(title));
            assert!(
                frame
                    .provider_choices
                    .iter()
                    .any(|c| c.id == "codex" && c.detail.contains(title))
            );
            let ring = frame.rings.iter().find(|r| r.id == "codex").unwrap();
            assert_eq!(ring.state, title);
            assert!(ring.used_percent.is_none() && ring.card.limits.is_empty());
            assert_eq!(ring.card.refresh.is_some(), configured || device);
            if !device {
                assert!(ring.card.device_tokens.is_none());
                app.section = Section::General;
                let setup = Action::SelectProvider("codex".into());
                assert!(
                    app.render()
                        .rows
                        .iter()
                        .any(|r| r.detail == title && r.action == Some(setup.clone()))
                );
                app.dispatch(setup).unwrap();
                let detail = app.render();
                assert!(app.catalog.focus_history);
                let index = |key: &str| {
                    detail
                        .rows
                        .iter()
                        .position(|r| r.action == Some(Action::Command(key.into())))
                        .unwrap()
                };
                assert!(index("history-consent") < index("local-limits/codex"));
                assert_eq!(
                    detail.settings_back(),
                    Some(Action::OpenSection(Section::General))
                );
                assert!(detail.rows[1].detail.contains("ChatGPT"));
                app.dispatch(detail.settings_back().unwrap()).unwrap();
            }
        }
    }
    app.prefs = original;
    assert!(app.stop());
}
