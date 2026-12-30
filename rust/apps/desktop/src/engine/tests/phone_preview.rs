use super::*;
use coderim_runtime::activity::{Phase, Session};

fn review_fixture(paths: Paths) -> (App, Arc<TestRelay>) {
    input(&paths);
    let mut app = build(paths, Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    let relay = Arc::new(TestRelay::default());
    app.mobile.transport = Some(relay.clone());
    let windows = &mut app
        .services
        .get_mut("codex")
        .unwrap()
        .provider
        .limits
        .windows;
    for (i, time) in [1_440, 10_080].into_iter().enumerate() {
        windows.push(Window {
            id: format!("limit-{i}"),
            name: "Personal account".into(),
            duration_minutes: time,
            used_percent: Some(12.),
            ..Window::default()
        });
    }
    app.activity.current.sessions = (0..72)
        .map(|i| Session {
            provider: if i == 1 { "unregistered" } else { "codex" },
            phase: Phase::Running,
            title: format!("Unsent client work {i}"),
            ..Session::default()
        })
        .collect();
    (app, relay)
}

#[test]
fn phone_preview_matches_published_payload_without_a_preflight_request() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, relay) = review_fixture(paths(&dir, profile));
        command(&mut app, "phone-pair");
        let review = app.phone_projection(Timestamp::now(), false);
        assert_eq!(review.sessions.len(), 64);
        assert!(
            review
                .sessions
                .iter()
                .all(|s| s.title.is_empty() && s.provider_id == "codex")
        );
        assert_eq!(review.providers[0].windows.len(), 2);
        assert_eq!(review.providers[0].today_tokens, Some(1200));
        let body = rendered(&app);
        let rows = app.render().rows;
        let confirm = rows
            .iter()
            .position(|r| r.action == Some(Action::Command("confirm".into())))
            .unwrap();
        assert!(rows[..confirm].iter().any(|r| r.title == "Task titles"));
        assert!(rows[..confirm].iter().any(|r| r.title == "Computer name"));
        for text in [
            "64 tasks",
            "Excluded",
            "1,200",
            "Computer name",
            "Relay origin",
        ] {
            assert!(body.contains(text), "{text}");
        }
        for window in &review.providers[0].windows {
            assert!(body.contains(&window.name));
        }
        for hidden in [
            "Private plan",
            "Personal account",
            "Private account",
            "Unsent client",
        ] {
            assert!(!body.contains(hidden), "Unexpected {hidden}");
        }
        assert!(!app.mobile.client.is_pairing() && !app.mobile.client.is_busy());
        assert!(relay.snapshots.lock().unwrap().is_empty());
        command(&mut app, "confirm");
        relay_event(&mut app);
        assert!(relay.snapshots.lock().unwrap().is_empty());
        relay_event(&mut app);
        assert!(app.prefs.mobile_paired && !app.prefs.mobile_titles);
        relay_event(&mut app);
        relay_event(&mut app);
        let raw = relay.snapshots.lock().unwrap()[0].clone();
        let actual: coderim_mobile::Snapshot = serde_json::from_value(raw).unwrap();
        assert!(actual.same_content(&review));
        command(&mut app, "phone-titles");
        command(&mut app, "phone-preview");
        assert!(rendered(&app).contains("64 included"));
        assert!(!rendered(&app).contains("Unsent client"));
        app.prefs.show_sessions = false;
        assert!(
            app.phone_projection(Timestamp::now(), true)
                .sessions
                .iter()
                .all(|s| s.title.is_empty())
        );
        app.prefs.show_sessions = true;
        assert!(rendered(&app).contains("Stop sharing with phone"));
        command(&mut app, "phone-disconnect");
        assert!(app.stop());
    }
}

#[test]
fn phone_preview_distinguishes_unavailable_stale_and_current_local_usage() {
    for ko in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, relay) = review_fixture(paths(&dir, Profile::Mac));
        app.prefs.ko = ko;
        command(&mut app, "phone-pair");
        for (state, korean, english) in [
            (State::Unavailable, "오늘 토큰 —", "Today’s tokens —"),
            (
                State::Stale,
                "마지막 토큰 수 1,200",
                "Last known tokens 1,200",
            ),
            (
                State::Partial,
                "오늘 토큰 (일부) 1,200",
                "Today’s tokens (partial) 1,200",
            ),
            (State::Ready, "오늘 토큰 1,200", "Today’s tokens 1,200"),
        ] {
            let row = &mut app.services.get_mut("codex").unwrap().provider;
            row.local_usage.as_mut().unwrap().state = state;
            if state == State::Unavailable {
                row.limits.state = State::Stale;
            } else {
                row.limits = Default::default();
            }
            let detail = app
                .render()
                .rows
                .into_iter()
                .find(|r| r.title == "Codex")
                .unwrap()
                .detail;
            assert!(
                detail.contains(if ko { korean } else { english }),
                "{detail}"
            );
            assert_eq!(
                detail.contains(if ko {
                    "(마지막 값)"
                } else {
                    "(last known)"
                }),
                state == State::Unavailable
            );
        }
        assert!(relay.snapshots.lock().unwrap().is_empty());
        assert!(app.stop());
    }
}

#[test]
fn changing_scope_cancels_confirmation_and_revokes_a_late_approval() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, relay) = review_fixture(paths(&dir, Profile::Mac));
    for change in ["cancel", "generation", "settings"] {
        command(&mut app, "phone-pair");
        match change {
            "cancel" => command(&mut app, "cancel"),
            "generation" => app.mobile.invalidate(),
            _ => app.prefs.mobile_name = "Other".into(),
        }
        assert!(
            !app.render()
                .rows
                .iter()
                .any(|row| row.action == Some(Action::Command("confirm".into())))
        );
        command(&mut app, "confirm");
        assert!(!app.mobile.client.is_pairing());
    }
    app.prefs = Settings::existing(&app.paths.root).unwrap();
    offer(&mut app, relay.clone());
    app.mobile_tick();
    let poll = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(poll, Completed::Phone(..)));
    app.mobile.invalidate();
    app.complete(poll).unwrap();
    assert!(!app.prefs.mobile_paired && !app.mobile.client.is_connected());
    assert!(app.stop());
    assert_eq!(*relay.removals.lock().unwrap(), 1);
    assert!(relay.snapshots.lock().unwrap().is_empty());
}
