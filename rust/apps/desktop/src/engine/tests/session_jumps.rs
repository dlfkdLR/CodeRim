//! Only value effects leave the synthetic engine, never an OS activation.
use super::*;
use coderim_presentation::focus::SessionOwner;
use coderim_runtime::activity::{Phase, Session, Snapshot as Activity};

fn session(provider: &'static str, key: &str, parent: Option<&str>) -> Session {
    Session {
        provider,
        key: key.into(),
        id: format!("test-{key}"),
        title: format!("Private {key}"),
        parent: parent.map(str::to_owned),
        phase: Phase::Running,
        ..Session::default()
    }
}

fn observe(app: &mut App, item: &Session, phase: Phase, at: i64) {
    let ticket = app.activity.job.begin();
    app.apply_activity(
        ticket,
        Activity {
            sessions: vec![Session {
                phase,
                since_ms: at,
                ..item.clone()
            }],
            ..Activity::default()
        },
    );
}

#[test]
fn explicit_owner_jump_rechecks_its_session_and_has_a_local_fallback_on_both_platforms() {
    for profile in [Profile::Mac, Profile::Windows] {
        let temp = tempfile::tempdir().unwrap();
        let mut app = build(paths(&temp, profile), Arc::default());
        app.dispatch(Action::Connect("claude".into())).unwrap();
        pump(&mut app);
        app.effect = None;
        command(&mut app, "completion");
        let owner = SessionOwner {
            pid: 200003,
            parent: 200002,
            started: 29,
        };
        let mut item = session("claude", "chosen", None);
        item.owner = Some(owner);
        observe(&mut app, &item, Phase::Running, 1);
        observe(&mut app, &item, Phase::Waiting, 2);
        let first = app.render().notification.unwrap();
        assert_eq!(first.activity, Some(first.serial));
        assert_eq!(first.sound, NotificationSound::NeedsInput("Funk".into()));
        observe(&mut app, &item, Phase::Done, 3);
        assert_eq!(app.render().notification, Some(first.clone()));
        assert_eq!(app.render().expand_serial, Some(first.serial));
        observe(&mut app, &item, Phase::Running, 4);
        observe(&mut app, &item, Phase::Done, 5);
        let done = app.render().notification.unwrap();
        assert!(done.serial > first.serial);
        assert_eq!(done.activity, Some(done.serial));
        assert_eq!(done.sound, NotificationSound::Finished("Glass".into()));
        assert!(app.render().request.is_none());

        let click = app.render().activity[0].action.clone().unwrap();
        app.dispatch(click.clone()).unwrap();
        let request = app.render().request.unwrap();
        assert_eq!(request.effect, Effect::FocusOwner(owner));
        app.dispatch(Action::Reply(request.serial, Reply::Success))
            .unwrap();
        assert_eq!(app.section, Section::Providers);
        assert!(app.render().request.is_none());

        app.dispatch(Action::FocusSession(done.serial)).unwrap();
        let denied = app.render().request.unwrap();
        assert_eq!(denied.effect, Effect::FocusOwner(owner));
        app.dispatch(Action::Reply(denied.serial, Reply::Failed))
            .unwrap();
        assert_eq!(app.section, Section::Usage);
        assert_eq!(app.selection.session.as_deref(), Some("chosen"));
        assert_eq!(app.render().rows[0].detail, "Private chosen");
        assert_eq!(app.render().request.unwrap().effect, Effect::ShowSettings);
        if profile == Profile::Mac {
            let page = app.render().usage.unwrap();
            assert_eq!(page.detail.as_deref(), Some("Session details"));
            assert!(page.can_go_back);
            assert!(
                page.sections
                    .iter()
                    .any(|s| s.subtitle == "This Mac · selected session")
            );
        } else {
            assert!(app.render().usage.is_none() && !app.usage.can_go_back());
        }

        app.dispatch(click).unwrap();
        let delayed = app.render().request.unwrap();
        app.dispatch(Action::OpenSection(Section::General)).unwrap();
        app.dispatch(Action::Reply(delayed.serial, Reply::Failed))
            .unwrap();
        assert_eq!(app.section, Section::General);
        assert!(app.render().request.is_none());
        app.activity.current.sessions[0]
            .owner
            .as_mut()
            .unwrap()
            .started += 1;
        app.dispatch(Action::FocusSession(first.serial)).unwrap();
        assert_eq!(app.render().request.unwrap().effect, Effect::ShowSettings);
        let opened = app.render().request.unwrap();
        assert_eq!(opened.effect, Effect::ShowSettings);
        app.dispatch(Action::Reply(opened.serial, Reply::Success))
            .unwrap();
        command(&mut app, "sessions");
        app.dispatch(Action::FocusSession(done.serial)).unwrap();
        assert!(app.render().request.is_none());
        assert!(!rendered(&app).contains("Private chosen"));
        assert!(app.stop());
    }
}

#[test]
fn mac_task_click_scopes_the_visible_report_and_back_returns_to_its_own_overview() {
    use coderim_ingest::{Platform, session_key};
    use coderim_presentation::usage::Item;
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    analysis::install_index(&fixture);
    let mut app = analysis::open_usage(fixture);
    app.dispatch(Action::Connect("claude".into())).unwrap();
    pump(&mut app);
    command(&mut app, "source/claude");
    command(&mut app, "time");
    assert!(!app.prefs.show_time);
    let saved = app.prefs.clone();
    app.fetch = |_| panic!("A task link cannot initiate a quota check");

    for (id, expected) in [("detailed-aa", 1200), ("only-entry", 0)] {
        command(&mut app, "usage/open/sessions");
        app.dispatch(Action::Search("prior query".into())).unwrap();
        let key = session_key(Source::Codex, id, Platform::Mac);
        let item = Session {
            id: id.into(),
            key: key.clone(),
            provider: "codex",
            phase: Phase::Running,
            ..Session::default()
        };
        app.activity.current.sessions = vec![item];
        let click = app.render().activity[0].action.clone().unwrap();
        app.dispatch(click).unwrap();
        let show = app.render().request.unwrap();
        assert_eq!(show.effect, Effect::ShowSettings);
        app.dispatch(Action::Reply(show.serial, Reply::Success))
            .unwrap();
        pump(&mut app);
        let state = app.render();
        let back = state.settings_back().unwrap();
        let page = state.usage.unwrap();
        assert_eq!(app.source, Source::Codex);
        assert!(state.search.is_empty() && state.selected_provider.is_none());
        assert_eq!(app.selection.session.as_deref(), Some(key.as_str()));
        assert_eq!(app.selection.range, analytics::Range::All);
        assert_eq!(page.detail.as_deref(), Some("Session details"));
        assert_eq!(page.sections[0].subtitle, "This Mac · selected session");
        assert_eq!(app.analysis.as_ref().unwrap().data.usage.total(), expected);
        let selected = page.sections.iter().find(|s| s.title == "Selected session");
        if expected > 0 {
            let Item::Ranking(rows) = &selected.unwrap().content[0] else {
                panic!("Missing the selected session");
            };
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].count, expected);
            assert_eq!(rows[0].title, "Unique Detailed");
            assert!(!rows[0].detail.iter().any(|i| {
                matches!(i, Item::Row(r) if matches!(r.title.as_str(), "Started" | "Last active"))
            }));
        } else {
            assert!(selected.is_none());
            assert!(
                !page.sections.iter().flat_map(|s| &s.content).any(|i| {
                    matches!(i, Item::Chart(_) | Item::Ranking(_) | Item::Identifier(_))
                })
            );
        }
        app.dispatch(back).unwrap();
        pump(&mut app);
        let root = app.render().usage.unwrap();
        assert!(root.tabs[0].selected && !root.can_go_back && root.detail.is_none());
        assert_eq!(app.source, Source::Codex);
        assert_eq!(app.selection, Selection::default());
        assert_eq!(app.analysis.as_ref().unwrap().data.usage.total(), 1950);
        assert!(app.prefs == saved && Settings::existing(&app.paths.root).unwrap() == saved);
    }
    assert!(app.stop());
}

#[test]
fn simultaneous_parent_and_child_use_the_newest_audible_event_and_matching_target() {
    for profile in [Profile::Mac, Profile::Windows] {
        let temp = tempfile::tempdir().unwrap();
        let mut app = build(paths(&temp, profile), Arc::default());
        app.prefs.completion = true;
        let mut parent = session("codex", "root", None);
        let mut child = session("codex", "child", Some("root"));
        for (include_children, expected) in [(false, "root"), (true, "child")] {
            app.prefs.child_sound = include_children;
            for working in [true, false] {
                child.phase = if working {
                    Phase::Running
                } else {
                    Phase::Waiting
                };
                parent.phase = if working { Phase::Running } else { Phase::Done };
                parent.since_ms += 2;
                child.since_ms = parent.since_ms + 1;
                let ticket = app.activity.job.begin();
                app.apply_activity(
                    ticket,
                    Activity {
                        sessions: vec![child.clone(), parent.clone()],
                        ..Activity::default()
                    },
                );
            }
            let notice = app.render().notification.unwrap();
            assert!(notice.body.starts_with(&format!("Private {expected}")));
            assert_eq!(notice.activity, Some(notice.serial));
            assert_eq!(
                notice.sound,
                if include_children {
                    NotificationSound::NeedsInput("Funk".into())
                } else {
                    NotificationSound::Finished("Glass".into())
                }
            );
            let (serial, target) = app.activity.targets.back().unwrap();
            assert_eq!(*serial, notice.serial);
            assert_eq!(target.item.key, expected);
        }
        assert!(app.stop());
    }
}

#[test]
fn activity_groups_nested_and_missing_parents_without_affecting_totals_or_live_counts() {
    for profile in [Profile::Mac, Profile::Windows] {
        let temp = tempfile::tempdir().unwrap();
        let mut app = build(paths(&temp, profile), Arc::default());
        let mut root = session("codex", "root", None);
        root.tokens = Some(123);
        root.children = 2;
        app.activity.current.sessions = vec![
            session("codex", "nested", Some("child")),
            session("claude", "root", None),
            session("codex", "child", Some("root")),
            root,
            session("codex", "other", Some("missing")),
            session("codex", "sibling", Some("missing")),
        ];
        let rows = app.render().activity;
        assert_eq!(rows.len(), 7);
        assert_eq!(app.activity.current.sessions.len(), 6);
        assert_eq!(
            rows[0].action,
            Some(Action::Command(
                app.activity_command(&app.activity.current.sessions[3])
            ))
        );
        assert_eq!(
            rows[3].action,
            Some(Action::Command(
                app.activity_command(&app.activity.current.sessions[1])
            ))
        );
        assert_eq!(rows[1].title, "↳ Private child");
        assert_eq!(rows[2].title, "  ↳ Private nested");
        assert!(rows[2].detail.contains("Parent Private child"));
        assert!(rows[0].detail.contains("123 tokens"));
        assert!(rows[4].action.is_none() && rows[4].detail.contains("not in live"));
        assert!(rows[5].detail.contains(&rows[4].title) && rows[6].detail.contains(&rows[4].title));
        // A waiting child stays on the first page even if another
        // conversation is more recent. Its context heading follows it.
        app.activity.current.sessions[5].phase = Phase::Waiting;
        let priority = app.render().activity;
        assert_eq!(priority[0].title, rows[4].title);
        assert_eq!(priority[1].action, rows[6].action);
        assert_eq!(priority[2].action, rows[5].action);
        app.activity.current.sessions[5].phase = Phase::Running;
        app.prefs.show_agents = false;
        let roots = app.render().activity;
        assert_eq!(roots.len(), 2);
        assert!(roots.iter().all(|row| !row.detail.contains("agents")));
        app.prefs.show_agents = true;
        app.prefs.show_sessions = false;
        assert!(app.render().activity.iter().all(|row| row.action.is_none()
            && !row.title.contains("Private")
            && !row.detail.contains("Private")));
        app.prefs.show_sessions = true;
        app.activity.current.sessions = vec![
            session("codex", "a", Some("b")),
            session("codex", "b", Some("a")),
        ];
        let cyclic = app.render().activity;
        assert_eq!(cyclic.len(), 2);
        assert_ne!(cyclic[0].action, cyclic[1].action);
        app.prefs.completion = true;
        let child = session("codex", "child", Some("root"));
        observe(&mut app, &child, Phase::Running, 1);
        observe(&mut app, &child, Phase::Done, 2);
        assert_eq!(
            app.render().notification.unwrap().sound,
            NotificationSound::Silent
        );
        app.prefs.child_sound = true;
        observe(&mut app, &child, Phase::Running, 3);
        observe(&mut app, &child, Phase::Waiting, 4);
        assert_eq!(
            app.render().notification.unwrap().sound,
            NotificationSound::NeedsInput("Funk".into())
        );
        assert!(app.stop());
    }
}

#[test]
fn disabling_sessions_preserves_the_chime_without_a_jump_target() {
    for profile in [Profile::Mac, Profile::Windows] {
        let temp = tempfile::tempdir().unwrap();
        let mut app = build(paths(&temp, profile), Arc::default());
        app.prefs.completion = true;
        app.prefs.show_sessions = false;
        app.prefs.completion_banners = false;
        app.prefs.peek_on_completion = false;
        app.prefs.finished_chime = "Private sound".into();
        app.prefs.waiting_chime = "Ping".into();
        let item = session("codex", "private-target", None);
        for (step, phase, sound) in [
            (
                1,
                Phase::Done,
                NotificationSound::Finished("Private sound".into()),
            ),
            (
                3,
                Phase::Waiting,
                NotificationSound::NeedsInput("Ping".into()),
            ),
        ] {
            observe(&mut app, &item, Phase::Running, step);
            observe(&mut app, &item, phase, step + 1);
            let frame = app.render();
            assert!(!format!("{frame:?}").contains("Private"));
            assert_eq!(frame.expand_serial, None);
            let note = frame.notification.unwrap();
            assert_eq!(note.banner, profile == Profile::Windows);
            assert_eq!(note.sound, sound);
            assert!(note.activity.is_none() && app.activity.targets.is_empty());
        }
        assert!(app.stop());
    }
}

#[test]
fn ring_activity_belongs_to_one_service_and_waiting_beats_busy_and_stopped() {
    use coderim_presentation::RingActivity::{Idle, Waiting, Working};
    for profile in [Profile::Mac, Profile::Windows] {
        let temp = tempfile::tempdir().unwrap();
        let paths = paths(&temp, profile);
        input(&paths);
        let mut app = build(paths, Arc::default());
        for id in ["codex", "claude"] {
            app.dispatch(Action::Connect(id.into())).unwrap();
        }
        pump(&mut app);
        let running = session("codex", "parent", None);
        let mut child = session("codex", "child", Some("parent"));
        child.phase = Phase::Waiting;
        let mut other = session("claude", "other", None);
        other.phase = Phase::Stopped;
        app.activity.current.sessions = vec![running, child, other];
        let modes = |app: &App| {
            app.render()
                .rings
                .into_iter()
                .map(|r| (r.id, r.activity))
                .collect::<BTreeMap<_, _>>()
        };
        assert_eq!(modes(&app)["codex"], Waiting);
        assert_eq!(modes(&app)["claude"], Idle);
        app.activity.current.sessions[1].phase = Phase::Done;
        app.activity.current.sessions[2].phase = Phase::Compacting;
        app.prefs.reduce_motion = true;
        assert_eq!(modes(&app)["codex"], Working);
        assert_eq!(modes(&app)["claude"], Working);
        app.activity.current.sessions.clear();
        assert!(modes(&app).values().all(|s| *s == Idle));
        assert!(app.stop());
    }
}

#[test]
fn hidden_sound_only_client_stops_watching_when_silenced_and_disabled_peeks_expire() {
    let temp = tempfile::tempdir().unwrap();
    let paths = paths(&temp, Profile::Mac);
    input(&paths);
    let mut app = build(paths, Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    command(&mut app, "completion");
    command(&mut app, "completion-banners");
    app.dispatch(Action::ToggleVisible).unwrap();
    assert!(app.activity.next.is_some());
    command(&mut app, "sound");
    assert!(app.activity.next.is_none());
    app.dispatch(Action::ToggleVisible).unwrap();
    let item = session("codex", "protected", None);
    observe(&mut app, &item, Phase::Running, 1);
    observe(&mut app, &item, Phase::Waiting, 2);
    assert!(app.render().expand_serial.is_some());
    command(&mut app, "sessions");
    observe(&mut app, &item, Phase::Running, 3);
    observe(&mut app, &item, Phase::Done, 4);
    command(&mut app, "sessions");
    assert!(app.render().expand_serial.is_none());
    assert!(app.stop());
}

#[test]
fn task_opt_out_retires_jump_targets_and_preserves_independent_sound_settings() {
    for setting in ["completion", "completion-banners"] {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = build(paths(&tmp, Profile::Mac), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        command(&mut app, "completion");
        assert!(app.render().task_banners);
        let item = session("codex", "notice", None);
        observe(&mut app, &item, Phase::Running, 1);
        observe(&mut app, &item, Phase::Done, 2);
        let prior = app.render().notification.unwrap();
        assert!(prior.task && prior.banner && prior.activity.is_some());
        command(&mut app, setting);
        let state = app.render();
        assert!(!state.task_banners && state.notification.is_none());
        assert!(app.activity.targets.is_empty());
        observe(&mut app, &item, Phase::Running, 3);
        observe(&mut app, &item, Phase::Waiting, 4);
        let after = app.render();
        if setting == "completion" {
            assert!(after.notification.is_none() && after.expand_serial.is_none());
        } else {
            let next = after.notification.unwrap();
            assert!(next.task && !next.banner && next.serial > prior.serial);
            assert_eq!(next.sound, NotificationSound::NeedsInput("Funk".into()));
        }
        assert!(app.stop());
    }
}

#[test]
fn opt_out_clears_a_silent_task_without_a_jump_target() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = build(paths(&tmp, Profile::Mac), Arc::default());
    app.dispatch(Action::Connect("claude".into())).unwrap();
    pump(&mut app);
    command(&mut app, "completion");
    command(&mut app, "sound");
    command(&mut app, "sessions");
    let item = session("claude", "unpublished", None);
    observe(&mut app, &item, Phase::Running, 1);
    observe(&mut app, &item, Phase::Done, 2);
    let prior = app.render().notification.unwrap();
    assert!(prior.task && prior.banner && prior.activity.is_none());
    assert_eq!(prior.sound, NotificationSound::Silent);
    command(&mut app, "completion-banners");
    assert!(app.render().notification.is_none());
    assert!(app.stop());
}

// Exercise the real private-directory watcher and the engine's timer fallback.
// No native shell is installed, so the notice stops at its value boundary.
#[cfg(target_os = "macos")]
#[test]
fn live_mac_log_updates_preserve_long_turn_and_one_completion() {
    use serde_json::json;
    use std::io::Write;
    fn next_activity(app: &mut App) -> (Duration, bool) {
        let start = Instant::now();
        let mut changed = false;
        loop {
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "Activity fallback did not run"
            );
            app.tick();
            if let Ok(value) = app
                .results
                .recv_timeout(app.timeout().min(Duration::from_secs(1)))
            {
                changed |= matches!(&value, Completed::ActivityFile | Completed::File);
                let activity = matches!(value, Completed::Activity(..));
                app.complete(value).unwrap();
                if activity {
                    return (start.elapsed(), changed);
                }
            }
        }
    }
    for cadence in [Cadence::Manual, Cadence::Automatic] {
        let directory = tempfile::tempdir().unwrap();
        let p = paths(&directory, Profile::Mac);
        let file = input(&p);
        let session = "11111111-1122-1111-2200-000000000001";
        let now = Timestamp::now();
        let record = |kind: &str, payload: serde_json::Value| {
            format!(
                "{}\n",
                json!({"timestamp":Timestamp::now().to_string(),"type":kind,"payload":payload})
            )
        };
        let meta = record(
            "session_meta",
            json!({"id":session,"cwd":"/test/Atlas","source":"desktop"}),
        );
        fs::write(&file, meta).unwrap();
        let db = rusqlite::Connection::open(p.codex.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,rollout_path TEXT,cwd TEXT,name TEXT,title TEXT,archived INTEGER,updated_at INTEGER)").unwrap();
        db.execute(
            "INSERT INTO threads VALUES (?1,?2,'/test/Atlas','Atlas','',0,?3)",
            rusqlite::params![session, file.to_str().unwrap(), now.as_second()],
        )
        .unwrap();
        drop(db);
        let mut app = build(p, Arc::default());
        app.prefs.completion = true;
        app.prefs.completion_banners = true;
        app.prefs.cadence = cadence;
        app.prefs.thresholds = false;
        app.prefs.save(&app.paths.root).unwrap();
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        app.reset_activity();
        next_activity(&mut app);
        let output = record(
            "response_item",
            json!({"type":"function_call_output","output":"x".repeat(8192)}),
        );
        let mut signals = 0;
        for (part, phase, notice) in [
            (
                record("event_msg", json!({"type":"task_started"})),
                Phase::Running,
                false,
            ),
            (output.repeat(80), Phase::Running, false),
            (
                record("event_msg", json!({"type":"task_complete"})),
                Phase::Done,
                true,
            ),
        ] {
            fs::OpenOptions::new()
                .append(true)
                .open(&file)
                .unwrap()
                .write_all(part.as_bytes())
                .unwrap();
            let (elapsed, changed) = next_activity(&mut app);
            signals += usize::from(changed);
            println!(
                "isolated activity {cadence:?} {phase:?} elapsed={elapsed:?} file_signal={changed}"
            );
            assert!(
                app.activity
                    .current
                    .sessions
                    .iter()
                    .any(|v| v.phase == phase)
            );
            assert_eq!(app.notice.as_ref().is_some_and(|n| n.task), notice);
        }
        let serial = app.notice.as_ref().unwrap().serial;
        app.schedule_activity(true);
        next_activity(&mut app);
        assert_eq!(app.notice.as_ref().unwrap().serial, serial);
        println!("isolated activity {cadence:?} observed {signals} file signals in 3 scans");
        assert!(app.stop());
    }
}

fn synthetic_owner() -> Session {
    let mut item = session("claude", "selected", None);
    item.owner = Some(SessionOwner {
        pid: 103_001,
        parent: 103_000,
        started: 29,
    });
    item
}

#[test]
fn focus_outcomes_are_distinct_retryable_and_never_refresh_limits() {
    use coderim_presentation::{focus::Outcome as Focus, usage::Item};
    let temp = tempfile::tempdir().unwrap();
    let mut app = build(paths(&temp, Profile::Mac), Arc::default());
    app.dispatch(Action::Connect("claude".into())).unwrap();
    pump(&mut app);
    app.fetch = |_| panic!("a session click must not refresh a provider");
    app.effect = None;
    command(&mut app, "completion");
    let item = synthetic_owner();
    observe(&mut app, &item, Phase::Running, 1);
    observe(&mut app, &item, Phase::Done, 2);
    let notice = app.render().notification.unwrap();
    let initial = app.services["claude"].last_attempt;
    app.dispatch(Action::FocusSession(notice.serial)).unwrap();
    let first_request = app.render().request.unwrap().serial;
    app.dispatch(Action::FocusSession(notice.serial + 10))
        .unwrap();
    app.dispatch(Action::FocusSession(notice.serial)).unwrap();
    assert_eq!(app.render().request.unwrap().serial, first_request);
    for (result, text) in [
        (Focus::AppOnly, "Opened the app"),
        (Focus::Denied, "denied"),
        (Focus::Ambiguous, "Multiple tabs"),
        (Focus::Closed, "closed"),
        (Focus::Failed, "Could not open"),
    ] {
        let req = app.render().request.unwrap();
        assert_eq!(req.effect, Effect::FocusOwner(item.owner.unwrap()));
        app.dispatch(Action::Reply(req.serial, Reply::Focus(result)))
            .unwrap();
        assert!(app.banner.contains(text), "{}", app.banner);
        assert_eq!(app.render().expand_serial, Some(notice.serial));
        if result == Focus::AppOnly {
            assert!(app.render().request.is_none());
            command(&mut app, "focus-usage");
        }
        let show = app.render().request.unwrap();
        assert_eq!(show.effect, Effect::ShowSettings);
        app.dispatch(Action::Reply(show.serial, Reply::Success))
            .unwrap();
        let page = app.render().usage.unwrap();
        assert!(page.sections[0].subtitle.contains(text));
        let Item::Links(actions) = &page.sections[0].content[0] else {
            panic!("missing fallback controls")
        };
        assert_eq!(actions[0].action, Action::Command("focus-retry".into()));
        assert_eq!(actions[1].action, Action::Command("focus-usage".into()));
        app.dispatch(actions[0].action.clone()).unwrap();
    }
    let req = app.render().request.unwrap();
    app.dispatch(Action::Reply(req.serial, Reply::Focus(Focus::Selected)))
        .unwrap();
    assert!(app.banner.contains("Switched to the task tab"));
    assert!(app.render().expand_serial.is_none());
    assert!(
        !app.render()
            .rows
            .iter()
            .any(|row| row.action == Some(Action::Command("focus-retry".into())))
    );
    assert_eq!(app.services["claude"].last_attempt, initial);
    assert!(app.stop());
}

#[test]
fn delayed_focus_and_old_clicks_are_invalid_after_owner_account_or_session_visibility_changes() {
    use coderim_presentation::focus::Outcome as Focus;
    for change in ["owner", "account", "titles"] {
        let temp = tempfile::tempdir().unwrap();
        let mut app = build(paths(&temp, Profile::Mac), Arc::default());
        app.dispatch(Action::Connect("claude".into())).unwrap();
        pump(&mut app);
        app.effect = None;
        command(&mut app, "completion");
        let mut item = synthetic_owner();
        observe(&mut app, &item, Phase::Running, 1);
        observe(&mut app, &item, Phase::Done, 2);
        let old = app.render();
        let click = old.activity[0].action.clone().unwrap();
        let serial = old.notification.unwrap().serial;
        app.dispatch(Action::FocusSession(serial)).unwrap();
        let request = app.render().request.unwrap();
        match change {
            "owner" => {
                item.owner.as_mut().unwrap().started += 1;
                observe(&mut app, &item, Phase::Running, 3);
            }
            "account" => {
                app.prefs.monitor("claude").unwrap().revision = opaque_id().unwrap();
                app.prefs.save(&app.paths.root).unwrap();
            }
            "titles" => command(&mut app, "sessions"),
            _ => unreachable!(),
        }
        app.dispatch(Action::Reply(request.serial, Reply::Focus(Focus::Denied)))
            .unwrap();
        assert!(!app.banner.contains("denied"));
        if change != "account" {
            assert_ne!(app.render().task_revision, old.task_revision);
            assert!(app.render().expand_serial.is_none());
        }
        app.dispatch(click).unwrap();
        app.dispatch(Action::FocusSession(serial)).unwrap();
        command(&mut app, "focus-retry");
        assert!(app.render().request.is_none(), "{change}");
        assert!(app.selection.session.is_none());
        assert!(app.stop());
    }
}

#[test]
fn a_periodic_claude_scan_drives_the_ring_switch_check_and_phone_without_file_signals() {
    use coderim_mobile::Phase as Mobile;
    use coderim_presentation::RingActivity;
    use serde_json::json;
    use std::io::Write;
    let temp = tempfile::tempdir().unwrap();
    let fixture = paths(&temp, Profile::Mac);
    let reg = fixture.claude.join("sessions");
    let log = fixture.claude.join("projects/-fixture/chat.jsonl");
    fs::create_dir_all(&reg).unwrap();
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    let at = Timestamp::now().as_millisecond();
    let meta = json!({"pid":std::process::id(),"sessionId":"chat","status":"busy","statusUpdatedAt":at,"cwd":"/fixture","name":"qa-3d"});
    fs::write(reg.join("self.json"), meta.to_string()).unwrap();
    fs::write(
        &log,
        format!(
            "{}\n",
            json!({"type":"custom-title","customTitle":"Project review"})
        ),
    )
    .unwrap();
    let mut app = build(fixture.clone(), Arc::default());
    app.dispatch(Action::Connect("claude".into())).unwrap();
    pump(&mut app);
    app.prefs.mobile_titles = true;
    app.prefs.completion = true;
    app.prefs.save(&app.paths.root).unwrap();
    let scan = |app: &mut App| {
        app.activity.force_discovery = false;
        app.activity.next = Some(Instant::now());
        let started = Instant::now();
        app.scan_activity();
        while app.activity.job.busy() {
            let event = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
            // Drop every filesystem hint, including those already in the queue.
            if !matches!(event, Completed::ActivityFile) {
                app.complete(event).unwrap();
            }
        }
        eprintln!("Claude periodic scan observed in {:?}", started.elapsed());
    };
    let check = |app: &App, expected| {
        let mut job = Job::default();
        assert_eq!(
            activity::check_switch(
                &fixture,
                Source::Claude,
                &fixture.claude,
                &fixture.claude,
                &job.begin()
            ),
            expected
        );
        assert_eq!(
            app.active_tool("claude"),
            expected == activity::ToolStatus::Busy
        );
    };
    scan(&mut app);
    check(&app, activity::ToolStatus::Busy);
    assert_eq!(app.ring_activity("claude"), RingActivity::Working);
    let mobile = app.phone_projection(Timestamp::now(), true);
    assert_eq!(mobile.sessions[0].phase, Mobile::Working);
    assert_eq!(mobile.sessions[0].title, "Project review");
    assert!(app.notice.is_none());
    let mut out = fs::OpenOptions::new().append(true).open(&log).unwrap();
    writeln!(
        out,
        "{}",
        json!({"type":"system","subtype":"turn_duration","timestamp":at+1})
    )
    .unwrap();
    scan(&mut app);
    check(&app, activity::ToolStatus::Idle);
    assert_eq!(app.ring_activity("claude"), RingActivity::Idle);
    assert_eq!(
        app.phone_projection(Timestamp::now(), false).sessions[0].phase,
        Mobile::Idle
    );
    let notice = app.notice.take().unwrap();
    assert!(notice.body.contains("Project review"));
    scan(&mut app);
    assert!(app.notice.is_none());
    command(&mut app, "sessions");
    scan(&mut app);
    assert!(
        app.activity
            .current
            .sessions
            .iter()
            .all(|s| s.title.is_empty() && s.owner.is_none())
    );
    assert!(
        app.phone_projection(Timestamp::now(), true)
            .sessions
            .iter()
            .all(|s| s.title.is_empty())
    );
    assert!(app.activity.targets.is_empty());
    assert!(app.stop());
}
