//! Real engine projections with only synthetic logins and session data.
use super::*;

fn settings(dir: &tempfile::TempDir) -> App {
    let p = paths(dir, Profile::Mac);
    let mut app = build(p.clone(), Arc::default());
    app.prefs.ko = false;
    app.prefs.save(&p.root).unwrap();
    app.local_profiles.lookup = Some(|r| probe_fixture(r).map(providers::LocalSignIn::Account));
    app.probe = probe_fixture;
    fs::create_dir_all(&p.codex).unwrap();
    fs::write(p.codex.join("identity.mock"), "a@example.invalid").unwrap();
    input(&p);
    app.start();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    app
}

fn command_index(frame: &DesktopState, key: &str) -> Option<usize> {
    frame
        .rows
        .iter()
        .position(|row| row.action == Some(Action::Command(key.into())))
}

#[test]
fn bilingual_general_search_is_private_and_preserves_hidden_control_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = settings(&dir);
    assert!(app.render().can_search());
    assert!(command_index(&app.render(), "cached").is_none());
    let original = app.prefs.clone();
    for query in ["캐시 입력", "cached input", "캐시입력", "cached-input"] {
        app.dispatch(Action::Search(query.into())).unwrap();
        let frame = app.render();
        assert_eq!(frame.rows.len(), 1);
        assert_eq!(command_index(&frame, "cached"), Some(0));
        assert_eq!(frame.form.switches.get(&0), Some(&app.prefs.cached));
        assert!(frame.form.menus.is_empty() && frame.form.groups.contains_key(&0));
    }
    for query in ["a@example.invalid", "Private Team", "nonexistent"] {
        app.dispatch(Action::Search(query.into())).unwrap();
        let frame = app.render();
        assert_eq!(frame.rows.len(), 1);
        assert_eq!(frame.rows[0].title, "No matching settings");
        assert!(frame.form.groups.is_empty() && frame.form.switches.is_empty());
        assert!(frame.rows[0].action.is_none());
    }
    app.dispatch(Action::Search("새로고침 주기".into()))
        .unwrap();
    let frame = app.render();
    let i = command_index(&frame, "cadence").unwrap();
    assert!(frame.form.menus.contains_key(&i));
    assert!(frame.form.switches.is_empty());
    assert_eq!(app.prefs, original);
    assert!(app.expanded_settings.is_empty());
    app.dispatch(Action::Search("캐시".into())).unwrap();
    app.dispatch(app.render().rows[0].action.clone().unwrap())
        .unwrap();
    assert_ne!(app.prefs.cached, original.cached);
    app.dispatch(Action::Search(String::new())).unwrap();
    assert!(command_index(&app.render(), "cached").is_none());
    assert!(app.expanded_settings.is_empty() && app.selection.search.is_empty());
    assert!(app.stop());
}

#[test]
fn provider_shortcut_restores_general_search_and_usage_history_has_an_explicit_target() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = settings(&dir);
    let original = app.prefs.clone();
    app.dispatch(Action::Search("코덱스 한도".into())).unwrap();
    let result = app.render();
    assert_eq!(result.rows.len(), 1);
    let open = result.rows[0].action.clone().unwrap();
    assert_eq!(open, Action::SelectProvider("codex".into()));
    app.dispatch(open).unwrap();
    let details = app.render();
    assert!(!details.can_search() && details.search.is_empty());
    assert_eq!(
        details.settings_back(),
        Some(Action::OpenSection(Section::General))
    );
    app.dispatch(details.settings_back().unwrap()).unwrap();
    assert_eq!(app.search, "코덱스 한도");
    for query in ["ChatGPT 이력", "Codex history", "코덱스 계정 이력"] {
        app.dispatch(Action::Search(query.into())).unwrap();
        let results = app.render();
        assert_eq!(results.rows.len(), 1);
        app.dispatch(results.rows[0].action.clone().unwrap())
            .unwrap();
        let focused = app.render();
        assert!(
            command_index(&focused, "history-consent").unwrap()
                < command_index(&focused, "local-limits/codex").unwrap()
        );
        assert!(command_index(&focused, "expand/history").is_none());
        app.dispatch(focused.settings_back().unwrap()).unwrap();
        assert_eq!(app.search, query);
    }
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    pump(&mut app);
    assert!(app.search.is_empty() && app.selection.search.is_empty());
    command(&mut app, "overview-history/setup");
    let focused = app.render();
    assert_eq!(
        focused.settings_back(),
        Some(Action::OpenSection(Section::Usage))
    );
    assert!(
        command_index(&focused, "history-consent").unwrap()
            < command_index(&focused, "local-limits/codex").unwrap()
    );
    assert!(command_index(&focused, "expand/history").is_none());
    app.dispatch(focused.settings_back().unwrap()).unwrap();
    pump(&mut app);
    assert!(app.render().usage.unwrap().tabs[0].selected);
    assert_eq!(app.prefs, original);
    assert!(app.stop());
}

#[test]
fn global_analytics_controls_warn_about_title_sharing_and_stay_separate_from_connections() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = settings(&dir);
    app.prefs.mobile_paired = true;
    app.prefs.mobile_titles = true;
    app.prefs.save(&app.paths.root).unwrap();
    command(&mut app, "expand/advanced");
    assert!(command_index(&app.render(), "sessions").is_some());
    assert!(rendered(&app).contains("also shares task titles"));
    app.dispatch(Action::Search("세션".into())).unwrap();
    assert!(rendered(&app).contains("also shares task titles"));
    app.dispatch(Action::SelectProvider("codex".into()))
        .unwrap();
    let detail = app.render();
    for key in [
        "sessions",
        "detail",
        "projects",
        "clear/codex",
        "edit-connection",
    ] {
        assert!(command_index(&detail, key).is_none());
    }
    for key in ["expand/storage", "expand/connection", "expand/history"] {
        assert!(command_index(&detail, key).is_some());
        command(&mut app, key);
    }
    let full = app.render();
    for key in [
        "clear/codex",
        "history-consent",
        "collapse/storage",
        "collapse/connection",
    ] {
        assert!(command_index(&full, key).is_some(), "{key}");
    }
    app.prefs.mobile_paired = false;
    app.prefs.mobile_titles = false;
    app.prefs.save(&app.paths.root).unwrap();
    command(&mut app, "pause/codex");
    pump(&mut app);
    assert!(!app.prefs.collects("codex") && !app.prefs.allows_limits("codex"));
    assert!(command_index(&app.render(), "retry").is_none());
    assert!(app.stop());
}

#[test]
fn the_visible_general_shortcut_names_are_searchable_in_either_language() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = settings(&dir);
    fs::create_dir_all(&app.paths.claude).unwrap();
    fs::write(app.paths.claude.join("identity.mock"), "b@example.invalid").unwrap();
    app.discover_profile(Source::Claude, Duration::ZERO);
    pump(&mut app);
    for ko in [true, false] {
        app.prefs.ko = ko;
        for (query, id) in [
            ("코덱스 사용량", "codex"),
            ("클로드 사용량 보기", "claude"),
            ("Codex view usage", "codex"),
            ("Claude accounts", "claude"),
            ("codex 계정관리", "codex"),
            ("Claude 로그인", "claude"),
        ] {
            app.dispatch(Action::Search(query.into())).unwrap();
            let page = app.render();
            assert_eq!(page.rows.len(), 1, "{query}");
            assert_eq!(
                page.rows[0].action,
                Some(Action::OpenAccounts(id.into())),
                "{query}"
            );
        }
        app.dispatch(Action::Search("계정 관리".into())).unwrap();
        for id in ["codex", "claude"] {
            assert_eq!(
                app.render()
                    .rows
                    .iter()
                    .filter(|r| r.action == Some(Action::OpenAccounts(id.into())))
                    .count(),
                1
            );
        }
        app.dispatch(Action::Search("a@example.invalid".into()))
            .unwrap();
        assert!(app.render().rows[0].action.is_none());
    }
    assert!(app.stop());
}

#[test]
fn both_sources_disabled_offer_settings_once_and_keep_the_login_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = settings(&dir);
    app.dispatch(Action::SelectProvider("codex".into()))
        .unwrap();
    command(&mut app, "pause/codex");
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    let frame = app.render();
    let row = frame.rows.iter().find(|r| r.title == "Codex").unwrap();
    assert_eq!(row.action, Some(Action::SelectProvider("codex".into())));
    assert_eq!(row.detail, "Device usage and account limits off");
    assert!(!rendered(&app).contains("a@example.invalid"));
    app.dispatch(Action::Search("codex".into())).unwrap();
    assert_eq!(
        app.render()
            .rows
            .iter()
            .filter(|r| r.action == Some(Action::SelectProvider("codex".into())))
            .count(),
        1
    );
    assert!(app.stop());
}

#[test]
fn detection_shortcut_rechecks_local_profiles_without_enabling_account_requests() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = settings(&dir);
    fs::write(app.paths.codex.join("identity.mock"), "b@example.invalid").unwrap();
    for query in ["로컬 감지", "check again", "detect sign-ins"] {
        app.dispatch(Action::Search(query.into())).unwrap();
        assert!(
            command_index(&app.render(), "detect-local").is_some(),
            "{query}"
        );
    }
    let before = app.prefs.clone();
    command(&mut app, "detect-local");
    pump(&mut app);
    assert_eq!(app.prefs, before);
    assert_eq!(
        app.local_profiles.identity("codex").unwrap().label,
        "b@example.invalid"
    );
    assert!(!app.prefs.allows_limits("codex"));
    assert!(app.stop());
}

#[test]
fn empty_general_explains_automatic_detection_only_for_eligible_tools() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    app.local_profiles.lookup = Some(|r| probe_fixture(r).map(providers::LocalSignIn::Account));
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    pump(&mut app);
    for (ko, automatic, manual, off) in [
        (true, "자동으로 감지", "다시 확인", "자동 감지 꺼짐"),
        (
            false,
            "automatically detects",
            "check again",
            "Automatic detection off",
        ),
    ] {
        app.prefs.ko = ko;
        for cadence in [Cadence::Automatic, Cadence::Every5m, Cadence::Manual] {
            app.prefs.cadence = cadence;
            for (codex, claude) in [(true, true), (true, false), (false, true), (false, false)] {
                app.prefs.detection_disabled = [("codex", codex), ("claude", claude)]
                    .into_iter()
                    .filter_map(|(id, enabled)| (!enabled).then_some(id.into()))
                    .collect();
                let page = app.render();
                let check = command_index(&page, "detect-local");
                assert_eq!(check.is_some(), codex || claude);
                if let Some(i) = check {
                    let hint = &page.rows[i].detail;
                    assert_eq!(hint.contains("Codex"), codex);
                    assert_eq!(hint.contains("Claude Code"), claude);
                    assert_eq!(hint.contains(automatic), cadence != Cadence::Manual);
                    assert_eq!(hint.contains(manual), cadence == Cadence::Manual);
                } else {
                    assert!(page.rows.iter().any(|r| r.title == off));
                }
                for id in &app.prefs.detection_disabled {
                    assert!(page.rows.iter().any(|r| {
                        r.action == Some(Action::SelectProvider(id.clone())) && r.detail == off
                    }));
                }
            }
        }
    }
    assert!(app.services.is_empty());
    assert!(app.stop());
}

#[test]
fn reconnect_search_opens_setup_without_restoring_detection_or_monitoring() {
    for another_service in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = settings(&dir);
        if another_service {
            fs::create_dir_all(&app.paths.claude).unwrap();
            fs::write(app.paths.claude.join("identity.mock"), "b@example.invalid").unwrap();
            app.discover_profile(Source::Claude, Duration::ZERO);
            pump(&mut app);
        }
        let setup = Action::SelectProvider("codex".into());
        app.dispatch(setup.clone()).unwrap();
        app.dispatch(Action::Disconnect("codex".into())).unwrap();
        app.dispatch(Action::OpenSection(Section::General)).unwrap();
        pump(&mut app);
        assert_eq!(app.services.contains_key("claude"), another_service);
        for (ko, detail) in [
            (true, "설정에서 직접 연결"),
            (false, "Open settings to connect"),
        ] {
            app.prefs.ko = ko;
            let before = app.prefs.clone();
            for query in [
                "코덱스 다시 연결",
                "코덱스 재연결",
                "코덱스 자동 감지",
                "reconnect Codex",
                "Codex automatic detection",
            ] {
                app.dispatch(Action::Search(query.into())).unwrap();
                let results = app.render();
                assert_eq!(results.rows.len(), 1, "{query}");
                assert_eq!(results.rows[0].action.as_ref(), Some(&setup));
                assert!(results.rows[0].detail.contains(detail));
            }
            app.dispatch(setup.clone()).unwrap();
            let detail = app.render();
            assert!(
                detail
                    .rows
                    .iter()
                    .any(|r| r.action == Some(Action::Connect("codex".into())))
            );
            assert!(command_index(&detail, "auto-detect/codex").is_none());
            app.dispatch(detail.settings_back().unwrap()).unwrap();
            pump(&mut app);
            assert_eq!(app.prefs, before);
            assert!(!app.may_detect_new("codex") && !app.services.contains_key("codex"));
        }
        assert!(app.stop());
    }
}

#[test]
fn setup_and_collection_terms_find_each_matching_local_service_without_registration() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    app.local_profiles.lookup = Some(|r| probe_fixture(r).map(providers::LocalSignIn::Account));
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    pump(&mut app);
    let original = app.prefs.clone();
    for ko in [true, false] {
        app.prefs.ko = ko;
        for (query, ids) in [
            ("클로드", &["claude"][..]),
            ("Claude setup", &["claude"]),
            ("코덱스 설정", &["codex"]),
            ("codex collect", &["codex"]),
            ("기기에서 사용량 수집", &["codex", "claude"]),
            ("계정 한도 조회", &["codex", "claude"]),
            ("Collect device usage", &["codex", "claude"]),
            ("Check account limits", &["codex", "claude"]),
        ] {
            app.dispatch(Action::Search(query.into())).unwrap();
            for id in ids {
                assert_eq!(
                    app.render()
                        .rows
                        .iter()
                        .filter(|row| row.action == Some(Action::SelectProvider((*id).into())))
                        .count(),
                    1,
                    "query {query}, id {id}, ko {ko}"
                );
            }
        }
    }
    app.prefs.ko = original.ko;
    assert!(app.prefs == original && app.services.is_empty());
    assert!(app.stop());
}

#[test]
fn pending_deletion_general_shortcut_leads_to_recovery_without_switching_service() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = settings(&dir);
    app.incomplete_clear.insert("codex".into());
    let recovery = Action::OpenSection(Section::Diagnostics);
    let state = app.render();
    let target = state.rows.iter().find(|row| row.title == "Codex").unwrap();
    assert_eq!(target.action, Some(recovery.clone()));
    assert!(target.detail.contains("interrupted"));
    assert!(
        !state
            .rows
            .iter()
            .any(|row| row.action == Some(Action::OpenAccounts("codex".into())))
    );
    app.dispatch(recovery).unwrap();
    assert!(command_index(&app.render(), "clear/codex").is_some());
    assert!(app.pending.is_none());
    app.incomplete_clear.clear();
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    assert!(
        app.render()
            .rows
            .iter()
            .any(|r| r.action == Some(Action::OpenAccounts("codex".into())))
    );
    assert!(app.stop());
}
