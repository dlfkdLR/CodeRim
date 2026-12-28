//! Exercise real projections from synthetic Codex storage and account state.
use super::*;
use coderim_presentation::usage::{Chart, Item, Rank, Unit, UsagePage};

fn page(app: &App) -> UsagePage {
    app.render().usage.unwrap()
}
fn press(app: &mut App, key: &str) {
    let action = Action::Command(key.into());
    assert!(page(app).contains(&action), "control not visible: {key}");
    app.dispatch(action).unwrap();
    pump(app);
}
fn charts(u: &UsagePage) -> Vec<&Chart> {
    u.sections
        .iter()
        .flat_map(|s| &s.content)
        .filter_map(|item| match item {
            Item::Chart(chart) => Some(chart),
            _ => None,
        })
        .collect()
}
fn rows(u: &UsagePage) -> Vec<&Rank> {
    u.sections
        .iter()
        .flat_map(|s| &s.content)
        .filter_map(|item| match item {
            Item::Ranking(rows) => Some(rows.iter()),
            _ => None,
        })
        .flatten()
        .collect()
}
fn pick(app: &mut App, key: &str) {
    let name = format!("usage/{key}/{}", app.usage.generation);
    press(app, &name);
}
fn total(app: &App) -> i64 {
    app.analysis.as_ref().unwrap().data.usage.total()
}

#[test]
fn nested_project_session_and_model_restore_exact_selection() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    analysis::install_index(&paths);
    let mut app = analysis::open_usage(paths);
    assert!(page(&app).tabs[1].selected);
    assert_eq!(total(&app), 1950);
    let initial = page(&app).destination;
    press(&mut app, "bucket/6");
    let selection = app.selection.clone();
    pick(&mut app, "pick/model/0");
    assert!(app.selection.model.is_some() && app.selection.bucket.is_some());
    press(&mut app, "usage/back");
    assert_eq!(app.selection, selection);
    press(&mut app, "usage/clear-date");
    let stale = format!("usage/pick/project/1/{}", app.usage.generation);
    pick(&mut app, "pick/project/0");
    assert_eq!(total(&app), 1500);
    let project = app.selection.clone();
    let origin = page(&app).destination;
    assert_ne!(origin, initial);
    command(&mut app, &stale);
    pump(&mut app);
    assert_eq!(app.selection, project);
    for index in [0, 1] {
        pick(&mut app, &format!("expand/session/{index}"));
    }
    let p = page(&app);
    let open = rows(&p)
        .into_iter()
        .filter(|row| row.expanded == Some(true))
        .collect::<Vec<_>>();
    assert_eq!(open.len(), 2);
    assert!(open.iter().all(|row| {
        row.detail
            .iter()
            .any(|item| matches!(item,Item::Identifier(id) if !id.is_empty()))
    }));
    pick(&mut app, "pick/session/0");
    assert_eq!(total(&app), 1200);
    let session = app.selection.clone();
    assert!(session.session.is_some() && session.project.is_some());
    pick(&mut app, "pick/model/0");
    assert_eq!(total(&app), 1200);
    assert!(app.selection.model.is_some());
    press(&mut app, "usage/back");
    assert_eq!(app.selection, session);
    press(&mut app, "usage/back");
    assert_eq!(app.selection, project);
    assert_eq!(page(&app).destination, origin);
    assert_eq!(
        rows(&page(&app))
            .iter()
            .filter(|r| r.expanded == Some(true))
            .count(),
        2
    );
    press(&mut app, "usage/back");
    assert_eq!(page(&app).destination, initial);
    assert!(!page(&app).can_go_back);
    assert!(app.stop());
}

#[test]
fn overview_hour_selection_tracks_price_and_analytics_setting() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    analysis::install_index(&paths);
    let mut app = analysis::open_usage(paths);
    press(&mut app, "usage/overview");
    let overview = page(&app);
    assert!(overview.tabs[0].selected && overview.supports("usage/limits"));
    assert!(
        overview.sections.iter().flat_map(|s| &s.content).any(
            |item| matches!(item,Item::Today(m,parts) if m.value==Some(1950) && parts.len()==3)
        )
    );
    press(&mut app, "usage/open/today");
    let detail = page(&app);
    assert!(!detail.supports("usage/limits") && detail.can_go_back);
    let graphs = charts(&detail);
    assert_eq!(
        (graphs[0].unit, graphs[1].unit),
        (Unit::Tokens, Unit::UsdNanos)
    );
    let idx = graphs[0].points.len() - 1;
    let select = format!("bucket/{idx}");
    press(&mut app, &select);
    assert!(charts(&page(&app)).iter().all(|c| c.points[idx].selected));
    assert_eq!(total(&app), 1950);
    press(&mut app, "usage/clear-date");
    press(&mut app, "usage/back");
    assert_eq!(page(&app).destination, overview.destination);
    press(&mut app, "usage/limits");
    let limits = page(&app);
    for key in ["pause/codex", "local-limits/codex", "usage/all-limits"] {
        assert!(limits.contains(&Action::Command(key.into())));
    }
    press(&mut app, "usage/all-limits");
    assert!(page(&app).sections.len() > limits.sections.len());
    press(&mut app, "usage/analytics");
    command(&mut app, "detail");
    let disabled = page(&app);
    assert!(disabled.tabs[0].selected && !disabled.supports("usage/analytics"));
    assert!(!disabled.contains(&Action::Command("usage/open/today".into())));
    assert!(app.stop());
}

#[test]
fn searching_and_screen_protection_clear_sensitive_session_data_and_history() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    analysis::install_index(&paths);
    let mut app = analysis::open_usage(paths);
    press(&mut app, "usage/overview");
    press(&mut app, "usage/search/usage");
    app.dispatch(Action::Search("Unique Detailed".into()))
        .unwrap();
    pump(&mut app);
    assert_eq!(total(&app), 1200);
    assert!(page(&app).tabs[1].selected);
    pick(&mut app, "expand/session/0");
    pick(&mut app, "pick/session/0");
    let stale = format!("usage/pick/model/0/{}", app.usage.generation);
    app.dispatch(Action::SetPrivacy(true)).unwrap();
    pump(&mut app);
    command(&mut app, &stale);
    let masked = page(&app);
    assert!(app.selection.model.is_none() && app.selection.session.is_none());
    assert!(masked.account.is_none() && masked.detail.is_none() && !masked.can_go_back);
    assert!(app.search.is_empty() && app.usage.current.sessions.is_empty());
    let description = app.text(
        "화면 공유 중에는 프로젝트를 숨깁니다",
        "Projects are hidden",
    );
    assert!(masked.sections.iter().any(|s| {
        s.content
            .iter()
            .any(|item| matches!(item, Item::Text(value) if value.starts_with(description)))
    }));
    for row in rows(&masked) {
        assert!(!row.title.contains("Shared project") && !row.title.contains("Unique Detailed"));
        assert!(!row.detail.iter().any(|i| matches!(i, Item::Identifier(_))));
    }
    for c in charts(&masked) {
        assert!(!c.points.iter().any(|p| p.description.contains("gpt-5.5")));
    }
    assert_eq!(total(&app), 1950);
    assert!(app.stop());
}

#[test]
fn all_time_keeps_index_only_chats_out_of_totals() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    analysis::install_index(&paths);
    let mut app = analysis::open_usage(paths);
    press(&mut app, "usage/range/all");
    app.scan_activity();
    while app.activity.job.busy() {
        let update = app.results.recv_timeout(Duration::from_secs(10)).unwrap();
        app.complete(update).unwrap();
    }
    let includes_index = |app: &App| {
        page(app).sections.iter().flat_map(|s|&s.content).any(|i|matches!(i,Item::Row(row) if row.title=="Index only title" && row.detail.contains("9,999")))
    };
    assert!(includes_index(&app));
    assert_eq!(total(&app), 1950);
    press(&mut app, "usage/range/7");
    assert!(!includes_index(&app));
    assert!(app.stop());
}

#[test]
fn show_more_search_pagination_and_provider_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let folder = paths.codex.join("sessions");
    fs::create_dir_all(&folder).unwrap();
    let sampled = Timestamp::now();
    for i in 1..=51 {
        let id = format!("usage-{i:03}");
        fs::write(
            folder.join(format!("{id}.jsonl")),
            analysis::usage_log(&id, "/synthetic/Shared", i, sampled),
        )
        .unwrap();
    }
    let mut app = analysis::open_usage(paths.clone());
    let counts = |app: &App| {
        rows(&page(app)).into_iter().filter(|r|matches!(r.action.as_ref(),Some(Action::Command(action)) if action.starts_with("usage/expand/session/"))).map(|r|r.count).collect::<Vec<_>>()
    };
    assert_eq!(counts(&app), [51, 50, 49, 48, 47]);
    press(&mut app, "usage/more");
    assert_eq!(counts(&app).len(), 50);
    app.dispatch(Action::Search("Shared".into())).unwrap();
    pump(&mut app);
    assert_eq!(counts(&app).len(), 50);
    press(&mut app, "usage/page/sessions/next");
    assert_eq!(counts(&app), [1]);
    press(&mut app, "usage/page/sessions/prev");
    assert_eq!(counts(&app).len(), 50);
    app.dispatch(Action::Connect("claude".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    pump(&mut app);
    press(&mut app, "source/claude");
    let (settings, _) = Settings::load_for(&paths.root, Profile::Mac).unwrap();
    assert_eq!(settings.usage_provider.as_deref(), Some("claude"));
    assert_eq!(app.source, Source::Claude);
    app.dispatch(Action::Disconnect("claude".into())).unwrap();
    pump(&mut app);
    assert_eq!(app.source, Source::Codex);
    assert!(app.prefs.usage_provider.is_none());
    assert!(app.stop());
}

#[test]
fn extra_limits_and_reset_credits_are_independent_across_every_view() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = analysis::open_usage(paths(&dir, Profile::Mac));
    press(&mut app, "usage/limits");
    app.prefs.show_time = false;
    app.prefs.visible = true;
    app.prefs.privacy = false;
    let limits = &mut app.services.get_mut("codex").unwrap().provider.limits;
    limits.windows[0].name = "Primary quota".into();
    limits.windows.extend([
        Window {
            id: "secondary".into(),
            name: "Secondary quota".into(),
            duration_minutes: 10080,
            used_percent: Some(30.),
            ..Window::default()
        },
        Window {
            id: "rate-limit-reset-credits".into(),
            name: "Reset balance".into(),
            remaining_count: Some(3),
            unit: Some("resets".into()),
            ..Window::default()
        },
    ]);
    let original = limits.clone();
    for providers in [false, true] {
        if providers {
            app.dispatch(Action::SelectProvider("codex".into()))
                .unwrap();
        }
        for (extra, credits) in [(false, false), (false, true), (true, false), (true, true)] {
            app.prefs.show_extra = extra;
            app.prefs.show_credits = credits;
            let state = app.render();
            let ring = &state.rings[0];
            let mut expected = vec!["Primary quota"];
            if extra {
                expected.push("Secondary quota");
            }
            if credits {
                expected.push("Reset balance");
            }
            assert_eq!(
                ring.card
                    .limits
                    .iter()
                    .map(|w| w.name.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(ring.card.measured, None);
            assert_eq!(
                ring.details
                    .iter()
                    .any(|v| v.starts_with("Reset balance · ")),
                credits
            );
            assert_eq!(
                ring.details
                    .iter()
                    .any(|v| v.starts_with("Secondary quota · ")),
                extra
            );
            if providers {
                for (name, visible) in [
                    ("Primary quota", true),
                    ("Secondary quota", extra),
                    ("Reset balance", credits),
                ] {
                    assert_eq!(
                        state.rows.iter().any(|r| r.title == name),
                        visible,
                        "{name} with extra={extra} credits={credits}"
                    );
                }
            } else {
                let page = state.usage.unwrap();
                let shown = page
                    .sections
                    .iter()
                    .flat_map(|s| &s.content)
                    .filter_map(|item| match item {
                        Item::Limit(w) => Some(w.title.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(shown, expected);
            }
            assert_eq!(app.services["codex"].provider.limits, original);
        }
    }
    assert!(app.stop());
}

#[test]
fn stale_limits_always_include_the_original_measurement_time() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = analysis::open_usage(paths(&dir, Profile::Mac));
    press(&mut app, "usage/limits");
    app.prefs.show_time = false;
    app.prefs.visible = true;
    let old = Timestamp::from_second(Timestamp::now().as_second() - 900).unwrap();
    let timestamp = app.time(Some(old));
    app.services
        .get_mut("codex")
        .unwrap()
        .provider
        .limits
        .updated_at = Some(old);
    let state = app.render();
    let ring = &state.rings[0];
    assert!(ring.card.stale);
    assert_eq!(ring.card.measured.as_deref(), Some(timestamp.as_str()));
    assert!(ring.details.iter().any(|s| s.contains(&timestamp)));
    let page = state.usage.unwrap();
    assert!(
        page.sections
            .iter()
            .any(|s| s.title == "Account limits" && s.subtitle.contains(&timestamp))
    );
    app.dispatch(Action::SelectProvider("codex".into()))
        .unwrap();
    assert!(
        app.render()
            .rows
            .iter()
            .any(|r| r.title == "Account limits · measured" && r.detail.contains(&timestamp))
    );
    assert!(app.stop());
}

#[test]
fn credit_only_account_cannot_leak_a_hidden_count_through_the_ring_summary() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = analysis::open_usage(paths(&dir, Profile::Mac));
    press(&mut app, "usage/limits");
    app.prefs.visible = true;
    app.prefs.show_extra = true;
    let limits = &mut app.services.get_mut("codex").unwrap().provider.limits;
    limits.windows = vec![Window {
        id: "rate-limit-reset-credits".into(),
        name: "Reset balance".into(),
        unit: Some("resets".into()),
        remaining_count: Some(77),
        ..Window::default()
    }];
    limits.headline_id = None;
    app.prefs.show_credits = false;
    let hidden = app.render();
    let ring = &hidden.rings[0];
    assert!(ring.card.quantity.is_none() && ring.card.limits.is_empty());
    assert!(!ring.detail.contains("77"));
    assert!(!ring.details.iter().any(|t| t.contains("Reset balance")));
    app.prefs.show_credits = true;
    let shown = app.render();
    let ring = &shown.rings[0];
    assert_eq!(ring.card.quantity.as_deref(), Some("77 resets"));
    assert!(ring.detail.contains("77"));
    assert_eq!(ring.card.limits.len(), 1);
    assert!(app.stop());
}

#[test]
fn overview_history_requires_authorized_fields_and_explicit_current_consent() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = analysis::open_usage(paths(&dir, Profile::Mac));
    press(&mut app, "usage/overview");
    let setup = page(&app);
    assert!(setup.contains(&Action::SelectProvider("codex".into())));
    assert!(!setup.contains(&Action::Command("overview-history/on".into())));
    command(&mut app, "overview-history/on");
    assert!(!app.services["codex"].account_consent);
    // Only field names are present. No credentials or network are used.
    app.prefs
        .monitor("codex")
        .unwrap()
        .fields
        .extend(["profile_token".into(), "profile_account".into()]);
    app.prefs.save(&app.paths.root).unwrap();
    press(&mut app, "overview-history/on");
    assert!(app.services["codex"].account_consent);
    assert!(page(&app).contains(&Action::Command("overview-history/off".into())));
    press(&mut app, "overview-history/off");
    assert!(!app.services["codex"].account_consent);
    app.dispatch(Action::SetPrivacy(true)).unwrap();
    command(&mut app, "overview-history/on");
    assert!(!app.services["codex"].account_consent);
    assert!(!page(&app).contains(&Action::Command("overview-history/on".into())));
    assert!(app.stop());
}

#[test]
fn limits_page_names_the_bar_balance_and_keeps_the_view_only_shortcut_private() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = analysis::open_usage(paths(&dir, Profile::Mac));
    press(&mut app, "usage/limits");
    let action = Action::OpenAccounts("codex".into());
    let p = page(&app);
    assert!(
        p.sections
            .iter()
            .flat_map(|s| &s.content)
            .any(|item| match item {
                Item::Limit(l) => l.remaining == Some(40.) && l.reading.contains("40% left"),
                _ => false,
            })
    );
    assert!(
        p.sections.iter().flat_map(|s| &s.content).any(
            |item| matches!(item,Item::Links(links) if links.iter().any(|v|v.action == action))
        )
    );
    app.dispatch(Action::SetPrivacy(true)).unwrap();
    assert!(!page(&app).contains(&action));
    assert!(app.stop());
}

mod interface;
