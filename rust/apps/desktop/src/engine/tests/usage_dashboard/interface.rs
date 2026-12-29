use super::*;
#[test]
fn two_picker_additions_keep_search_and_detail_selection() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    app.dispatch(Action::OpenSection(Section::Providers))
        .unwrap();
    app.dispatch(Action::Search("ollama".into())).unwrap();
    for id in ["codex", "ollama-local"] {
        command(&mut app, &format!("picker-add/{id}"));
        pump(&mut app);
        assert!(app.services.contains_key(id), "{id}");
        assert!(app.selected.is_none());
        assert_eq!(app.search, "ollama");
        command(&mut app, &format!("picker-add/{id}"));
    }
    assert_eq!(app.prefs.ordered.len(), 2);
    assert!(app.stop());
}

#[test]
fn picker_starts_with_device_usage_and_keeps_the_first_service_in_usage() {
    use coderim_presentation::provider::Status;
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    app.prefs.mobile_paired = true;
    app.prefs.save(&app.paths.root).unwrap();
    for id in ["claude", "codex"] {
        let choice = app
            .render()
            .provider_choices
            .into_iter()
            .find(|c| c.id == id)
            .unwrap();
        assert_eq!(choice.status, Status::Ready);
        assert!(choice.detail.contains("Collect device usage only."));
        assert!(choice.detail.contains("iPhone sharing"));
        command(&mut app, &format!("picker-add/{id}"));
        assert!(!app.services[id].busy());
        pump(&mut app);
        assert!(app.selected.is_none());
        assert!(app.prefs.collects(id) && !app.prefs.allows_limits(id));
        assert!(app.services[id].provider.limits.updated_at.is_none());
        assert_eq!(app.source, Source::Claude);
    }
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    assert!(
        page(&app)
            .providers
            .iter()
            .any(|c| c.selected && c.logo.as_deref() == Some("claude"))
    );
    press(&mut app, "usage/limits");
    press(&mut app, "local-limits/claude");
    assert!(app.prefs.allows_limits("claude"));
    assert!(!app.prefs.allows_limits("codex"));
    assert!(app.stop());
}

#[test]
fn picker_reconnects_with_the_saved_collection_and_limit_choices() {
    for (collect, limits, detail) in [
        (true, true, "Read local usage logs and account limits."),
        (true, false, "Collect device usage only."),
        (false, true, "Check account limits only."),
        (false, false, "Device usage and account limits stay off."),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = build(paths(&dir, Profile::Mac), Arc::default());
        for id in ["codex", "claude"] {
            app.prefs.disconnect(id).unwrap();
            if !collect {
                app.prefs.collection_disabled.push(id.into());
            }
            if !limits {
                app.prefs.limits_disabled.push(id.into());
            }
            app.prefs.save(&app.paths.root).unwrap();
            let choice = app
                .render()
                .provider_choices
                .into_iter()
                .find(|c| c.id == id)
                .unwrap();
            assert_eq!(choice.detail, detail);
            command(&mut app, &format!("picker-add/{id}"));
            assert_eq!(app.services[id].busy(), limits);
            pump(&mut app);
            assert_eq!(app.prefs.collects(id), collect);
            assert_eq!(app.prefs.allows_limits(id), limits);
            assert_eq!(
                app.services[id].provider.limits.updated_at.is_some(),
                limits
            );
        }
        assert!(app.stop());
    }
}

#[test]
fn overview_ranges_and_lists_first() {
    use coderim_runtime::analytics::Range;
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    let folder = fixture.codex.join("sessions");
    fs::create_dir_all(&folder).unwrap();
    let now = Timestamp::now().as_millisecond();
    for (name, amount, days) in [("Orion", 1200, 0), ("Pegasus", 900, 10)] {
        let at = Timestamp::from_millisecond(now - days * 86_400_000).unwrap();
        fs::write(
            folder.join(format!("{name}.jsonl")),
            analysis::usage_log(name, &format!("/synthetic/{name}"), amount, at),
        )
        .unwrap();
    }
    let mut app = analysis::open_usage(fixture);
    press(&mut app, "usage/overview");
    press(&mut app, "usage/open/today");
    assert!(matches!(app.selection.range, Range::Calendar(_)));
    assert_eq!(total(&app), 1200);
    press(&mut app, "usage/back");
    for (key, _wider, expected) in [
        ("projects", "30", Range::Thirty),
        ("sessions", "all", Range::All),
    ] {
        press(&mut app, &format!("usage/open/{key}"));
        assert_eq!(app.selection.range, expected);
        assert_eq!(total(&app), 2100);
        press(&mut app, "usage/back");
        assert!(page(&app).tabs[0].selected);
    }
    assert!(app.stop());
}

#[test]
fn session_only_search_keeps_total_and_restores_expanded_rows_on_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    analysis::install_index(&fixture);
    let mut app = analysis::open_usage(fixture);
    press(&mut app, "usage/overview");
    press(&mut app, "usage/open/sessions");
    pick(&mut app, "expand/session/0");
    let origin = page(&app).destination;
    app.dispatch(Action::Search("Nothing matches".into()))
        .unwrap();
    pump(&mut app);
    assert_eq!(total(&app), 1950);
    assert!(rows(&page(&app)).is_empty());
    app.dispatch(Action::Search(String::new())).unwrap();
    pump(&mut app);
    assert_eq!(page(&app).destination, origin);
    assert_eq!(rows(&page(&app))[0].expanded, Some(true));
    assert!(app.stop());
}

#[test]
fn picker_save_failure_first_failure_and_stale_retry_remain_distinct() {
    use coderim_presentation::provider::Status;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    app.fetch = |request| {
        assert_eq!(request.id, "ollama-local");
        if CALLS.fetch_add(1, Ordering::SeqCst) == 0 {
            Err(Failure::Unavailable)
        } else {
            sample(request)
        }
    };
    let choice = |app: &App, id: &str| {
        app.render()
            .provider_choices
            .into_iter()
            .find(|c| c.id == id)
            .unwrap()
    };
    assert_eq!(app.render().provider_choices.len(), 70);
    for id in [
        "copilot",
        "gemini",
        "gemini-cli",
        "azureopenai",
        "doubao",
        "bedrock",
    ] {
        assert_eq!(choice(&app, id).status, Status::Setup);
        command(&mut app, &format!("picker-add/{id}"));
        assert!(app.services.is_empty());
    }
    let mut stale = app.prefs.clone();
    stale.compact = !stale.compact;
    stale.save(&app.paths.root).unwrap();
    let id = "ollama-local";
    let add = "picker-add/ollama-local";
    command(&mut app, add);
    assert_eq!(choice(&app, id).status, Status::SaveFailed);
    assert!(app.services.is_empty());
    assert_eq!(CALLS.load(Ordering::SeqCst), 0);
    app.prefs.save(&app.paths.root).unwrap();
    command(&mut app, add);
    command(&mut app, add);
    assert_eq!(choice(&app, id).status, Status::Checking);
    pump(&mut app);
    let state = choice(&app, id);
    assert_eq!(state.status, Status::Failed);
    assert!(state.detail.contains("retry"));
    let retry = state.retry.unwrap();
    assert_eq!(CALLS.load(Ordering::SeqCst), 1);
    command(&mut app, &retry);
    command(&mut app, &retry);
    pump(&mut app);
    assert_eq!(CALLS.load(Ordering::SeqCst), 2);
    assert_eq!(choice(&app, id).status, Status::Registered);
    assert!(choice(&app, id).retry.is_none());
    app.dispatch(Action::Disconnect(id.into())).unwrap();
    command(&mut app, &retry);
    assert!(app.services.is_empty());
    command(&mut app, add);
    app.dispatch(Action::Disconnect(id.into())).unwrap();
    pump(&mut app);
    assert!(app.services.is_empty() && app.prefs.ordered.is_empty());
    assert!(app.stop());
}

#[test]
fn reordering_under_a_filter_keeps_every_hidden_slot() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    for id in ["ollama-local", "codex", "ollama", "claude"] {
        app.dispatch(Action::Connect(id.into())).unwrap();
    }
    app.dispatch(Action::OpenSection(Section::Providers))
        .unwrap();
    pump(&mut app);
    app.dispatch(Action::Search("ollama".into())).unwrap();
    command(&mut app, "reorder/ollama/ollama-local");
    let expected = ["ollama", "codex", "ollama-local", "claude"];
    assert_eq!(app.prefs.ordered, expected);
    assert_eq!(
        app.render()
            .rings
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        expected
    );
    command(&mut app, "reorder/ollama/codex");
    assert_eq!(app.prefs.ordered, expected);
    assert_eq!(app.search, "ollama");
    assert!(app.stop());
}

#[test]
fn a_temporary_limit_disclosure_is_bound_to_one_card_and_not_logged() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = analysis::open_usage(paths(&dir, Profile::Mac));
    press(&mut app, "usage/limits");
    if app.prefs.show_extra {
        command(&mut app, "extra");
    }
    app.services
        .get_mut("codex")
        .unwrap()
        .provider
        .limits
        .windows
        .extend([
            Window {
                id: "weekly".into(),
                name: "Weekly".into(),
                used_percent: Some(35.),
                ..Window::default()
            },
            Window {
                id: "text".into(),
                name: "Private title".into(),
                display_value: Some("20 requests daily".into()),
                ..Window::default()
            },
        ]);
    let frame = page(&app);
    let expand = frame
        .sections
        .iter()
        .flat_map(|s| &s.content)
        .find_map(|i| match i {
            Item::Links(rows) => rows.iter().find_map(|c| match &c.action {
                Action::Command(key) if key.starts_with("expand-limits/usage/") => {
                    Some(key.clone())
                }
                _ => None,
            }),
            _ => None,
        })
        .unwrap();
    let count = |app: &App| {
        page(app)
            .sections
            .iter()
            .flat_map(|s| &s.content)
            .filter(|i| matches!(i, Item::Limit(_)))
            .count()
    };
    assert_eq!(count(&app), 1);
    let original = app.prefs.clone();
    press(&mut app, &expand);
    assert_eq!(count(&app), 3);
    assert_eq!(app.render().rings[0].card.limits.len(), 1);
    assert_eq!(app.prefs, original);
    assert!(page(&app).sections.iter().flat_map(|s| &s.content)
        .any(|item| matches!(item, Item::Limit(limit) if limit.title == "Private title" && limit.reading == "20 requests daily")));
    assert!(app.stop());
}

#[test]
fn fixed_calendar_and_saved_destination_ranges_distinguish_the_31st_day() {
    use coderim_runtime::analytics::{Range, report};
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    let folder = fixture.codex.join("sessions");
    fs::create_dir_all(&folder).unwrap();
    let now: Timestamp = "2026-12-28T12:00:00Z".parse().unwrap();
    for (name, n, days) in [("Orion", 1200, 0), ("Pegasus", 900, 10), ("Lyra", 100, 31)] {
        let at = Timestamp::from_second(now.as_second() - days * 86_400).unwrap();
        let entry = analysis::usage_log(name, &format!("/synthetic/{name}"), n, at);
        fs::write(folder.join(format!("{name}.jsonl")), entry).unwrap();
    }
    let mut app = analysis::open_usage(fixture);
    let store = Store::read_only(&app.paths.db(Source::Codex), Source::Codex).unwrap();
    let dated = |app: &mut App, expected: i64| {
        let measured = report(
            &store,
            &now.to_zoned(TimeZone::UTC),
            app.prefs.week,
            app.selection.clone(),
        )
        .unwrap();
        assert_eq!(measured.data.usage.total(), expected);
        app.analysis = Some(measured);
    };
    press(&mut app, "usage/overview");
    for (name, range, sum, items) in [
        ("usage", Range::Seven, 1200, 0),
        ("projects", Range::Thirty, 2100, 2),
        ("sessions", Range::All, 2200, 3),
    ] {
        press(&mut app, &format!("usage/open/{name}"));
        assert_eq!(app.selection.range, range);
        dated(&mut app, sum);
        if items > 0 {
            let state = page(&app);
            assert_eq!(rows(&state).len(), items);
            assert!(charts(&state).is_empty());
            assert!(rows(&state).iter().any(|r| r.title.contains("Pegasus")));
            press(&mut app, "usage/show-analysis");
            assert!(!charts(&page(&app)).is_empty());
        }
        press(&mut app, "usage/range/month");
        dated(&mut app, 2100);
        press(&mut app, "usage/back");
        press(&mut app, &format!("usage/open/{name}"));
        assert_eq!(
            app.selection.range,
            Range::Calendar(coderim_domain::periods::Period::Month)
        );
        dated(&mut app, 2100);
        press(&mut app, "usage/back");
    }
    pump(&mut app);
    press(&mut app, "usage/overview");
    press(&mut app, "usage/open/sessions");
    assert_eq!(
        app.selection.range,
        Range::Calendar(coderim_domain::periods::Period::Month)
    );
    assert!(app.stop());
}

#[test]
fn history_keeps_64_ancestors_and_offers_a_safe_root_after_expiry() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = analysis::open_usage(paths(&dir, Profile::Mac));
    let mut destinations = vec![page(&app).destination];
    for step in 1usize..=65 {
        app.push_usage(usage::Detail::Usage, app.selection.clone());
        let state = page(&app);
        destinations.push(state.destination);
        if [1, 32, 33, 64, 65].contains(&step) {
            assert_eq!(state.origins, destinations[step.saturating_sub(64)..]);
            assert!(state.can_go_back);
        }
    }
    for i in (1..=64).rev() {
        press(&mut app, "usage/back");
        assert_eq!(page(&app).destination, destinations[i]);
    }
    press(&mut app, "usage/back");
    assert!(page(&app).detail.is_none());
    assert!(!page(&app).can_go_back);
    assert!(app.selection == Selection::default() && app.search.is_empty());
    assert!(!destinations.contains(&page(&app).destination));
    assert!(app.stop());
}

#[test]
fn repeated_labels_filtered_before_49_50_51_and_hidden_time_or_project_never_match() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    let folder = fixture.codex.join("sessions");
    fs::create_dir_all(&folder).unwrap();
    let now = Timestamp::from_second(Timestamp::now().as_second() - 10).unwrap();
    for i in 1..=56 {
        let id = format!("shared-{i:03}");
        let project = if i <= 51 { "Résumé" } else { "Hidden" };
        let n = if i <= 51 { 5 } else { 20 };
        fs::write(
            folder.join(format!("{id}.jsonl")),
            analysis::usage_log(&id, &format!("/synthetic/{project}"), n, now),
        )
        .unwrap();
    }
    let mut app = analysis::open_usage(fixture);
    press(&mut app, "usage/overview");
    press(&mut app, "usage/open/sessions");
    let search = |app: &mut App, q: &str| {
        app.dispatch(Action::Search(q.to_owned())).unwrap();
        pump(app);
    };
    // DisplaySearch uses the host's matcher even with a Mac profile.
    // Only macOS folds accents. Other hosts still fold Unicode case.
    let project_query = if cfg!(target_os = "macos") {
        "resume"
    } else {
        search(&mut app, "resume");
        assert_eq!(app.usage.lists.matches.as_deref(), Some([].as_slice()));
        "RÉSUMÉ"
    };
    search(&mut app, project_query);
    assert_eq!(total(&app), 355);
    let first = page(&app);
    let first = rows(&first);
    assert_eq!(first.len(), 50);
    assert!(
        first
            .iter()
            .all(|row| row.title.contains("Résumé") && row.title.contains(" · #"))
    );
    let mut keys = first.iter().map(|r| r.identity).collect::<BTreeSet<_>>();
    assert_eq!(keys.len(), 50);
    assert_ne!(first[48].identity, first[49].identity);
    press(&mut app, "usage/page/sessions/next");
    let second = page(&app);
    let second = rows(&second);
    assert_eq!(second.len(), 1);
    assert!(keys.insert(second[0].identity));
    command(&mut app, "projects");
    pump(&mut app);
    assert!(app.search.is_empty() && app.usage.lists.matches.is_none());
    search(&mut app, project_query);
    assert_eq!(app.usage.lists.matches.as_deref(), Some([].as_slice()));
    let date = now.to_zoned(app.zone.clone()).date().to_string();
    search(&mut app, &date);
    assert_eq!(app.usage.lists.matches.as_ref().unwrap().len(), 56);
    command(&mut app, "time");
    pump(&mut app);
    assert!(app.search.is_empty());
    search(&mut app, &date);
    assert!(app.usage.lists.matches.as_ref().unwrap().is_empty());
    assert_eq!(total(&app), 355);
    assert!(app.stop());
}

#[test]
fn catalog_roles_report_sources_and_oauth_sign_in_availability_are_localized() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    let catalog = contract::catalog();
    for ko in [false, true] {
        app.prefs.ko = ko;
        let (mut forms, mut fields, mut reports) = (0, 0, 0);
        for d in catalog {
            let id = &d.id;
            app.dispatch(Action::SelectProvider(id.clone())).unwrap();
            if id == "codex" {
                // Path selection now lives under the optional Codex CLI group.
                let open = Action::Command("expand/connection".into());
                assert!(
                    app.render()
                        .rows
                        .iter()
                        .any(|r| r.action.as_ref() == Some(&open))
                );
                app.dispatch(open).unwrap();
            }
            let detail = app.render();
            if !d.fields.is_empty() {
                forms += 1;
            }
            for key in &d.fields {
                let action = Action::Command(format!("set/{key}"));
                let row = detail
                    .rows
                    .iter()
                    .find(|r| r.action.as_ref() == Some(&action))
                    .unwrap_or_else(|| panic!("{id}/{key}"));
                assert_eq!(row.detail, app.field_role(d, key), "{id}/{key}");
                assert!(!row.title.is_empty());
                fields += 1;
            }
            if d.fields.iter().any(|s| s == "quota_file") {
                let title = if ko {
                    "지원하는 보고 파일"
                } else {
                    "Supported report"
                };
                let hint = &detail
                    .rows
                    .iter()
                    .find(|r| r.title == title)
                    .unwrap()
                    .detail;
                assert!(
                    hint.contains("JSON") || hint.contains(".xml"),
                    "{id}: {hint}"
                );
                reports += 1;
            }
        }
        assert_eq!((forms, fields, reports), (68, 144, 16));
    }
    app.prefs.ko = false;
    assert_eq!(
        app.field_role(contract::provider("groq").unwrap(), "endpoint"),
        "Optional"
    );
    for id in ["copilot", "gemini", "gemini-cli"] {
        app.dispatch(Action::SelectProvider(id.into())).unwrap();
        let enabled = |app: &App| {
            app.render()
                .rows
                .iter()
                .any(|r| r.action == Some(Action::Command("signin".into())))
        };
        assert!(!enabled(&app));
        app.prefs
            .monitors
            .entry(id.into())
            .or_default()
            .fields
            .insert("oauth_client_id".into());
        assert!(enabled(&app));
    }
    assert!(app.stop());
}

#[test]
fn cloud_configuration_from_notch_has_a_return_path_and_the_list_retains_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    let edit = Action::SelectProvider("ollama".into());
    for section in [Section::Notch, Section::Providers] {
        app.dispatch(Action::OpenSection(section)).unwrap();
        assert!(
            app.render()
                .rows
                .iter()
                .any(|r| r.action.as_ref() == Some(&edit))
        );
        app.dispatch(edit.clone()).unwrap();
        let detail = app.render();
        let back = detail.rows[0].action.clone().unwrap();
        assert_eq!(back, Action::OpenSection(section));
        assert!(
            detail
                .rows
                .iter()
                .any(|r| r.action == Some(Action::Command("set/api_key".into())))
        );
        app.dispatch(back).unwrap();
        assert_eq!(app.section, section);
    }
    assert!(app.stop());
}
