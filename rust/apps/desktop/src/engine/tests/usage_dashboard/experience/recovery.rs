//! Keep navigation, displayed choices and refresh prompts tied to real data.
use super::*;
use analytics::Range;
use coderim_runtime::refresh::AccountHistory;
use jiff::ToSpan;

fn selected_range(app: &App, expected: &str) {
    let page = page(app);
    let selected = page
        .sections
        .iter()
        .flat_map(|s| &s.controls)
        .find(|picker| picker.title == "Date range")
        .expect("date range")
        .choices
        .iter()
        .filter(|c| c.selected)
        .map(|c| &c.action)
        .collect::<Vec<_>>();
    assert_eq!(
        selected,
        [&Action::Command(format!("usage/range/{expected}"))]
    );
}

#[test]
fn resetting_a_drill_down_replaces_its_scope_and_preserves_the_list_on_back() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    analysis::install_index(&p);
    let mut app = analysis::open_usage(p);
    press(&mut app, "usage/overview");
    for (parent, kind, label, tokens) in [
        ("sessions", "session", "Session details", 1200),
        ("projects", "project", "Project details", 1500),
        ("usage", "model", "Model details", 1950),
    ] {
        press(&mut app, &format!("usage/open/{parent}"));
        press(&mut app, "usage/range/month");
        if kind == "session" {
            pick(&mut app, "expand/session/0");
        }
        let origin = page(&app).destination;
        let list = app.selection.clone();
        pick(&mut app, &format!("pick/{kind}/0"));
        let scoped = page(&app);
        assert_eq!(scoped.detail.as_deref(), Some(label));
        assert_eq!(total(&app), tokens);
        press(&mut app, "reset-filter");
        let reset = page(&app);
        assert_ne!(reset.destination, scoped.destination);
        assert_eq!(reset.detail.as_deref(), Some("Usage"));
        assert_eq!(reset.sections[0].subtitle, "This Mac · all accounts");
        assert!(!reset.contains(&Action::Command("reset-filter".into())));
        selected_range(&app, "month");
        assert_eq!(total(&app), 1950);
        press(&mut app, "usage/back");
        assert_eq!(app.selection, list);
        assert_eq!(page(&app).destination, origin);
        if kind == "session" {
            assert!(rows(&page(&app)).iter().any(|r| r.expanded == Some(true)));
        }
        press(&mut app, "usage/back");
    }
    assert!(app.stop());
}

#[test]
fn general_display_changes_leave_one_matching_range_at_the_analytics_root() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    input(&p);
    let earlier = Timestamp::now().checked_sub(36.hours()).unwrap();
    fs::write(
        p.codex.join("sessions/earlier.jsonl"),
        analysis::usage_log("earlier", "/synthetic", 900, earlier),
    )
    .unwrap();
    let mut app = analysis::open_usage(p);
    for (query, key, period) in [
        ("measurement", "time", "today"),
        ("projects", "projects", "week"),
        ("세션", "sessions", "month"),
        ("agents", "agents", "all"),
    ] {
        press(&mut app, "usage/overview");
        press(&mut app, &format!("usage/open/{period}"));
        if period == "today" {
            assert_eq!(total(&app), 1200);
        }
        app.dispatch(Action::OpenSection(Section::General)).unwrap();
        app.dispatch(Action::Search(query.into())).unwrap();
        let control = Action::Command(key.into());
        assert!(
            app.render()
                .rows
                .iter()
                .any(|r| r.action.as_ref() == Some(&control))
        );
        app.dispatch(control).unwrap();
        assert_eq!(app.search, query);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        press(&mut app, "usage/analytics");
        assert!(page(&app).detail.is_none());
        if period == "all" {
            assert_eq!(app.selection.range, Range::All);
            selected_range(&app, "all");
        } else {
            assert_eq!(app.selection.range, Range::Seven);
            selected_range(&app, "7");
        }
        assert_eq!(total(&app), 2100);
    }
    assert!(app.stop());
}

#[test]
fn manual_account_rows_and_totals_cross_week_and_month_boundaries_together() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    app.fetch = |_| panic!("calendar projection must stay local");
    app.prefs.week = WeekStart::Monday;
    // Sunday in UTC, Monday in Seoul.
    let at: Timestamp = "2026-05-31T15:30:00Z".parse().unwrap();
    let utc = TimeZone::UTC;
    let seoul = TimeZone::get("Asia/Seoul").unwrap();
    let sunday = at.to_zoned(utc.clone()).date();
    let monday = at.to_zoned(seoul.clone()).date();
    let service = app.services.get_mut("codex").unwrap();
    service.account_consent = true;
    service.account = Some(AccountHistory {
        daily: vec![(sunday, 800)],
        measured: at,
        as_of: sunday,
        today: 800,
        week: 800,
        month: 800,
        all: 800,
    });
    let check = |app: &App, tokens, days: &[&str]| {
        let detail = page(app);
        assert!(items(&detail).any(|i| matches!(i,Item::Metric(m) if m.value == Some(tokens))));
        let dates = items(&detail)
            .filter_map(|i| match i {
                Item::Row(r) if r.title.starts_with("2026-") => Some(r.title.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(dates, days);
    };
    app.sync_calendar(at, utc.clone());
    pump(&mut app);
    press(&mut app, "usage/account/week");
    check(&app, 800, &["2026-05-31"]);
    assert!(app.sync_calendar(at, seoul));
    pump(&mut app);
    check(&app, 0, &[]);
    press(&mut app, "usage/back");
    press(&mut app, "usage/account/month");
    check(&app, 0, &[]);
    // A server day beyond the local period must not leak into its rows.
    let data = app
        .services
        .get_mut("codex")
        .unwrap()
        .account
        .as_mut()
        .unwrap();
    data.as_of = monday;
    data.daily.push((monday, 100));
    data.all = 900;
    assert!(app.sync_calendar(at, utc));
    pump(&mut app);
    check(&app, 800, &["2026-05-31"]);
    press(&mut app, "usage/back");
    press(&mut app, "usage/account/week");
    check(&app, 800, &["2026-05-31"]);
    press(&mut app, "usage/back");
    press(&mut app, "usage/account/all");
    check(&app, 900, &["2026-06-01", "2026-05-31"]);
    assert!(app.stop());
}

#[test]
fn incomplete_setup_manual_refresh_and_rate_limit_have_distinct_history_states() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    app.probe = |_| Err(Failure::NeedsAuth);
    press(&mut app, "overview-history/setup");
    command(&mut app, "history-consent");
    assert!(app.services["codex"].account_consent);
    assert!(!app.services["codex"].account_job.busy());
    app.dispatch(app.render().settings_back().unwrap()).unwrap();
    pump(&mut app);
    let partial = page(&app);
    assert!(partial.contains(&Action::Command("overview-history/off".into())));
    assert!(
        items(&partial)
            .any(|item| matches!(item, Item::Row(r) if r.title == "Finish ChatGPT history setup"))
    );
    press(&mut app, "overview-history/setup");
    assert!(app.catalog.focus_history);
    assert!(
        app.render()
            .rows
            .iter()
            .any(|r| r.action == Some(Action::Command("set/profile_token".into())))
    );
    // Only field names are supplied. The fixture vault is empty.
    app.prefs.collection_disabled = vec!["codex".into()];
    app.prefs.limits_disabled = vec!["codex".into()];
    app.prefs
        .monitor("codex")
        .unwrap()
        .fields
        .extend(["profile_token".into(), "profile_account".into()]);
    app.prefs.save(&app.paths.root).unwrap();
    app.dispatch(app.render().settings_back().unwrap()).unwrap();
    pump(&mut app);
    let ready = page(&app);
    assert!(ready.can_refresh && !ready.refreshing);
    assert!(
        items(&ready)
            .any(|item| matches!(item, Item::Row(r) if r.title == "Account history settings"))
    );
    command(&mut app, "usage-refresh/codex");
    let pending = page(&app);
    assert!(pending.refreshing && note(&pending, "Checking account history"));
    let ticket = app.services.get_mut("codex").unwrap().account_job.begin();
    app.complete(Completed::History(ticket, Err(Failure::NeedsAuth)))
        .unwrap();
    let failed = page(&app);
    assert!(failed.can_refresh && !failed.refreshing);
    assert!(failed.contains(&Action::Command("overview-history/setup".into())));
    assert!(!note(&failed, "Checking account history"));
    command(&mut app, "usage-refresh/codex");
    assert!(app.services["codex"].account_job.busy());
    let ticket = app.services.get_mut("codex").unwrap().account_job.begin();
    app.complete(Completed::History(ticket, Err(Failure::RateLimited)))
        .unwrap();
    let held = page(&app);
    assert!(!held.can_refresh && !held.refreshing);
    assert!(items(&held).any(|i| matches!(i, Item::Warning(s) if s.contains("rate limited"))));
    app.history_limited_until = Some(Instant::now());
    assert!(page(&app).can_refresh);
    press(&mut app, "overview-history/off");
    assert!(!page(&app).can_refresh);
    assert!(app.stop());
}

#[test]
fn disconnecting_the_active_service_drops_only_its_saved_usage_search() {
    for section in [Section::Usage, Section::General, Section::Providers] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        analysis::install_index(&p);
        let mut app = analysis::open_usage(p);
        app.dispatch(Action::Connect("claude".into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        press(&mut app, "source/codex");
        if section != Section::Usage {
            app.dispatch(Action::OpenSection(section)).unwrap();
        }
        let query = if section == Section::Usage {
            "Unique Detailed"
        } else {
            "codex"
        };
        app.dispatch(Action::Search(query.into())).unwrap();
        pump(&mut app);
        if section == Section::Usage {
            press(&mut app, "usage/limits");
            assert!(page(&app).contains(&Action::SelectProvider("codex".into())));
        }
        app.dispatch(Action::SelectProvider("codex".into()))
            .unwrap();
        assert_eq!(app.provider_search, query);
        command(&mut app, "expand/connection");
        app.dispatch(Action::Disconnect("codex".into())).unwrap();
        app.dispatch(app.render().settings_back().unwrap()).unwrap();
        pump(&mut app);
        assert_eq!(app.source, Source::Claude);
        assert_eq!(app.section, section);
        if section == Section::Usage {
            assert!(app.search.is_empty() && app.usage.current.query.is_empty());
            assert!(app.selection.search.is_empty() && app.usage.lists.matches.is_none());
        } else {
            assert_eq!(app.search, query);
        }
        assert!(app.stop());
    }
}

#[test]
fn claude_waiting_links_to_status_line_setup_before_retrying_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    app.fetch = |_| Err(Failure::Waiting);
    app.dispatch(Action::Connect("claude".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    pump(&mut app);
    press(&mut app, "source/claude");
    press(&mut app, "usage/limits");
    if !app.prefs.allows_limits("claude") {
        press(&mut app, "local-limits/claude");
    }
    assert_eq!(app.services["claude"].failure, Some(Failure::Waiting));
    for (ko, path, next) in [
        (
            false,
            "Connection settings → Connect status line",
            "new Claude Code session",
        ),
        (
            true,
            "연결 설정 → Claude 상태 줄 연결",
            "새 Claude Code 세션",
        ),
    ] {
        app.prefs.ko = ko;
        let limits = page(&app);
        assert!(items(&limits).any(|i| matches!(i, Item::Warning(s)
            if s.split_once(path).is_some_and(|(_, rest)| rest.contains(next)))));
        let settings = Action::SelectProvider("claude".into());
        assert!(limits.contains(&settings));
        app.dispatch(settings).unwrap();
        assert!(
            app.render()
                .rows
                .iter()
                .any(|r| r.action == Some(Action::Command("claude-hook".into())))
        );
        app.dispatch(app.render().settings_back().unwrap()).unwrap();
        pump(&mut app);
    }
    assert!(app.stop());
}
