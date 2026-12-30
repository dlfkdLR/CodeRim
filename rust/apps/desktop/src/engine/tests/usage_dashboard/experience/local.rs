//! Synthetic service discovery, incomplete sessions and retained readings.
use super::*;
use coderim_presentation::widget::{Page, Route};
use jiff::ToSpan;

fn warning(page: &UsagePage, part: &str) -> bool {
    items(page).any(|item| matches!(item, Item::Warning(text) if text.contains(part)))
}

fn single_notice(page: &UsagePage) -> &str {
    let notices = items(page)
        .filter_map(|item| match item {
            Item::Warning(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(notices.len(), 1, "{notices:?}");
    notices[0]
}

fn no_totals(page: &UsagePage) {
    assert!(
        !items(page).any(|i| matches!(i, Item::Today(..) | Item::History(_) | Item::Metric(_)))
    );
    assert!(charts(page).is_empty());
}

fn discovered_pair(dir: &tempfile::TempDir) -> App {
    let p = paths(dir, Profile::Mac);
    input(&p);
    for (path, name) in [
        (&p.codex, "a@example.invalid"),
        (&p.claude, "b@example.invalid"),
    ] {
        fs::create_dir_all(path).unwrap();
        fs::write(path.join("identity.mock"), name).unwrap();
    }
    let mut app = App::open(
        p,
        mpsc::channel().0,
        Some(Arc::new(Memory::default())),
        |_| panic!("Viewing local usage must not request account limits"),
    )
    .unwrap();
    app.probe = probe_fixture;
    app.local_profiles.lookup = Some(|r| probe_fixture(r).map(providers::LocalSignIn::Account));
    app.start();
    pump(&mut app);
    assert_eq!(app.section, Section::General);
    assert_eq!(app.prefs.ordered, ["codex", "claude"]);
    app
}

#[test]
fn general_view_usage_keeps_locally_detected_services_and_languages_separate() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = discovered_pair(&dir);
    for (id, ko) in [("codex", false), ("claude", true), ("codex", true)] {
        app.prefs.ko = ko;
        assert!(!app.prefs.allows_limits(id));
        app.dispatch(Action::OpenWidget(Route {
            page: Page::Overview,
            provider: id.into(),
        }))
        .unwrap();
        pump(&mut app);
        let summary = page(&app);
        assert_eq!(app.source.as_str(), id);
        assert!(summary.tabs[0].selected && summary.can_refresh);
        assert_eq!(summary.providers.len(), 2);
        assert!(
            summary
                .account
                .as_ref()
                .unwrap()
                .title
                .contains(if id == "codex" {
                    "a@example"
                } else {
                    "b@example"
                })
        );
        if id == "codex" {
            assert_eq!(week(&summary).series[0].count, 1200);
        } else {
            no_totals(&summary);
            assert!(note(&summary, "Claude Code 세션을 시작"));
        }
        // Limits setup is already one tab away from either Overview.
        // Looking at the switch must not grant permission to use it.
        press(&mut app, "usage/limits");
        let limits = page(&app);
        let toggle = Action::Command(format!("local-limits/{id}"));
        assert!(
            items(&limits)
                .any(|i| matches!(i, Item::Toggle(t) if t.action == toggle && !t.selected))
        );
        assert!(limits.contains(&Action::SelectProvider(id.into())));
        assert!(!app.prefs.allows_limits(id));
        press(&mut app, "usage/analytics");
        let analytics = page(&app);
        assert!(analytics.tabs[1].selected);
        if id == "codex" {
            assert_eq!(total(&app), 1200);
            assert_eq!(
                charts(&analytics)[0].points[6].values.as_deref(),
                Some([600, 400, 200].as_slice())
            );
            assert!(
                !analytics
                    .sections
                    .iter()
                    .any(|s| s.title == "Messages, tools and skills")
            );
        } else {
            no_totals(&analytics);
            assert!(note(&analytics, "Claude Code 세션을 시작"));
            assert!(analytics.contains(&Action::Command("usage/range/all".into())));
        }
        assert!(!app.prefs.allows_limits(id));
        app.dispatch(Action::OpenSection(Section::General)).unwrap();
        pump(&mut app);
    }
    assert!(app.stop());
}

#[test]
fn collapsed_lists_keep_the_selected_date_visible_and_clearable_even_on_empty_days() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    let clear = Action::Command("usage/clear-date".into());
    for (list, ko) in [("sessions", false), ("projects", true)] {
        app.prefs.ko = ko;
        press(&mut app, &format!("usage/open/{list}"));
        press(&mut app, "usage/range/7");
        let scope = if ko {
            "이 Mac의 모든 계정"
        } else {
            "This Mac · all accounts"
        };
        assert!(page(&app).sections[0].subtitle.contains(scope));
        press(&mut app, "usage/show-analysis");
        press(&mut app, "bucket/0");
        let date = app.selection.bucket.clone().unwrap();
        assert_eq!(total(&app), 0);
        for expanded in [true, false] {
            if !expanded {
                press(&mut app, "usage/show-analysis");
            }
            let current = page(&app);
            assert!(
                current.sections[0]
                    .content
                    .iter()
                    .any(|i| matches!(i, Item::Row(r)
                if r.action.as_ref() == Some(&clear) && r.title.contains(&date)
                    && r.title.ends_with(if ko { "0 토큰" } else { "0 tokens" })))
            );
            assert_eq!(
                items(&current)
                    .filter(|i| matches!(i, Item::Row(r) if r.action.as_ref() == Some(&clear)))
                    .count(),
                1
            );
            assert_eq!(!charts(&current).is_empty(), expanded);
        }
        press(&mut app, "usage/clear-date");
        assert_eq!(total(&app), 1200);
        assert!(app.selection.bucket.is_none());
        assert_eq!(app.selection.range, analytics::Range::Seven);
        assert!(!rows(&page(&app)).is_empty());
        assert!(charts(&page(&app)).is_empty());
        press(&mut app, "usage/back");
    }
    assert!(app.stop());
}

#[test]
fn back_from_an_idle_day_restores_the_session_provider_and_analytics_day() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    input(&p);
    let project = p.claude.join("projects/Lyra");
    fs::create_dir_all(&project).unwrap();
    let event = serde_json::json!({
        "type":"assistant", "timestamp":Timestamp::now().to_string(), "sessionId":"synthetic",
        "cwd":"/synthetic/Lyra", "message":{"id":"reply","role":"assistant","model":"claude-sonnet-4-6",
        "usage":{"input_tokens":180,"output_tokens":20}}
    });
    fs::write(project.join("synthetic.jsonl"), format!("{event}\n")).unwrap();
    let mut app = analysis::open_usage(p);
    app.dispatch(Action::Connect("claude".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    pump(&mut app);
    press(&mut app, "source/claude");
    press(&mut app, "usage/analytics");
    press(&mut app, "bucket/6");
    pick(&mut app, "expand/session/0");
    let selected = app.selection.clone();
    let origin = page(&app).destination;
    pick(&mut app, "pick/session/0");
    assert_eq!(
        page(&app).sections[0].subtitle,
        "This Mac · selected session"
    );
    press(&mut app, "bucket/0");
    assert_eq!(total(&app), 0);
    let idle = page(&app);
    assert!(idle.contains(&Action::Command("usage/clear-date".into())));
    assert!(!idle.sections.iter().any(|s| s.title == "Selection"));
    press(&mut app, "usage/back");
    assert_eq!(app.selection, selected);
    assert_eq!(app.source, Source::Claude);
    assert_eq!(total(&app), 200);
    let restored = page(&app);
    assert_eq!(restored.destination, origin);
    assert!(restored.tabs[1].selected);
    assert_eq!(restored.sections[0].subtitle, "This Mac · all accounts");
    assert!(charts(&restored)[0].points[6].selected);
    assert!(rows(&restored).iter().any(|r| r.expanded == Some(true)));
    assert!(charts(&restored).iter().all(|c| c.unit != Unit::UsdNanos));
    press(&mut app, "bucket/0");
    let idle = page(&app);
    assert!(!idle.sections.iter().any(|s| matches!(
        s.title.as_str(),
        "Model activity" | "Top sessions" | "Top projects"
    )));
    press(&mut app, "usage/clear-date");
    assert_eq!(total(&app), 200);
    assert!(app.stop());
}

#[test]
fn stale_or_incomplete_reports_do_not_compare_estimates_to_an_unverified_baseline() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    press(&mut app, "usage/open/usage");
    let comparisons = |p: &UsagePage| {
        let tokens = note(p, "vs. same time last period");
        let cost = items(p)
            .any(|i| matches!(i, Item::Row(r) if r.title.starts_with("Prior API estimate")));
        let model = rows(p)
            .iter()
            .any(|r| r.subtitle.contains(" · +") || r.subtitle.contains("provisional"));
        (tokens, cost, model)
    };
    assert_eq!(comparisons(&page(&app)), (false, false, false));
    let now = Timestamp::now().to_zoned(app.zone.clone());
    for days in [8, 14] {
        let date = now.checked_sub(days.days()).unwrap().timestamp();
        let id = format!("previous-{days}");
        fs::write(
            app.paths.codex.join("sessions").join(format!("{id}.jsonl")),
            analysis::usage_log(&id, "/synthetic/Previous", 200, date),
        )
        .unwrap();
    }
    app.local("codex", jobs::Operation::Scan);
    pump(&mut app);
    assert_eq!(comparisons(&page(&app)), (true, true, true));
    app.services
        .get_mut("codex")
        .unwrap()
        .provider
        .local_usage
        .as_mut()
        .unwrap()
        .updated_at = Some(Timestamp::UNIX_EPOCH);
    assert_eq!(comparisons(&page(&app)), (false, false, false));
    assert!(app.stop());
}

#[test]
fn estimates_keep_unpriced_models_out_of_the_cost_chart_and_explain_partial_coverage() {
    for mixed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        let folder = p.codex.join("sessions");
        fs::create_dir_all(&folder).unwrap();
        let entry = analysis::usage_log("unknown", "/synthetic/Sample", 350, Timestamp::now());
        fs::write(
            folder.join("unknown.jsonl"),
            entry.replace("gpt-5.5", "unpriced-model"),
        )
        .unwrap();
        if mixed {
            input(&p);
        }
        let mut app = analysis::open_usage(p);
        press(&mut app, "usage/overview");
        for ko in [false, true] {
            app.prefs.ko = ko;
            let label = if ko {
                "API 단가 기준 추정액"
            } else {
                "Estimated API cost"
            };
            let expected = match (ko, mixed) {
                (false, false) => "No pricing",
                (true, false) => "단가 미확인",
                (false, true) => "USD 0.009200 · partial",
                (true, true) => "USD 0.009200 · 부분 합계",
            };
            assert!(note(&page(&app), label));
            press(&mut app, "usage/open/usage");
            let detail = page(&app);
            assert!(
                items(&detail)
                    .any(|i| matches!(i, Item::Row(r) if r.title == label && r.detail == expected))
            );
            assert!(warning(&detail, "350"));
            let cost = charts(&detail)
                .into_iter()
                .find(|c| c.unit == Unit::UsdNanos);
            if mixed {
                let point = &cost.unwrap().points[6];
                assert!(point.partial && point.description.contains("350"));
                assert_eq!(point.values, Some(vec![9_200_000]));
            } else {
                assert!(cost.is_none());
            }
            press(&mut app, "usage/back");
        }
        assert!(app.stop());
    }
}

#[test]
fn active_session_before_its_first_token_event_keeps_messages_and_avoids_start_prompts() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let log = input(&p);
    let time = Timestamp::now().to_string();
    let meta = serde_json::json!({"timestamp":time,"type":"session_meta","payload":{"id":"session-one","model":"gpt-5.5"}});
    let message = serde_json::json!({"timestamp":time,"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"synthetic"}]}});
    fs::write(log, format!("{meta}\n{message}\n")).unwrap();
    let mut app = analysis::open_usage(p);
    let analytics = page(&app);
    assert_eq!(total(&app), 0);
    assert!(note(&analytics, "No tokens recorded") && !note(&analytics, "Start a Codex"));
    let activity = charts(&analytics);
    assert_eq!(activity.len(), 1);
    assert_eq!(activity[0].unit, Unit::Events);
    assert_eq!(activity[0].series[0].count, 1);
    press(&mut app, "usage/overview");
    app.prefs.ko = true;
    let summary = page(&app);
    no_totals(&summary);
    assert!(note(&summary, "기기에 기록된 토큰이 없습니다"));
    assert!(!summary.contains(&Action::Command("usage/open/projects".into())));
    assert!(app.stop());
}

#[test]
fn index_only_chats_remain_reachable_without_a_zero_session_total() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    analysis::install_index(&p);
    for id in ["detailed-aa", "detailed-bb", "detailed-cc"] {
        fs::remove_file(p.codex.join("sessions").join(format!("{id}.jsonl"))).unwrap();
    }
    let mut app = analysis::open_usage(p);
    app.scan_activity();
    while app.activity.job.busy() {
        let result = app.results.recv_timeout(Duration::from_secs(10)).unwrap();
        app.complete(result).unwrap();
    }
    press(&mut app, "usage/overview");
    let summary = page(&app);
    no_totals(&summary);
    assert!(note(&summary, "No tokens recorded"));
    press(&mut app, "usage/open/sessions");
    let sessions = page(&app);
    assert!(sessions.sections[0].subtitle.is_empty());
    assert!(note(&sessions, "No sessions with recorded tokens"));
    assert!(
        sessions
            .sections
            .iter()
            .any(|s| s.subtitle.contains("excluded from local charts"))
    );
    assert!(items(&sessions).any(|i| matches!(i, Item::Row(r) if r.title == "Index only title")));
    press(&mut app, "usage/show-analysis");
    let expanded = page(&app);
    no_totals(&expanded);
    assert!(note(
        &expanded,
        "Usage charts appear once tokens are recorded"
    ));
    assert!(app.stop());
}

#[test]
fn hidden_analytics_points_to_the_matching_general_settings_control() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    for ko in [true, false] {
        if app.prefs.ko != ko {
            command(&mut app, "language");
            pump(&mut app);
        }
        command(&mut app, "detail");
        let disabled = page(&app);
        assert!(!disabled.supports("usage/analytics"));
        assert!(charts(&disabled).is_empty());
        let route = Action::OpenSection(Section::General);
        let row = items(&disabled)
            .find_map(|i| match i {
                Item::Row(r) if r.action.as_ref() == Some(&route) => Some(r),
                _ => None,
            })
            .unwrap();
        app.dispatch(route).unwrap();
        let advanced = Action::Command("expand/advanced".into());
        assert!(
            app.render()
                .rows
                .iter()
                .any(|r| r.action.as_ref() == Some(&advanced) && row.detail.contains(&r.title))
        );
        app.dispatch(advanced).unwrap();
        let detail = Action::Command("detail".into());
        assert!(
            app.render()
                .rows
                .iter()
                .any(|r| r.action.as_ref() == Some(&detail) && row.title.contains(&r.title))
        );
        app.dispatch(detail).unwrap();
        command(&mut app, "collapse/advanced");
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        assert!(page(&app).supports("usage/analytics"));
    }
    assert!(app.stop());
}

#[test]
fn failed_refresh_cannot_turn_an_empty_scan_into_measured_zeroes() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = analysis::open_usage(paths(&dir, Profile::Mac));
    let local = app
        .services
        .get_mut("codex")
        .unwrap()
        .provider
        .local_usage
        .as_mut()
        .unwrap();
    local.state = State::Stale;
    local.stale = true;
    app.failed.insert("codex".into());
    for tab in ["usage/overview", "usage/analytics"] {
        press(&mut app, tab);
        let empty = page(&app);
        no_totals(&empty);
        assert!(note(&empty, "Check access"));
        assert!(empty.contains(&Action::OpenSection(Section::Diagnostics)));
        assert!(!warning(&empty, "last available usage"));
        assert!(!empty.contains(&Action::Command("usage/open/today".into())));
    }
    assert!(app.stop());
}

#[test]
fn mismatched_cost_and_future_check_are_hidden_until_local_projection_catches_up() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    let price = "Estimated API cost";
    assert!(note(&page(&app), price));
    app.analysis.as_mut().unwrap().today_cost_tokens += 400;
    assert!(!note(&page(&app), price));
    app.analysis.as_mut().unwrap().today_cost_tokens -= 400;
    assert!(note(&page(&app), price));

    let future = Timestamp::from_second(Timestamp::now().as_second() + 600).unwrap();
    let local = app
        .services
        .get_mut("codex")
        .unwrap()
        .provider
        .local_usage
        .as_mut()
        .unwrap();
    local.updated_at = Some(future);
    local.periods_as_of = future;
    let stale = page(&app);
    assert!(
        !stale
            .sections
            .iter()
            .any(|s| s.subtitle.contains("Checked"))
    );
    assert!(charts(&stale).is_empty());
    press(&mut app, "usage/analytics");
    assert!(!note(&page(&app), "Checked"));
    let now = Timestamp::now();
    assert!(app.sync_calendar(now, app.zone.clone()));
    pump(&mut app);
    assert!(note(&page(&app), "Checked"));
    assert!(app.stop());
}

#[test]
fn stale_and_disabled_notices_precede_retained_values_even_in_collapsed_lists() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    app.services
        .get_mut("codex")
        .unwrap()
        .provider
        .local_usage
        .as_mut()
        .unwrap()
        .updated_at = Some(Timestamp::UNIX_EPOCH);
    let initial = page(&app);
    assert!(warning(&initial, "last available usage"));
    assert!(charts(&initial).is_empty());
    press(&mut app, "usage/analytics");
    let old = page(&app);
    assert!(matches!(items(&old).next(), Some(Item::Warning(_))));
    assert!(note(&old, "Checked 19"));
    assert!(!note(&old, "vs. same time last period"));
    assert!(charts(&old)[0].points[0].values.is_none());
    press(&mut app, "usage/overview");
    press(&mut app, "usage/open/projects");
    let list = page(&app);
    assert!(matches!(items(&list).next(), Some(Item::Warning(_))));
    assert!(warning(&list, "last available usage"));
    assert!(!rows(&list).is_empty() && charts(&list).is_empty());
    app.prefs.collection_disabled.push("codex".into());
    let disabled = page(&app);
    assert!(note(&disabled, "Collection is off"));
    assert!(!warning(&disabled, "last available usage"));
    assert!(disabled.contains(&Action::Command("pause/codex".into())));
    press(&mut app, "usage/show-analysis");
    let expanded = page(&app);
    assert_eq!(
        items(&expanded)
            .filter(|i| matches!(i, Item::Toggle(_)))
            .count(),
        1
    );
    assert!(!charts(&expanded).is_empty());
    assert!(app.stop());
}

#[test]
fn unresolved_selected_profile_directs_to_accounts_and_keeps_device_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    let key = opaque_id().unwrap();
    let monitor = app.prefs.monitor("codex").unwrap();
    monitor.accounts.push(key.clone());
    monitor.selected = Some(key);
    app.prefs.save(&app.paths.root).unwrap();
    app.local("codex", jobs::Operation::Reopen);
    pump(&mut app);
    for tab in ["usage/overview", "usage/analytics"] {
        press(&mut app, tab);
        let current = page(&app);
        assert!(warning(&current, "Check it in Accounts"));
        assert!(current.contains(&Action::OpenAccounts("codex".into())));
        assert!(!note(&current, "Start a Codex") && !note(&current, "Resume local collection"));
        assert_eq!(total(&app), 1200);
        if tab == "usage/overview" {
            assert!(charts(&current).is_empty());
        }
    }
    assert!(app.stop());
}

#[test]
fn unreadable_files_keep_observed_counts_and_do_not_manufacture_empty_days() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    app.stats.get_mut("codex").unwrap().unavailable = 1;
    app.analysis.as_mut().unwrap().stats.unavailable = 1;
    let partial = page(&app);
    assert!(charts(&partial).is_empty());
    assert!(warning(&partial, "Some session files could not be read"));
    assert!(items(&partial).any(|i| matches!(i, Item::Today(m, _) if m.value == Some(1200))));
    press(&mut app, "usage/analytics");
    let analytics = page(&app);
    assert!(single_notice(&analytics).starts_with("Some session files could not be read"));
    let points = &charts(&analytics)[0].points;
    assert!(
        points[..6]
            .iter()
            .all(|day| day.values.is_none() && day.partial)
    );
    assert!(points[6].partial && points[6].values.is_some());
    assert_eq!(total(&app), 1200);
    let inspect = Action::OpenSection(Section::Diagnostics);
    assert!(partial.contains(&inspect) && analytics.contains(&inspect));
    app.dispatch(inspect).unwrap();
    let diagnostics = app.render();
    assert_eq!(app.section, Section::Diagnostics);
    assert!(diagnostics.rows.iter().any(|r| r.title == "Log source"));
    assert!(
        diagnostics
            .rows
            .iter()
            .any(|r| r.title == "Unreadable sources")
    );
    assert!(app.inspection.expanded.contains("codex"));
    assert!(!app.inspection.expanded.contains("claude"));
    assert!(app.stop());
}

/// Add one known, unreadable record via the same synthetic storage used
/// by the report worker. No app files outside the fixture are touched.
fn incomplete(app: &mut App, at: Timestamp) {
    add_gap(app, at, "missing");
}

fn add_gap(app: &mut App, at: Timestamp, reason: &str) {
    let mut db = coderim_storage::Store::open(&app.paths.db(app.source), app.source).unwrap();
    let mut tx = db.begin(db.version().unwrap()).unwrap();
    tx.evidence(
        &format!("synthetic-{}", at.as_millisecond()),
        &coderim_ingest::Evidence {
            occurred_ms: at.as_millisecond(),
            sub_ms_ns: 0,
            position: 1,
            reason: reason.into(),
        },
    )
    .unwrap();
    tx.commit().unwrap();
    drop(db);
    app.local(app.source.as_str(), jobs::Operation::Reopen);
    pump(app);
}

#[test]
fn missing_interval_is_a_gap_in_tokens_and_costs_and_can_be_deselected() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    let yesterday = Timestamp::now()
        .to_zoned(app.zone.clone())
        .checked_sub(1.day())
        .unwrap()
        .timestamp();
    incomplete(&mut app, yesterday);
    let overview = page(&app);
    let recent = week(&overview);
    assert!(recent.points[5].partial && recent.points[5].values.is_none());
    assert!(recent.points[5].description.contains("No verified tokens"));
    assert_eq!(recent.points[4].values, Some(vec![0]));
    assert!(!recent.points[4].partial && !recent.points[6].partial);
    assert_eq!(recent.points[6].values, Some(vec![1200]));
    assert_eq!(recent.series[0].count, 1200);
    press(&mut app, "usage/open/usage");
    let history = page(&app);
    let plots = charts(&history);
    assert_eq!(plots.len(), 2);
    for chart in plots {
        let missing = &chart.points[5];
        assert!(missing.partial && missing.values.is_none());
        assert!(missing.description.contains("No verified tokens"));
        assert!(
            !missing.description.contains("0 tokens") && !missing.description.contains("USD 0")
        );
        assert!(
            chart.points[4]
                .values
                .as_ref()
                .unwrap()
                .iter()
                .all(|v| *v == 0)
        );
    }
    press(&mut app, "bucket/5");
    let selected = page(&app);
    let missing_date = &charts(&selected)[0].points[5].axis;
    let notice = single_notice(&selected);
    assert!(
        notice.starts_with(&format!("Selected {missing_date} · ")),
        "{notice}"
    );
    assert!(notice.contains("Incomplete records prevent a reliable token count"));
    assert!(!notice.contains("verified tokens only"));
    assert!(!selected.sections.iter().any(|s| s.title == "Selection"));
    assert!(!items(&selected).any(|i| matches!(i, Item::Legend(_))));
    assert!(
        items(&selected)
            .any(|i| matches!(i, Item::Row(r) if r.title.contains("No verified tokens")))
    );
    press(&mut app, "usage/clear-date");
    assert_eq!(total(&app), 1200);
    assert!(app.stop());
}

#[test]
fn verified_day_without_activity_is_zero_until_incomplete_evidence_arrives() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let mut app = analysis::open_usage(p.clone());
    let yesterday = Timestamp::now()
        .to_zoned(app.zone.clone())
        .checked_sub(1.day())
        .unwrap()
        .timestamp();
    fs::write(
        input(&p),
        analysis::usage_log("prior", "/synthetic", 123, yesterday),
    )
    .unwrap();
    app.local("codex", jobs::Operation::Scan);
    pump(&mut app);
    press(&mut app, "usage/overview");
    let summary = page(&app);
    assert!(items(&summary).any(|i| matches!(i, Item::Today(m, _) if m.value == Some(0))));
    assert_eq!(week(&summary).points[6].values, Some(vec![0]));
    press(&mut app, "usage/open/today");
    let today = page(&app);
    no_totals(&today);
    assert!(note(&today, "No tokens recorded for this period"));
    incomplete(&mut app, Timestamp::now());
    let partial = page(&app);
    assert!(single_notice(&partial).contains("Incomplete records prevent a reliable token count"));
    assert!(!note(&partial, "No tokens recorded for this period"));
    press(&mut app, "usage/back");
    let summary = page(&app);
    assert!(!items(&summary).any(|i| matches!(i, Item::Today(..))));
    assert!(items(&summary).any(|i| matches!(i, Item::History(m) if m[2].value == Some(123))));
    let recent = week(&summary);
    assert!(recent.points[6].values.is_none() && recent.points[6].partial);
    assert_eq!(recent.points[5].values, Some(vec![123]));
    assert_eq!(recent.series[0].count, 123);
    assert!(app.stop());
}

#[test]
fn chart_names_affected_intervals_without_claiming_the_selected_day_is_incomplete() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    let now = Timestamp::now().to_zoned(app.zone.clone());
    for day in [3, 1] {
        incomplete(&mut app, now.checked_sub(day.days()).unwrap().timestamp());
    }
    press(&mut app, "usage/open/usage");
    for ko in [false, true] {
        app.prefs.ko = ko;
        let current = page(&app);
        let label = &charts(&current)[0].points[5].axis;
        let notice = single_notice(&current);
        assert!(notice.starts_with(label), "{notice}");
        assert!(notice.contains(if ko {
            "외 1개 구간"
        } else {
            "and 1 other interval"
        }));
        assert!(notice.contains(if ko {
            "확인된 토큰만"
        } else {
            "verified tokens only"
        }));
        press(&mut app, "bucket/6");
        assert!(!app.analysis.as_ref().unwrap().data.partial);
        assert_eq!(single_notice(&page(&app)), notice);
        press(&mut app, "bucket/5");
        let missing = page(&app);
        let selected = single_notice(&missing);
        assert!(selected.starts_with(if ko { "선택 구간 " } else { "Selected " }));
        assert!(selected.contains(&charts(&current)[0].points[5].axis));
        assert!(selected.contains(if ko {
            "토큰 수를 확인할 수 없습니다"
        } else {
            "reliable token count"
        }));
        press(&mut app, "usage/clear-date");
        assert_eq!(single_notice(&page(&app)), notice);
    }
    assert!(app.stop());
}

#[test]
fn old_incomplete_records_do_not_hide_an_independently_verified_week() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    let old = Timestamp::now()
        .to_zoned(app.zone.clone())
        .checked_sub(62.days())
        .unwrap()
        .timestamp();
    incomplete(&mut app, old);
    for ko in [false, true] {
        app.prefs.ko = ko;
        let current = page(&app);
        assert_eq!(week(&current).series[0].count, 1200);
        assert!(single_notice(&current).contains(if ko { "일부 기록" } else { "Partial" }));
        assert!(
            items(&current).any(|item| matches!(item, Item::History(values)
                    if values[0].note.is_empty() && values[1].note.is_empty()
                    && !values[2].note.is_empty()))
        );
        press(&mut app, "usage/open/usage");
        assert!(!items(&page(&app)).any(|i| matches!(i, Item::Warning(_))));
        press(&mut app, "usage/back");
    }
    assert!(app.stop());
}

#[test]
fn refreshing_analytics_cannot_hide_a_measured_week_or_move_a_gap_to_today() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    let now = Timestamp::now().to_zoned(app.zone.clone());
    for age in [62, 1] {
        incomplete(&mut app, now.checked_sub(age.days()).unwrap().timestamp());
        let before = page(&app);
        let chart = week(&before);
        assert!(!chart.points[6].partial);
        assert_eq!(chart.points[5].partial, age == 1);
        assert!(!warning(&before, "today’s usage is incomplete"));
        app.analyze();
        assert!(app.query_job.busy() && app.analysis.is_none());
        let pending = page(&app);
        assert!(week(&pending) == chart);
        assert!(!warning(&pending, "today’s usage is incomplete"));
        let metrics =
            |page: &UsagePage| items(page).find(|i| matches!(i, Item::History(_))).cloned();
        assert!(metrics(&before).is_some() && metrics(&before) == metrics(&pending));
        pump(&mut app);
        assert!(week(&page(&app)) == chart);
    }
    assert!(app.stop());
}

#[test]
fn each_detected_service_keeps_its_own_missing_days_while_switching() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = discovered_pair(&dir);
    let projects = app.paths.claude.join("projects/Sample");
    fs::create_dir_all(&projects).unwrap();
    let now = Timestamp::now().to_zoned(app.zone.clone());
    let response = serde_json::json!({
        "type": "assistant", "timestamp": now.timestamp().to_string(), "sessionId": "sample",
        "message": {"id": "reply", "role": "assistant", "model": "claude-sonnet-4-6",
            "usage": {"input_tokens": 180, "output_tokens": 20}}
    });
    fs::write(projects.join("sample.jsonl"), format!("{response}\n")).unwrap();
    app.dispatch(Action::Refresh).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    pump(&mut app);
    assert_eq!(app.source, Source::Codex);
    incomplete(&mut app, now.checked_sub(1.day()).unwrap().timestamp());
    press(&mut app, "source/claude");
    incomplete(&mut app, now.checked_sub(3.days()).unwrap().timestamp());
    for (source, gap, tokens) in [("codex", 5, 1200), ("claude", 3, 200), ("codex", 5, 1200)] {
        press(&mut app, &format!("source/{source}"));
        let summary = page(&app);
        let chart = week(&summary);
        assert_eq!(chart.series[0].count, tokens);
        for (index, point) in chart.points.iter().enumerate() {
            assert_eq!(point.partial, index == gap);
            assert_eq!(point.values.is_none(), index == gap);
        }
        assert!(!app.prefs.allows_limits(source));
    }
    assert!(app.stop());
}

#[test]
fn a_missing_record_today_qualifies_overview_totals_only_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    incomplete(&mut app, Timestamp::now());
    let current = page(&app);
    assert!(single_notice(&current).contains("today’s usage is incomplete"));
    let recent = week(&current);
    assert!(recent.points[6].partial && recent.points[6].description.contains("Partial history"));
    assert!(recent.title.contains("● Partial") && !recent.title.contains("— Unknown"));
    assert_eq!(recent.points[6].values, Some(vec![1200]));
    assert_eq!(recent.series[0].count, 1200);
    assert!(
        items(&current).any(|i| matches!(i, Item::Today(total, _) if total.value == Some(1200)))
    );
    assert!(
        items(&current).any(
            |i| matches!(i, Item::History(values) if values.iter().all(|m| !m.note.is_empty()))
        )
    );
    press(&mut app, "usage/open/usage");
    press(&mut app, "bucket/6");
    let selected = page(&app);
    assert!(single_notice(&selected).contains("verified tokens only"));
    assert!(single_notice(&selected).starts_with("Selected "));
    assert_eq!(total(&app), 1200);
    assert!(app.stop());
}

#[test]
fn oversized_lines_and_missing_baselines_are_explained_in_the_affected_range() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    let yesterday = Timestamp::now()
        .to_zoned(app.zone.clone())
        .checked_sub(1.day())
        .unwrap()
        .timestamp();
    add_gap(&mut app, yesterday, coderim_ingest::UNRESOLVED_BASELINE);
    let file = app.paths.codex.join("sessions/private-example-path.jsonl");
    let mut log = vec![b'x'; coderim_ingest::MAX_LINE_BYTES + 1];
    log.push(b'\n');
    fs::write(file, log).unwrap();
    app.local("codex", jobs::Operation::Scan);
    pump(&mut app);
    press(&mut app, "usage/open/usage");
    for ko in [true, false] {
        app.prefs.ko = ko;
        let screen = page(&app);
        let notice = single_notice(&screen);
        assert!(
            notice.contains("1 MiB") && notice.contains(&charts(&screen)[0].points[6].axis),
            "{notice}"
        );
        assert!(!notice.contains("private-example-path"));
        assert_eq!(total(&app), 1200);
        press(&mut app, "bucket/5");
        let gap = page(&app);
        let notice = single_notice(&gap);
        assert!(
            notice.contains(if ko {
                "이전 누적값"
            } else {
                "earlier token count"
            }),
            "{notice}"
        );
        assert!(!notice.contains("1 MiB"));
        assert!(charts(&gap).iter().all(|c| c.points[5].values.is_none()));
        press(&mut app, "bucket/6");
        assert!(single_notice(&page(&app)).contains("1 MiB"));
        assert_eq!(total(&app), 1200);
        press(&mut app, "usage/clear-date");
    }
    assert!(app.stop());
}

#[test]
fn incomplete_first_record_does_not_offer_a_zero_or_an_unnecessary_login() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = analysis::open_usage(paths(&dir, Profile::Mac));
    add_gap(
        &mut app,
        Timestamp::now(),
        coderim_ingest::UNRESOLVED_BASELINE,
    );
    let state = page(&app);
    no_totals(&state);
    assert!(single_notice(&state).contains("earlier token count"));
    assert!(!note(&state, "Start a Codex") && !note(&state, "sign in"));
    assert!(app.stop());
}

#[test]
fn a_partial_week_ignores_analytics_filters_and_cannot_follow_a_stale_projection() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = overview(&dir);
    let now = Timestamp::now().to_zoned(app.zone.clone());
    incomplete(&mut app, now.checked_sub(3.days()).unwrap().timestamp());
    let baseline = page(&app);
    assert!(week(&baseline).points[3].partial && week(&baseline).points[3].values.is_none());
    assert!(!week(&baseline).title.contains("● Partial"));
    assert!(week(&baseline).title.contains("— Unknown"));
    press(&mut app, "usage/analytics");
    press(&mut app, "usage/range/30");
    press(&mut app, "usage/group/model");
    press(&mut app, "bucket/26");
    press(&mut app, "usage/overview");
    assert!(week(&page(&app)) == week(&baseline));
    app.prefs.ko = true;
    let localized = page(&app);
    assert!(
        week(&localized).points[3]
            .description
            .contains("확인된 토큰 없음")
    );
    assert!(!week(&localized).points[3].description.contains("0 토큰"));

    let provider = app.services["codex"].provider.clone();
    let stamp = provider.history.as_ref().unwrap().updated_at;
    // A cached or externally supplied partial history does not carry the
    // original worker's day flags, even if every other value exactly matches.
    let service = app.services.get_mut("codex").unwrap();
    let current = service.local_job.begin();
    assert!(service.apply_local(&current, provider));
    assert!(service.coverage_at(stamp).is_none());
    assert!(charts(&page(&app)).is_empty());
    assert!(app.stop());
}
