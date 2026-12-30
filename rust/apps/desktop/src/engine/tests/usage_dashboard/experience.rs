//! The Mac summary, drill-down and empty states must describe the same data.
use super::*;

mod local;
mod recovery;

fn items(page: &UsagePage) -> impl Iterator<Item = &Item> {
    page.sections.iter().flat_map(|s| &s.content)
}

fn note(page: &UsagePage, part: &str) -> bool {
    items(page).any(|item| matches!(item, Item::Text(text) if text.contains(part)))
}

fn disclosed(page: &UsagePage, command: &str) -> Option<bool> {
    let action = Action::Command(command.into());
    items(page).find_map(|item| match item {
        Item::Disclosure(choice) if choice.action == action => Some(choice.selected),
        _ => None,
    })
}

fn overview(dir: &tempfile::TempDir) -> App {
    let fixture = paths(dir, Profile::Mac);
    input(&fixture);
    let mut app = analysis::open_usage(fixture);
    press(&mut app, "usage/overview");
    app
}

#[test]
fn no_providers_offers_automatic_discovery_unless_collection_is_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    pump(&mut app);
    // Only the synthetic sessions in this fixture are eligible for discovery.
    app.local_profiles.lookup = Some(|r| probe_fixture(r).map(providers::LocalSignIn::Account));
    app.probe = probe_fixture;
    let automatic = page(&app);
    assert!(!automatic.search_enabled && automatic.providers.is_empty());
    assert!(automatic.sections[0].subtitle.contains("then refresh"));
    let refresh = Action::Command("detect-local".into());
    assert!(automatic.contains(&refresh));
    app.prefs.collection_disabled = vec!["codex".into()];
    let one = page(&app);
    assert!(one.sections[0].subtitle.contains("Use Claude Code"));
    assert!(!one.sections[0].subtitle.contains("Codex"));
    app.prefs.collection_disabled.push("claude".into());
    let disabled = page(&app);
    assert!(disabled.sections[0].subtitle.contains("provider settings"));
    assert!(disabled.contains(&Action::OpenSection(Section::Providers)));
    assert!(!disabled.contains(&refresh));
    app.prefs.collection_disabled.clear();
    input(&app.paths);
    press(&mut app, "detect-local");
    assert_eq!(app.prefs.ordered, ["codex"]);
    assert!(!app.prefs.allows_limits("codex"));
    assert_eq!(week(&page(&app)).series[0].count, 1200);
    assert!(app.stop());
}

#[test]
fn history_setup_keeps_the_account_label_unique_and_does_not_grant_consent() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    app.services.get_mut("codex").unwrap().provider.plan = Some("DEFAULT LOGIN".into());
    let summary = page(&app);
    assert_eq!(summary.account.unwrap().title, "Monitoring · Default login");
    let previous = app.prefs.clone();
    press(&mut app, "overview-history/setup");
    assert_eq!(app.section, Section::Providers);
    assert_eq!(app.selected.as_deref(), Some("codex"));
    assert!(app.catalog.focus_history);
    assert!(!app.services["codex"].account_consent);
    assert_eq!(
        app.prefs.monitors["codex"].fields,
        previous.monitors["codex"].fields
    );
    assert!(app.stop());
}

#[test]
fn today_counts_cache_inside_input_and_preserves_the_exact_price_in_detail() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    let summary = page(&app);
    assert_eq!(summary.sections[0].subtitle, "This Mac · all accounts");
    let Item::Today(total, parts) = &summary.sections[0].content[0] else {
        panic!("Expected today's local total");
    };
    assert_eq!(total.value, Some(1200));
    assert_eq!(
        parts
            .iter()
            .map(|m| (m.title.as_str(), m.value))
            .collect::<Vec<_>>(),
        [
            ("Input", Some(1000)),
            ("Cached within input", Some(400)),
            ("Output", Some(200))
        ]
    );
    assert!(note(&summary, "< USD 0.01"));
    assert!(summary.sections[1].subtitle.contains("Last activity"));
    press(&mut app, "usage/open/today");
    assert!(
        items(&page(&app))
            .any(|item| matches!(item, Item::Row(row) if row.detail == "USD 0.009200"))
    );
    press(&mut app, "usage/back");
    app.prefs.ko = true;
    let ko = page(&app);
    assert!(note(&ko, "USD 0.01 미만"));
    assert!(
        items(&ko).any(|i| matches!(i, Item::Today(_, rows) if rows[1].title == "입력 중 캐시"))
    );
    app.prefs.cached = false;
    app.prefs.show_time = false;
    app.prefs.show_cost = false;
    let simpler = page(&app);
    assert!(!note(&simpler, "USD"));
    assert_eq!(simpler.sections[1].subtitle, "이 Mac");
    assert!(
        items(&simpler)
            .any(|i| matches!(i, Item::Today(m, rows) if m.value == Some(1200) && rows.len() == 2))
    );
    assert!(app.stop());
}

#[test]
fn overview_estimates_distinguish_zero_small_partial_and_unknown_amounts() {
    use coderim_domain::pricing::{Breakdown, Estimate};
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    for (nanos, excluded_tokens, expected) in [
        (Some(0), 0, "USD 0.00"),
        (Some(1), 0, "< USD 0.01"),
        (Some(10_000_000), 0, "USD 0.01"),
        (Some(1_995_000_000), 0, "USD 2.00"),
        (Some(1_994_999_999), 1, "USD 1.99 · partial"),
        (None, 1200, "No pricing"),
    ] {
        app.analysis.as_mut().unwrap().today_cost = Some(Estimate {
            subtotal: nanos.map(|input| Breakdown {
                input,
                ..Default::default()
            }),
            excluded_tokens,
            excluded_models: vec![],
        });
        let label = format!("Estimated API cost · {expected}");
        assert!(
            items(&page(&app)).any(|item| matches!(item, Item::Text(s) if s == &label)),
            "{label}"
        );
    }
    assert!(app.stop());
}

#[test]
fn account_history_is_opt_in_and_has_separate_totals_and_drill_downs() {
    use coderim_runtime::refresh::AccountHistory;
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    let measured = Timestamp::now();
    app.services.get_mut("codex").unwrap().account = Some(AccountHistory {
        daily: vec![],
        measured,
        as_of: measured.to_zoned(app.zone.clone()).date(),
        today: 8000,
        week: 9000,
        month: 12000,
        all: 17000,
    });
    let histories = |p: &UsagePage| {
        items(p)
            .filter_map(|i| match i {
                Item::History(metrics) => {
                    Some(metrics.iter().map(|v| v.value.unwrap()).collect::<Vec<_>>())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let remote = Action::Command("usage/account/week".into());
    let off = page(&app);
    assert_eq!(histories(&off), [[1200, 1200, 1200]]);
    assert!(!off.contains(&remote));
    app.services.get_mut("codex").unwrap().account_consent = true;
    let on = page(&app);
    assert_eq!(histories(&on), [[1200, 1200, 1200], [9000, 12000, 17000]]);
    assert!(on.contains(&remote) && on.contains(&Action::Command("usage/open/week".into())));
    assert!(items(&on).any(|i| matches!(i, Item::Today(m, _) if m.value == Some(1200))));
    press(&mut app, "usage/account/week");
    let account = page(&app);
    assert!(!account.search_enabled && charts(&account).is_empty());
    assert!(items(&account).any(|i| matches!(i, Item::Metric(m) if m.value == Some(9000))));
    press(&mut app, "usage/back");
    app.services.get_mut("codex").unwrap().account = None;
    let waiting = page(&app);
    assert_eq!(histories(&waiting), [[1200, 1200, 1200]]);
    assert!(!waiting.contains(&remote));
    assert!(app.stop());
}

#[test]
fn empty_or_unreadable_usage_retains_recovery_without_zero_totals_or_empty_charts() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = analysis::open_usage(paths(&dir, Profile::Mac));
    let empty = page(&app);
    assert!(note(&empty, "Start a Codex session"));
    assert_eq!(empty.sections.len(), 1);
    assert!(
        charts(&empty).is_empty() && empty.contains(&Action::Command("usage/range/all".into()))
    );
    app.analysis.as_mut().unwrap().stats.unavailable = 1;
    assert!(note(&page(&app), "Check access"));
    app.stats.get_mut("codex").unwrap().unavailable = 1;
    press(&mut app, "usage/overview");
    let overview = page(&app);
    assert!(note(&overview, "Check access") && !note(&overview, "Start a Codex"));
    assert!(!items(&overview).any(|i| matches!(i, Item::History(_) | Item::Today(_, _))));
    assert!(!overview.contains(&Action::Command("usage/open/projects".into())));
    assert!(overview.can_refresh);
    assert!(app.stop());
}

#[test]
fn limits_have_textual_severity_and_are_independent_of_local_collection() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    press(&mut app, "usage/limits");
    for (ko, used, expected) in [
        (true, 90., "10% 남음 · 90% 사용 · 위험"),
        (false, 75., "25% left · 75% used · Low"),
    ] {
        app.prefs.ko = ko;
        app.services
            .get_mut("codex")
            .unwrap()
            .provider
            .limits
            .windows[0]
            .used_percent = Some(used);
        assert!(items(&page(&app)).any(|i| matches!(i, Item::Limit(l) if l.reading == expected)));
    }
    assert_eq!(disclosed(&page(&app), "usage/all-limits"), Some(false));
    press(&mut app, "usage/all-limits");
    let expanded = page(&app);
    assert_eq!(disclosed(&expanded, "usage/all-limits"), Some(true));
    assert_eq!(expanded.sections[1].title, "All providers");
    press(&mut app, "local-limits/codex");
    let disabled = page(&app);
    assert!(app.prefs.collects("codex") && !app.prefs.allows_limits("codex"));
    assert!(!items(&disabled).any(|i| matches!(i, Item::Limit(_))));
    assert!(note(&disabled, "Turn on account checks"));
    assert_eq!(disabled.sections[1].title, "Usage on this Mac");
    for key in ["extra", "credits", "usage/all-limits"] {
        assert!(!disabled.contains(&Action::Command(key.into())));
    }
    assert!(disabled.contains(&Action::Command("local-limits/codex".into())));
    press(&mut app, "pause/codex");
    press(&mut app, "usage/overview");
    let off = page(&app);
    assert!(note(&off, "Collection is off") && !off.can_refresh);
    assert!(charts(&off).is_empty());
    assert!(items(&off).any(|i| matches!(i, Item::Today(m, _) if m.value == Some(1200))));
    press(&mut app, "pause/codex");
    assert!(app.prefs.collects("codex") && !app.prefs.allows_limits("codex"));
    assert!(app.stop());
}

#[test]
fn disabling_codex_checks_keeps_the_other_providers_limits_available() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    app.dispatch(Action::OpenSection(Section::Providers))
        .unwrap();
    app.dispatch(Action::Connect("claude".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    pump(&mut app);
    press(&mut app, "source/codex");
    press(&mut app, "usage/limits");
    press(&mut app, "local-limits/codex");
    press(&mut app, "usage/all-limits");
    let mixed = page(&app);
    assert!(mixed.contains(&Action::Command("extra".into())));
    assert!(!mixed.contains(&Action::Command("credits".into())));
    assert!(mixed.contains(&Action::SelectProvider("claude".into())));
    assert!(app.stop());
}

#[test]
fn list_navigation_keeps_one_date_filter_and_labels_unfiltered_session_totals() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    analysis::install_index(&fixture);
    let mut app = analysis::open_usage(fixture);
    press(&mut app, "usage/overview");
    press(&mut app, "usage/open/projects");
    let list = page(&app);
    assert_eq!(list.sections[0].controls[0].title, "Date range");
    assert!(charts(&list).is_empty());
    assert_eq!(disclosed(&list, "usage/show-analysis"), Some(false));
    press(&mut app, "usage/show-analysis");
    let expanded = page(&app);
    assert!(!charts(&expanded).is_empty());
    assert_eq!(disclosed(&expanded, "usage/show-analysis"), Some(true));
    assert_eq!(
        expanded
            .sections
            .iter()
            .flat_map(|b| &b.controls)
            .filter(|c| c.title == "Date range")
            .count(),
        1
    );
    press(&mut app, "usage/back");
    press(&mut app, "usage/open/sessions");
    app.dispatch(Action::Search("Unique Detailed".into()))
        .unwrap();
    pump(&mut app);
    let matches = page(&app);
    assert_eq!(rows(&matches).len(), 1);
    assert_eq!(rows(&matches)[0].count, 1200);
    let label = &matches.sections[0].subtitle;
    assert!(
        label.contains("Showing 1 of 3") && label.contains("1,950 tokens across all sessions"),
        "{label}"
    );
    assert!(app.stop());
}

fn week(page: &UsagePage) -> &Chart {
    let plots = charts(page);
    assert_eq!(plots.len(), 1);
    assert_eq!(plots[0].points.len(), 7);
    assert_eq!(plots[0].series.len(), 1);
    plots[0]
}

#[test]
fn overview_week_ignores_analytics_ranges_grouping_search_and_selection() {
    use jiff::ToSpan;
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    analysis::install_index(&fixture);
    let mut app = analysis::open_usage(fixture);
    let now = Timestamp::now().to_zoned(app.zone.clone());
    for (days, tokens) in [(1, 345), (6, 234), (7, 9000)] {
        let at = now.checked_sub(days.days()).unwrap().timestamp();
        let id = format!("earlier-{days}");
        fs::write(
            app.paths.codex.join("sessions").join(format!("{id}.jsonl")),
            analysis::usage_log(&id, "/synthetic/Previous", tokens, at),
        )
        .unwrap();
    }
    app.local("codex", jobs::Operation::Scan);
    pump(&mut app);
    press(&mut app, "usage/overview");
    let baseline = page(&app);
    let chart = week(&baseline);
    assert_eq!(chart.series[0].count, 2529);
    for (day, tokens) in chart.points.iter().zip([234, 0, 0, 0, 0, 345, 1950]) {
        assert_eq!(day.values, Some(vec![tokens]));
    }
    assert!(
        chart
            .points
            .iter()
            .all(|day| day.action.is_none() && !day.selected)
    );
    assert!(
        chart.points[6]
            .description
            .ends_with("1,950 tokens on this Mac")
    );
    let position = |matches: fn(&Item) -> bool| items(&baseline).position(matches).unwrap();
    let plot = position(|i| matches!(i, Item::Chart(_)));
    assert!(position(|i| matches!(i, Item::Links(_))) < plot);
    assert!(position(|i| matches!(i, Item::Row(_))) > plot);
    press(&mut app, "usage/analytics");
    press(&mut app, "usage/range/30");
    assert_eq!(total(&app), 11529);
    press(&mut app, "usage/group/model");
    press(&mut app, "bucket/29");
    assert!(app.selection.bucket.is_some());
    press(&mut app, "usage/overview");
    assert!(week(&page(&app)) == chart);
    press(&mut app, "usage/search/usage");
    app.dispatch(Action::Search("Unique Detailed".into()))
        .unwrap();
    pump(&mut app);
    assert_eq!(total(&app), 1200);
    press(&mut app, "usage/overview");
    assert!(week(&page(&app)) == chart);
    assert!(app.stop());
}

#[test]
fn overview_week_has_exact_local_voiceover_labels_after_a_time_zone_change() {
    use jiff::ToSpan;
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    for (zone, ko) in [("Asia/Seoul", true), ("America/Los_Angeles", false)] {
        let zone = TimeZone::get(zone).unwrap();
        app.prefs.ko = ko;
        let now = Timestamp::now();
        if app.sync_calendar(now, zone.clone()) {
            // A snapshot in the previous zone must disappear until the
            // local calendar projection completes.
            let pending = page(&app);
            assert!(charts(&pending).is_empty());
            assert!(!items(&pending).any(|i| matches!(i, Item::Today(..) | Item::History(_))));
            pump(&mut app);
        }
        let today = zone.to_datetime(now).date();
        let current = page(&app);
        for (i, point) in week(&current).points.iter().enumerate() {
            let date = today.checked_sub((6 - i as i64).days()).unwrap();
            let amount = if i == 6 { "1,200" } else { "0" };
            let label = if ko {
                format!(
                    "{} · 이 Mac에서 {amount} 토큰",
                    date.strftime("%Y년 %-m월 %-d일")
                )
            } else {
                format!(
                    "{} · {amount} tokens on this Mac",
                    date.strftime("%B %-d, %Y")
                )
            };
            assert_eq!(point.description, label);
            assert_eq!(point.values, Some(vec![if i == 6 { 1200 } else { 0 }]));
        }
    }
    assert!(app.stop());
}

#[test]
fn overview_week_is_omitted_when_history_cannot_be_trusted() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    week(&page(&app));
    let original = app.services["codex"].provider.clone();
    let cases: [fn(&mut Provider); 8] = [
        |p| p.history.as_mut().unwrap().state = State::Partial,
        |p| p.local_usage.as_mut().unwrap().state = State::Stale,
        |p| p.local_usage.as_mut().unwrap().history_complete = Some(false),
        |p| p.history.as_mut().unwrap().days.truncate(6),
        |p| {
            let days = &mut p.history.as_mut().unwrap().days;
            let n = days.len();
            days[n - 2].date = days[n - 1].date;
        },
        |p| p.history.as_mut().unwrap().days.last_mut().unwrap().tokens -= 1,
        |p| p.history.as_mut().unwrap().total_tokens += 1,
        |p| p.history.as_mut().unwrap().updated_at = Timestamp::UNIX_EPOCH,
    ];
    for mutate in cases {
        let provider = &mut app.services.get_mut("codex").unwrap().provider;
        provider.clone_from(&original);
        mutate(provider);
        assert!(charts(&page(&app)).is_empty());
    }
    app.services.get_mut("codex").unwrap().provider = original;
    app.prefs.show_detail = false;
    assert!(charts(&page(&app)).is_empty());
    app.prefs.show_detail = true;
    app.stats.get_mut("codex").unwrap().unavailable = 1;
    assert!(charts(&page(&app)).is_empty());
    assert!(app.stop());
}
