use super::*;
use crate::engine::usage::{Detail, Tab};
use coderim_presentation::widget::{Page, Route};

fn link(page: Page, id: &str) -> Action {
    Action::OpenWidget(Route {
        page,
        provider: id.into(),
    })
}

#[test]
fn widget_selects_an_ephemeral_view_and_rechecks_scope_after_disconnect() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    analysis::install_index(&paths);
    let mut app = analysis::open_usage(paths);
    for id in ["claude", "gemini-cli"] {
        app.dispatch(Action::Connect(id.into())).unwrap();
        pump(&mut app);
    }
    let prefs = app.prefs.clone();
    let saved = Settings::existing(&app.paths.root).unwrap();
    app.dispatch(link(Page::Limits, "claude")).unwrap();
    assert_eq!(app.source, Source::Claude);
    assert!(app.usage.current.tab == Tab::Limits);
    app.dispatch(link(Page::Today, "codex")).unwrap();
    assert_eq!(app.source, Source::Codex);
    assert_eq!(
        app.selection.range,
        analytics::Range::Calendar(coderim_domain::periods::Period::Today)
    );
    app.dispatch(link(Page::History, "codex")).unwrap();
    assert!(app.usage.current.detail == Some(Detail::Usage));
    assert_eq!(app.selection.range, analytics::Range::Thirty);
    pump(&mut app);
    assert!(app.analysis.is_some());
    app.dispatch(link(Page::Limits, "gemini-cli")).unwrap();
    assert_eq!(app.section, Section::Providers);
    assert_eq!(app.selected.as_deref(), Some("gemini-cli"));
    app.dispatch(link(Page::History, "gemini-cli")).unwrap();
    assert_eq!(app.section, Section::Usage);
    assert!(app.selected.is_none() && app.usage.current.detail.is_none());
    assert!(app.prefs == prefs);
    assert!(Settings::existing(&app.paths.root).unwrap() == saved);
    app.dispatch(Action::Disconnect("claude".into())).unwrap();
    app.dispatch(link(Page::Limits, "claude")).unwrap();
    assert!(!app.services.contains_key("claude"));
    assert!(app.usage.current.tab == Tab::Overview && app.source == Source::Codex);
    app.dispatch(link(Page::Limits, "gemini-cli")).unwrap();
    assert_eq!(app.section, Section::Providers);
    assert_eq!(app.selected.as_deref(), Some("gemini-cli"));
    let before = app.render().request;
    app.dispatch(link(Page::Limits, "unknown")).unwrap();
    assert_eq!(app.section, Section::Usage);
    assert!(app.selected.is_none() && app.usage.current.detail.is_none());
    assert_eq!(app.render().request, before);
}

#[test]
fn widgets_open_the_requested_provider_overview_when_analytics_are_off() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    for id in ["codex", "claude"] {
        app.dispatch(Action::Connect(id.into())).unwrap();
    }
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    command(&mut app, "source/codex");
    command(&mut app, "detail");
    assert!(!app.prefs.show_detail);
    let saved = Settings::existing(&app.paths.root).unwrap();
    app.fetch = |_| panic!("A widget cannot refresh account limits");
    for (page, id) in [(Page::Today, "claude"), (Page::History, "codex")] {
        command(&mut app, "usage/limits");
        app.dispatch(link(page, id)).unwrap();
        let usage = app.render().usage.unwrap();
        assert_eq!(app.source.as_str(), id);
        assert!(
            usage
                .providers
                .iter()
                .any(|choice| { choice.selected && choice.logo.as_deref() == Some(id) })
        );
        assert!(usage.tabs[0].selected && !usage.supports("usage/analytics"));
        assert!(usage.detail.is_none() && !usage.can_go_back && !usage.search_enabled);
        assert!(app.analysis.is_none() && !app.query_job.busy());
        assert_eq!(app.selection, Selection::default());
    }
    app.incomplete_clear.insert("claude".into());
    app.dispatch(link(Page::History, "claude")).unwrap();
    assert_eq!(app.source, Source::Codex);
    app.incomplete_clear.remove("claude");
    assert!(app.prefs == saved && Settings::existing(&app.paths.root).unwrap() == saved);
    assert!(app.stop());
}

#[test]
fn every_catalog_id_round_trips_but_no_link_can_register_a_service() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    for service in contract::catalog() {
        let route = Route {
            page: Page::Limits,
            provider: service.id.clone(),
        };
        assert_eq!(
            Route::parse(&route.url(), |id| contract::provider(id).is_some()),
            Some(route.clone())
        );
        app.dispatch(Action::OpenWidget(route)).unwrap();
        assert_eq!(app.section, Section::Usage);
        assert!(app.services.is_empty() && app.pending.is_none() && app.selected.is_none());
    }
}
