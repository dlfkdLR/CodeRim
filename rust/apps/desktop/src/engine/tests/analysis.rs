//! Search, filter and worker integration with synthetic logs and an index.
use super::*;
use coderim_storage::Dimension;
use serde_json::json;
mod hierarchy;

pub(super) fn usage_log(id: &str, cwd: &str, n: i64, at: Timestamp) -> String {
    let first = Timestamp::from_millisecond(at.as_millisecond() - 3_540_000)
        .unwrap()
        .to_string();
    let meta = json!({"type":"session_meta","timestamp":first,"payload":{"timestamp":first,"id":id,"model":"gpt-5.5","cwd":cwd}});
    let u = json!({"input_tokens":n,"cached_input_tokens":n/4,"output_tokens":0});
    let line = json!({"timestamp":at.to_string(),"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":u,"last_token_usage":u}}});
    format!("{meta}\n{line}\n")
}

pub(super) fn install_index(paths: &Paths) {
    let folder = paths.codex.join("sessions");
    fs::create_dir_all(&folder).unwrap();
    let stamp = Timestamp::now();
    for (id, amount) in [
        ("detailed-aa", 1200),
        ("detailed-bb", 300),
        ("detailed-cc", 450),
    ] {
        let log = usage_log(id, "/synthetic/.codex", amount, stamp);
        fs::write(folder.join(format!("{id}.jsonl")), log).unwrap();
    }
    let conn = rusqlite::Connection::open(paths.codex.join("state_5.sqlite")).unwrap();
    conn.execute_batch(
        "CREATE TABLE threads(id TEXT, name TEXT, title TEXT,
    project_id TEXT,cwd TEXT, tokens_used INTEGER,created_at_ms INTEGER, updated_at_ms INTEGER,
    archived INTEGER, daybreak_enabled TEXT);
    CREATE TABLE projects(id TEXT,name TEXT);
    INSERT INTO projects VALUES ('p1','Shared project'), ('p2','Shared project');",
    )
    .unwrap();
    for (id, p, title, n) in [
        ("detailed-aa", "p1", "Unique Detailed", 1200),
        ("detailed-bb", "p1", "Something else", 300),
        ("detailed-cc", "p2", "Different", 450),
        ("only-entry", "p1", "Index only title", 9999),
    ] {
        conn.execute(
            "INSERT INTO threads VALUES (?1,'',?2,?3,'/synthetic/.codex',?4,?5,?5,1,'true')",
            rusqlite::params![id, title, p, n, stamp.as_millisecond()],
        )
        .unwrap();
    }
}

pub(super) fn open_usage(paths: Paths) -> App {
    let mut app = build(paths, Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    pump(&mut app);
    if app.paths.profile == Profile::Mac {
        let page = app.render().usage.unwrap();
        assert!(page.tabs[0].selected, "Mac opens the overview");
        let analytics = Action::Command("usage/analytics".into());
        assert!(page.contains(&analytics));
        app.dispatch(analytics).unwrap();
        pump(&mut app);
    }
    app
}

fn check_selection(app: &App, expected: i64) {
    let report = app.analysis.as_ref().unwrap();
    assert_eq!(report.data.usage.total(), expected);
    let chart = app.render().chart.unwrap();
    assert_eq!(chart.bars.iter().map(|b| b.value).sum::<i64>(), expected);
}

#[test]
fn chat_index_only_labels_real_events_and_project_selections_never_merge_by_title() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        install_index(&paths);
        let mut app = open_usage(paths.clone());
        check_selection(&app, 1950);
        command(&mut app, "dimension/session");
        for (query, n) in [
            ("INDEX only", 0),
            ("Detailed-aa", 1200),
            ("uNiQuE det", 1200),
            ("Shared project", 1950),
        ] {
            if app.paths.profile == Profile::Mac {
                command(&mut app, "usage/search/usage");
            }
            app.dispatch(Action::Search(query.into())).unwrap();
            pump(&mut app);
            check_selection(&app, n);
            if n == 1200 {
                let g = &app.analysis.as_ref().unwrap().data.groups[0];
                assert_eq!(g.label, "Unique Detailed");
                assert_eq!(g.latest_ms - g.earliest_ms, 3_540_000);
                assert!(
                    app.render()
                        .rows
                        .iter()
                        .any(|r| r.title == "Unique Detailed" && r.detail.contains("1,200"))
                );
            }
        }
        command(&mut app, "dimension/project");
        pump(&mut app);
        let groups = &app.analysis.as_ref().unwrap().data.groups;
        assert_eq!(groups.len(), 2);
        assert!(
            groups
                .iter()
                .all(|g| g.label == "Shared project" && g.key.starts_with("index-"))
        );
        assert_eq!((groups[0].sessions, groups[1].sessions), (2, 1));
        let key = groups[0].key.clone();
        command(&mut app, "drill/0");
        pump(&mut app);
        check_selection(&app, 1500);
        assert_eq!(app.selection.project, Some(key));
        command(&mut app, "drill/0");
        pump(&mut app);
        check_selection(&app, 1200);
        assert_eq!(
            app.analysis
                .as_ref()
                .unwrap()
                .session
                .as_ref()
                .unwrap()
                .label,
            "Unique Detailed"
        );
        for path in [&paths.snapshot, &paths.db(Source::Codex)] {
            let bytes = fs::read(path).unwrap();
            for private in [
                "Unique Detailed",
                "Shared project",
                "Index only title",
                "detailed-aa",
            ] {
                assert!(
                    !bytes
                        .windows(private.len())
                        .any(|w| w == private.as_bytes()),
                    "retained {private}"
                );
            }
        }
        assert!(app.stop());
    }
}

#[test]
fn hiding_detail_releases_scopes_and_outdated_drill_actions() {
    for toggle in ["projects", "sessions", "detail"] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, Profile::Mac);
        install_index(&paths);
        let mut app = open_usage(paths);
        command(&mut app, "dimension/project");
        pump(&mut app);
        command(&mut app, "drill/0");
        pump(&mut app);
        command(&mut app, "drill/0");
        pump(&mut app);
        check_selection(&app, 1200);
        assert!(app.selection.session.is_some() && app.selection.project.is_some());
        assert_eq!(app.selection.dimension, Dimension::Model);
        app.dispatch(Action::Search("unique".into())).unwrap();
        command(&mut app, toggle);
        pump(&mut app);
        assert!(app.search.is_empty());
        assert_eq!(app.selection, Selection::default());
        if toggle == "detail" {
            assert!(app.analysis.is_none());
            assert!(app.render().chart.is_none());
            assert!(!app.render().can_search());
            assert!(!rendered(&app).contains("Unique Detailed"));
            command(&mut app, "drill/0");
            command(&mut app, "dimension/session");
            app.dispatch(Action::Search("unique".into())).unwrap();
            assert_eq!(app.selection, Selection::default());
            command(&mut app, "detail");
            pump(&mut app);
        }
        check_selection(&app, 1950);
        if toggle != "detail" {
            let hidden = if toggle == "sessions" {
                "unique"
            } else {
                "shared project"
            };
            if app.paths.profile == Profile::Mac {
                command(&mut app, "usage/search/usage");
            }
            app.dispatch(Action::Search(hidden.into())).unwrap();
            pump(&mut app);
            check_selection(&app, 0);
        }
        assert!(app.stop());
    }
}

fn counter(at: Timestamp, amount: i64, last: Option<i64>) -> String {
    let u = |n| json!({"input_tokens":n,"cached_input_tokens":0,"output_tokens":0});
    let mut usage = json!({"total_token_usage":u(amount)});
    if let Some(delta) = last {
        usage["last_token_usage"] = u(delta);
    }
    let line = json!({"type":"event_msg","timestamp":at.to_string(),"payload":{"type":"token_count","info":usage}});
    format!("{line}\n")
}

fn snapshot_total(paths: &Paths) -> i64 {
    let data = contract::read_snapshot(&paths.snapshot, paths.profile).unwrap();
    let usage = data
        .providers
        .iter()
        .find(|r| r.id == "codex")
        .unwrap()
        .local_usage
        .as_ref()
        .unwrap();
    usage.totals[&Period::AllTime].total()
}

#[test]
fn a_failed_rebuild_preserves_old_readings_and_corrected_inputs_replace_them() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let log = input(&paths);
        let mut app = open_usage(paths.clone());
        check_selection(&app, 1200);
        let corrected = usage_log("session-one", "/synthetic/New", 700, Timestamp::now());
        fs::write(&log, format!("{corrected}{{")).unwrap();
        command(&mut app, "rebuild/codex");
        pump(&mut app);
        assert!(
            app.banner.contains("Rebuild did not finish"),
            "{}",
            app.banner
        );
        assert_eq!(snapshot_total(&paths), 1200);
        check_selection(&app, 1200);
        fs::write(&log, corrected).unwrap();
        for _ in 0..2 {
            command(&mut app, "rebuild/codex");
            pump(&mut app);
            assert!(app.banner.contains("rebuilt"));
            assert_eq!(snapshot_total(&paths), 700);
            check_selection(&app, 700);
            assert_eq!(app.stats["codex"].events, 1);
        }
        assert!(app.stop());
    }
}

#[test]
fn deleting_before_archival_excludes_the_old_title_lifetime_and_sparse_baseline_after_restart() {
    for profile in [Profile::Mac, Profile::Windows] {
        for sparse_first in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let paths = paths(&dir, profile);
            let folder = paths.codex.join("sessions");
            fs::create_dir_all(&folder).unwrap();
            let original = folder.join(if sparse_first { "z.jsonl" } else { "a.jsonl" });
            let sparse = folder.join("m.jsonl");
            let now = Timestamp::now().as_millisecond();
            let prefix = format!(
                "{}\n{}",
                json!({"type":"session_meta","payload":{"id":"older","model":"gpt-5.5"}}),
                counter(
                    Timestamp::from_millisecond(now - 3000).unwrap(),
                    100,
                    Some(100)
                )
            );
            let before = format!(
                "{prefix}{}",
                counter(
                    Timestamp::from_millisecond(now - 1000).unwrap(),
                    120,
                    Some(20)
                )
            );
            fs::write(&original, &before).unwrap();
            let index = rusqlite::Connection::open(paths.codex.join("state_5.sqlite")).unwrap();
            index
                .execute_batch(
                    "CREATE TABLE threads(id TEXT, title TEXT, created_at_ms INTEGER,
                updated_at_ms INTEGER, tokens_used INTEGER, archived INTEGER)",
                )
                .unwrap();
            index
                .execute(
                    "INSERT INTO threads VALUES ('older','Obsolete title',?1,?1,9999,0)",
                    [now - 3000],
                )
                .unwrap();
            let mut app = open_usage(paths.clone());
            check_selection(&app, 120);
            if app.paths.profile == Profile::Mac {
                command(&mut app, "usage/search/usage");
            }
            app.dispatch(Action::Search("Obsolete title".into()))
                .unwrap();
            pump(&mut app);
            check_selection(&app, 120);
            command(&mut app, "dimension/session");
            command(&mut app, "clear/codex");
            command(&mut app, "confirm");
            pump(&mut app);
            check_selection(&app, 0);
            assert!(app.stop());
            drop(app);
            assert!(original.exists());
            let after = Timestamp::now();
            index
                .execute(
                    "UPDATE threads SET archived=1, updated_at_ms=?1",
                    [after.as_millisecond()],
                )
                .unwrap();
            fs::write(&sparse, format!("{prefix}{}", counter(after, 150, None))).unwrap();
            let mut app = build(paths.clone(), Arc::default());
            app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
            // Finish the startup scan before asking for an explicit rebuild.
            pump(&mut app);
            for cmd in ["rebuild/codex", "rebuild/codex", "dimension/session"] {
                command(&mut app, cmd);
                pump(&mut app);
                check_selection(&app, 30);
                assert_eq!(snapshot_total(&paths), 30);
                assert!(!rendered(&app).contains("Obsolete title"));
                assert_eq!(app.stats["codex"].events, 1);
            }
            if app.paths.profile == Profile::Mac {
                command(&mut app, "usage/search/usage");
            }
            app.dispatch(Action::Search("Obsolete title".into()))
                .unwrap();
            pump(&mut app);
            check_selection(&app, 0);
            assert_eq!(snapshot_total(&paths), 30);
            assert_eq!(fs::read_to_string(original).unwrap(), before);
            assert!(app.stop());
        }
    }
}

#[test]
fn price_exclusions_chart_and_session_drilldown_agree_in_both_languages() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let folder = paths.codex.join("sessions");
        fs::create_dir_all(&folder).unwrap();
        let at = Timestamp::now();
        let meta = json!({"type":"session_meta","timestamp":at.to_string(),"payload":{"id":"main","model":"gpt-5.5"}});
        fs::write(
            folder.join("main.jsonl"),
            format!("{meta}\n{}", counter(at, 1300, Some(1300))),
        )
        .unwrap();
        let sub = json!({"type":"session_meta","timestamp":at.to_string(),"payload":{"id":"child","model":"missing-price","parent_thread_id":"main","subagent_history_start_ordinal":1}});
        let mut line =
            serde_json::from_str::<serde_json::Value>(&counter(at, 500, Some(500))).unwrap();
        line["ordinal"] = 2.into();
        fs::write(folder.join("child.jsonl"), format!("{sub}\n{line}\n")).unwrap();
        let mut app = open_usage(paths);
        check_selection(&app, 1800);
        for ko in [false, true] {
            if app.prefs.ko != ko {
                command(&mut app, "language");
            }
            let state = app.render();
            let detail = state
                .rows
                .iter()
                .find(|r| {
                    r.title
                        == if ko {
                            "가격 미확인 · 제외한 토큰"
                        } else {
                            "Tokens excluded from cost"
                        }
                })
                .unwrap();
            assert_eq!(detail.detail, "500");
            assert!(state.rows.iter().any(|r| r.detail == "1 · missing-price"));
            let bar = state
                .chart
                .as_ref()
                .unwrap()
                .bars
                .iter()
                .find(|b| b.value == 1800)
                .unwrap();
            assert!(bar.detail.contains("USD 0.006500") && bar.detail.contains("500"));
            assert!(
                state
                    .rows
                    .iter()
                    .any(|r| r.detail.starts_with("USD 0.006500 · "))
            );
            assert!(
                !state
                    .rows
                    .iter()
                    .any(|r| r.title.contains("Prior API") || r.title.contains("직전 기간의 API"))
            );
        }
        command(&mut app, "language");
        command(&mut app, "dimension/session");
        pump(&mut app);
        let report = app.analysis.as_ref().unwrap();
        assert_eq!(report.data.groups[0].direct_children, 1);
        assert!(
            app.render()
                .rows
                .iter()
                .any(|r| r.detail.contains("Direct subagents 1"))
        );
        command(&mut app, "drill/1");
        pump(&mut app);
        check_selection(&app, 500);
        assert!(
            app.render()
                .rows
                .iter()
                .any(|r| r.title == "Parent session")
        );
        command(&mut app, "agents");
        pump(&mut app);
        assert!(!rendered(&app).contains("Parent session"));
        command(&mut app, "cost");
        let state = app.render();
        assert!(
            state
                .chart
                .unwrap()
                .bars
                .iter()
                .all(|b| !b.detail.contains("cost") && !b.detail.contains("USD"))
        );
        assert!(
            !state
                .rows
                .iter()
                .any(|r| r.detail.contains("USD") || r.title.contains("cost"))
        );
        assert!(app.stop());
    }
}

#[test]
fn narrowing_to_a_priced_day_explains_the_difference_from_the_chart() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let folder = paths.codex.join("sessions");
        fs::create_dir_all(&folder).unwrap();
        let now = Timestamp::now().as_millisecond();
        for (id, age, amount, writes) in [("known", 36, 100, Some(4)), ("missing", 0, 200, None)] {
            let at = Timestamp::from_millisecond(now - age * 3_600_000)
                .unwrap()
                .to_string();
            let meta = json!({"type":"session_meta","timestamp":at,"payload":{"id":id,"model":"gpt-6-astra"}});
            let mut usage =
                json!({"input_tokens":amount,"cached_input_tokens":0,"output_tokens":0});
            if let Some(write) = writes {
                usage["cache_write_input_tokens"] = write.into();
            }
            let line = json!({"timestamp":at,"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":usage,"last_token_usage":usage}}});
            fs::write(
                folder.join(format!("{id}.jsonl")),
                format!("{meta}\n{line}\n"),
            )
            .unwrap();
        }
        let mut app = open_usage(paths);
        command(&mut app, "range/all");
        pump(&mut app);
        let report = app.analysis.as_ref().unwrap();
        assert_eq!(report.data.cost.excluded_tokens, 300);
        let index = report.buckets.iter().position(|b| b.tokens == 100).unwrap();
        assert_eq!(report.buckets[index].excluded_tokens, 100);
        command(&mut app, &format!("bucket/{index}"));
        pump(&mut app);
        let amount = &app.analysis.as_ref().unwrap().data.cost;
        assert_eq!(app.analysis.as_ref().unwrap().repriced_tokens, 100);
        assert_eq!(amount.excluded_tokens, 0);
        assert_eq!(amount.subtotal.unwrap().nanos(), 1_010_000);
        for (ko, title) in [
            (false, "Cost for the selected period"),
            (true, "선택 구간의 환산 기준"),
        ] {
            if app.prefs.ko != ko {
                command(&mut app, "language");
            }
            assert!(app.render().rows.iter().any(|row| row.title == title));
            command(&mut app, "cost");
            assert!(!app.render().rows.iter().any(|row| row.title == title));
            command(&mut app, "cost");
        }
        command(&mut app, "reset-filter");
        pump(&mut app);
        assert!(!rendered(&app).contains("선택 구간의 환산 기준"));
        assert!(app.stop());
    }
}
