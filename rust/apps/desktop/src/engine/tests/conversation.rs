use super::*;
use serde_json::json;

fn conversation_logs(paths: &Paths) {
    let root = paths.codex.join("sessions");
    fs::create_dir_all(&root).unwrap();
    let time = Timestamp::now().to_string();
    let row = |kind: &str, payload: serde_json::Value| {
        json!({"type":kind,"timestamp":time,"payload":payload}).to_string() + "\n"
    };
    let mut log = row("session_meta", json!({"id":"main","model":"gpt-5.5"}));
    log += &row(
        "event_msg",
        json!({"type":"thread_settings_applied","thread_settings":{"service_tier":"priority"}}),
    );
    log += &row(
        "turn_context",
        json!({"turn_id":"private-turn","model":"gpt-5.5","effort":"xhigh"}),
    );
    log += &row(
        "response_item",
        json!({"type":"message","role":"user","content":[{"type":"input_text","text":"private-body-never-shown"}]}),
    );
    log += &row(
        "response_item",
        json!({"type":"function_call","name":"exec_unique","call_id":"call-1","arguments":json!({"cmd":"read /private-path/skills/synthetic-study/SKILL.md"}).to_string()}),
    );
    log += &row(
        "response_item",
        json!({"type":"custom_tool_call","name":"exec_unique","call_id":"call-2","input":"private-argument-never-shown"}),
    );
    let counts = json!({"input_tokens":90,"cached_input_tokens":0,"output_tokens":10});
    log += &row(
        "event_msg",
        json!({"type":"token_count","info":{"total_token_usage":counts,"last_token_usage":counts}}),
    );
    fs::write(root.join("main.jsonl"), log).unwrap();
    let mut child = row(
        "session_meta",
        json!({"id":"child","parent_thread_id":"main"}),
    );
    child += &row(
        "response_item",
        json!({"type":"custom_tool_call","name":"child_unique","call_id":"call-3","input":"private-argument-never-shown"}),
    );
    fs::write(root.join("child.jsonl"), child).unwrap();
}

fn click(app: &mut App, id: &str) {
    let key = Action::Command(id.into());
    let button = app
        .render()
        .rows
        .into_iter()
        .find_map(|row| row.action.filter(|a| *a == key))
        .unwrap_or_else(|| panic!("missing {id}"));
    app.dispatch(button).unwrap();
    pump(app);
}

fn total(app: &App) -> i64 {
    app.render()
        .chart
        .unwrap()
        .bars
        .iter()
        .map(|bar| bar.value)
        .sum()
}

#[test]
fn activity_views_follow_profile_filters_range_permission_and_privacy() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let fixture = paths(&dir, profile);
        conversation_logs(&fixture);
        let mut app = build(fixture.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        assert_eq!(total(&app), 100);
        click(&mut app, "conversation/messages");
        assert_eq!(total(&app), 1);
        assert!(
            app.render()
                .chart
                .unwrap()
                .title
                .contains("Messages by model")
        );
        click(&mut app, "conversation/tools");
        assert_eq!(total(&app), 3);
        assert!(rendered(&app).contains("child_unique"));
        click(&mut app, "conversation/series/0");
        assert_eq!(total(&app), 2);
        let bars = app.render().chart.unwrap().bars;
        assert_eq!(bars.len(), 7);
        let day = bars.into_iter().find(|b| b.value != 0).unwrap();
        command(&mut app, day.action.as_deref().unwrap());
        assert!(rendered(&app).contains("Selected day"));
        assert!(rendered(&app).contains("2 / 2"));
        click(&mut app, "conversation/clear-day");
        assert!(!rendered(&app).contains("Selected day"));
        assert_eq!(total(&app), 2);
        click(&mut app, "range/30");
        assert_eq!(app.render().chart.unwrap().bars.len(), 30);
        assert_eq!(total(&app), 3);
        command(&mut app, "agents");
        pump(&mut app);
        assert_eq!(total(&app), 2);
        assert!(!rendered(&app).contains("child_unique"));
        click(&mut app, "conversation/skills");
        assert_eq!(total(&app), 1);
        assert!(rendered(&app).contains("synthetic-study"));
        for secret in [
            "private-body-never-shown",
            "private-argument-never-shown",
            "private-path",
        ] {
            assert!(!rendered(&app).contains(secret));
        }
        let snapshot = fs::read_to_string(&fixture.snapshot).unwrap();
        assert!(!snapshot.contains("synthetic-study"));
        assert!(!snapshot.contains("exec_unique"));
        if app.paths.profile == Profile::Mac {
            command(&mut app, "usage/search/usage");
        }
        app.dispatch(Action::Search("gpt".into())).unwrap();
        pump(&mut app);
        assert!(rendered(&app).contains("Clear token filters"));
        assert!(!rendered(&app).contains("synthetic-study"));
        click(&mut app, "reset-filter");
        assert!(rendered(&app).contains("synthetic-study"));
        click(&mut app, "conversation/tokens");
        assert_eq!(total(&app), 100);
        click(&mut app, "conversation/skills");
        command(&mut app, "language");
        assert!(rendered(&app).contains("스킬 사용"));
        command(&mut app, "detail");
        pump(&mut app);
        assert!(app.render().chart.is_none());
        assert!(!rendered(&app).contains("synthetic-study"));
        command(&mut app, "detail");
        pump(&mut app);
        assert!(rendered(&app).contains("synthetic-study"));
        app.prefs.monitor("codex").unwrap().paused = true;
        assert!(!rendered(&app).contains("synthetic-study"));
        app.prefs.monitor("codex").unwrap().paused = false;
        let original = app.paths.codex.clone();
        app.paths.codex = dir.path().join("empty-profile");
        assert!(!rendered(&app).contains("synthetic-study"));
        app.paths.codex = original;
        app.analyze();
        app.dispatch(Action::SetPrivacy(true)).unwrap();
        pump(&mut app);
        assert!(!rendered(&app).contains("synthetic-study"));
        assert!(app.conversation.data.is_none());
        assert!(app.stop());
    }
}

#[test]
fn deletion_drops_inflight_conversation_and_excludes_preclear_messages() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let fixture = paths(&dir, profile);
        conversation_logs(&fixture);
        let mut app = build(fixture.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        click(&mut app, "conversation/skills");
        assert_eq!(total(&app), 1);
        app.analyze();
        command(&mut app, "clear/codex");
        command(&mut app, "confirm");
        pump(&mut app);
        assert!(!rendered(&app).contains("synthetic-study"));
        command(&mut app, "rebuild/codex");
        pump(&mut app);
        assert!(!rendered(&app).contains("synthetic-study"));
        assert_eq!(total(&app), 0);
        assert!(app.stop());
        drop(app);
        let mut restored = build(fixture, Arc::default());
        pump(&mut restored);
        restored
            .dispatch(Action::OpenSection(Section::Usage))
            .unwrap();
        pump(&mut restored);
        click(&mut restored, "conversation/messages");
        assert_eq!(total(&restored), 0);
        assert!(restored.stop());
    }
}

#[test]
fn turn_shares_are_shown_only_with_the_matching_session_and_visibility() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let fixture = paths(&dir, profile);
        conversation_logs(&fixture);
        let mut app = build(fixture, Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        assert!(!rendered(&app).contains("Selected session turns"));
        click(&mut app, "dimension/session");
        click(&mut app, "drill/0");
        let view = rendered(&app);
        assert!(view.contains("Selected session turns"));
        assert!(view.contains("Extra High · 1 / 1 · 100.0%"));
        assert!(view.contains("Fast · 1 / 1 · 100.0%"));
        assert!(!view.contains("private-turn"));
        assert!(app.render().rows.iter().all(
            |r| !matches!(&r.action,Some(Action::Command(s)) if s.starts_with("conversation/"))
        ));
        command(&mut app, "language");
        assert!(rendered(&app).contains("매우 높음 · 1 / 1 · 100.0%"));
        command(&mut app, "sessions");
        pump(&mut app);
        assert!(!rendered(&app).contains("매우 높음"));
        assert!(app.stop());
    }
}

#[test]
fn mac_dashboard_distinguishes_message_and_call_units_and_empty_dates() {
    use coderim_presentation::usage::{Item, Unit};
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    conversation_logs(&paths);
    let mut app = analysis::open_usage(paths);
    let charts = |app: &App| {
        app.render()
            .usage
            .unwrap()
            .sections
            .into_iter()
            .flat_map(|s| s.content)
            .filter_map(|item| match item {
                Item::Chart(chart) => Some(chart),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let all = charts(&app);
    assert!(all.iter().any(
        |c| c.unit == Unit::Tokens && c.points.iter().all(|p| p.description.contains("tokens"))
    ));
    for (key, unit) in [
        ("tools", "calls"),
        ("skills", "calls"),
        ("messages", "messages"),
    ] {
        let expected = Action::Command(format!("usage/activity/{key}/day/0"));
        let chart = all
            .iter()
            .find(|c| {
                c.points
                    .first()
                    .is_some_and(|p| p.action.as_ref() == Some(&expected))
            })
            .unwrap();
        assert_eq!(chart.unit, Unit::Events);
        assert_eq!(chart.points.len(), 7);
        assert!(chart.points[0].description.contains(&format!("0 {unit}")));
        assert!(
            chart.points[0]
                .values
                .as_ref()
                .unwrap()
                .iter()
                .all(|v| *v == 0)
        );
        assert!(chart.points[6].description.contains(unit));
        for selected in [true, false] {
            app.dispatch(expected.clone()).unwrap();
            let current = charts(&app)
                .into_iter()
                .find(|c| c.scope == chart.scope)
                .unwrap();
            assert_eq!(current.points[0].selected, selected);
            assert!(current.points[1..].iter().all(|p| !p.selected));
        }
        let series = Action::Command(format!("usage/activity/{key}/series/0"));
        for selected in [true, false] {
            app.dispatch(series.clone()).unwrap();
            let current = charts(&app)
                .into_iter()
                .find(|c| c.scope == chart.scope)
                .unwrap();
            assert_eq!(current.series[0].selected, selected);
        }
    }
    assert!(app.stop());
}
