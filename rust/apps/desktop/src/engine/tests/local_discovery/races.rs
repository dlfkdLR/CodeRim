//! Deliberately reorder synthetic completions at the engine boundary.
use super::*;

fn next_matching(app: &mut App, select: impl Fn(&Completed) -> bool) -> Completed {
    loop {
        let event = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
        if select(&event) {
            return event;
        }
        app.complete(event).unwrap();
    }
}

#[test]
fn refresh_during_a_negative_probe_checks_for_new_sessions_once() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let mut app = new(p.clone(), Arc::default());
    app.prefs.cadence = Cadence::Manual;
    app.prefs.save(&p.root).unwrap();
    app.discover_profile(Source::Codex, Duration::ZERO);
    let empty = next_matching(&mut app, |e| matches!(e, Completed::Detected(_)));
    input(&p);
    app.dispatch(Action::Refresh).unwrap();
    app.complete(empty).unwrap();
    assert!(app.local_profiles.checking("codex"));
    pump(&mut app);
    assert_eq!(app.prefs.ordered, ["codex"]);
    assert!(app.stats["codex"].events > 0);
    assert!(app.stop());
}

#[test]
fn a_connection_sheet_keeps_its_scope_until_it_is_submitted_or_cancelled() {
    for command_id in ["set/codex_path", "edit-connection"] {
        for submit in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let p = paths(&dir, Profile::Mac);
            let vault = Arc::new(Memory::default());
            let mut app = new(p.clone(), vault.clone());
            fixture(&p.codex, "a@example.invalid");
            app.dispatch(Action::SelectProvider("codex".into()))
                .unwrap();
            command(&mut app, command_id);
            let serial = app.render().request.unwrap().serial;
            pump(&mut app);
            app.tick();
            assert!(!app.services.contains_key("codex"));
            assert!(!app.prefs.monitors.contains_key("codex"));
            let path = "/synthetic/bin/codex";
            let reply = if !submit {
                Reply::Cancel
            } else if command_id == "edit-connection" {
                Reply::Fields(vec![path.into()])
            } else {
                Reply::Text(path.into())
            };
            app.dispatch(Action::Reply(serial, reply)).unwrap();
            pump(&mut app);
            if submit {
                assert_eq!(vault.load("codex", "codex_path").unwrap(), path);
                assert!(!app.services.contains_key("codex"));
            } else {
                assert!(app.services.contains_key("codex"));
                assert!(!app.prefs.allows_limits("codex"));
                assert!(vault.0.lock().unwrap().is_empty());
            }
            assert!(app.stop());
        }
    }
}

#[test]
fn enabling_limits_retires_standalone_probes_that_started_before_the_measurement() {
    for stale_first in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        let mut app = new(p.clone(), Arc::default());
        fixture(&p.codex, "a@example.invalid");
        app.prefs.cadence = Cadence::Manual;
        app.prefs.save(&p.root).unwrap();
        app.start();
        pump(&mut app);
        app.dispatch(Action::SelectProvider("codex".into()))
            .unwrap();
        fixture(&p.codex, "b@example.invalid");
        app.discover_profile(Source::Codex, Duration::ZERO);
        let mut previous = Some(next_matching(&mut app, |e| {
            matches!(e, Completed::Detected(_))
        }));
        app.fetch = sample;
        command(&mut app, "local-limits/codex");
        assert!(app.services["codex"].busy() && !app.local_profiles.checking("codex"));
        if stale_first {
            app.complete(previous.take().unwrap()).unwrap();
            assert!(app.services["codex"].busy());
        }
        let Completed::Limit(_, ticket, _, _) =
            next_matching(&mut app, |e| matches!(e, Completed::Limit(..)))
        else {
            unreachable!()
        };
        let ticket =
            ticket.with_measured_account(providers::MeasuredAccount::Verified("b".repeat(64)));
        app.complete(measurement(ticket, "b")).unwrap();
        if let Some(stale) = previous {
            app.complete(stale).unwrap();
        }
        pump(&mut app);
        assert_eq!(app.services["codex"].provider.limits.state, State::Ready);
        assert_eq!(
            app.local_profiles.identity("codex").unwrap().label,
            "b@example.invalid"
        );
        assert!(app.stop());
    }
}

#[test]
fn a_valid_anonymous_quota_survives_an_unsuccessful_identity_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    input(&p);
    let mut app = new(p.clone(), Arc::default());
    app.start();
    pump(&mut app);
    app.prefs.limits_disabled.clear();
    app.prefs.save(&p.root).unwrap();
    let unowned =
        default_ticket(&mut app, "a").with_measured_account(providers::MeasuredAccount::Unknown);
    app.discover_profile(Source::Codex, Duration::ZERO);
    let quota = recovery_alerts::quota("codex", Timestamp::now().as_millisecond(), 18., 22.);
    app.complete(Completed::Limit(
        "codex".into(),
        unowned,
        Box::new(Ok(quota)),
        None,
    ))
    .unwrap();
    pump(&mut app);
    let service = &app.services["codex"];
    assert_eq!(service.provider.limits.state, State::Ready);
    assert!(matches!(
        service.measured_account(),
        providers::MeasuredAccount::Unknown
    ));
    assert!(!service.permits_history(&"a".repeat(64)));
    assert!(app.local_profiles.identity("codex").is_none() && service.account.is_none());
    assert!(app.stop());
}

#[test]
fn changing_the_codex_executable_rejects_an_old_probe_and_checks_the_saved_path() {
    for grouped in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        let vault = Arc::new(Memory::default());
        let mut app = new(p.clone(), vault.clone());
        fixture(&p.codex, "a@example.invalid");
        app.start();
        pump(&mut app);
        app.discover_profile(Source::Codex, Duration::ZERO);
        let stale = next_matching(&mut app, |e| matches!(e, Completed::Detected(_)));
        let path = "/synthetic/bin/codex";
        app.local_profiles.lookup = Some(|r| {
            assert_eq!(r.id, "codex");
            assert_eq!(r.config["codex_path"], "/synthetic/bin/codex");
            Ok(providers::LocalSignIn::Account(Identity {
                label: "b@example.invalid".into(),
                scope: "b".repeat(64),
                workspace: "Test".into(),
            }))
        });
        if grouped {
            app.save_connection("codex", &[path.into()]).unwrap();
        } else {
            app.update_field("codex", "codex_path", Some(path)).unwrap();
        }
        assert!(app.local_profiles.identity("codex").is_none());
        assert!(app.local_profiles.checking("codex"));
        app.complete(stale).unwrap();
        assert!(app.local_profiles.identity("codex").is_none());
        pump(&mut app);
        assert_eq!(
            app.local_profiles.identity("codex").unwrap().label,
            "b@example.invalid"
        );
        assert!(!app.prefs.allows_limits("codex"));
        assert_eq!(vault.load("codex", "codex_path").unwrap(), path);
        assert!(app.stop());
    }
}

// Simulate either a new tool appearing after onboarding or two concurrent
// first-run probes where Claude finishes while Codex is still being checked.
#[test]
fn late_codex_detection_preserves_a_visited_claude_session_and_provider_order() {
    use coderim_presentation::widget::{Page, Route};
    for simultaneous in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        let mut app = new(p.clone(), Arc::default());
        let codex = if simultaneous {
            fixture(&p.codex, "a@example.invalid");
            app.discover_profile(Source::Codex, Duration::ZERO);
            Some(next_matching(&mut app, |e| {
                matches!(e, Completed::Detected(_))
            }))
        } else {
            None
        };
        fixture(&p.claude, "b@example.invalid");
        app.discover_profile(Source::Claude, Duration::ZERO);
        let claude = next_matching(&mut app, |e| matches!(e, Completed::Detected(_)));
        app.complete(claude).unwrap();
        assert_eq!(app.source, Source::Claude);
        app.dispatch(Action::OpenWidget(Route {
            provider: "claude".into(),
            page: Page::Overview,
        }))
        .unwrap();
        app.push_usage(
            usage::Detail::Session,
            Selection {
                session: Some("synthetic-claude".into()),
                ..Default::default()
            },
        );
        app.dispatch(Action::OpenSection(Section::General)).unwrap();
        let expected = app.selection.clone();
        if let Some(codex) = codex {
            app.complete(codex).unwrap();
        } else {
            // Finish the empty foreground probe before creating the tool.
            // The first-use reader must notice it on the next minute tick.
            pump(&mut app);
            fixture(&p.codex, "a@example.invalid");
            app.next_clock = Instant::now();
            app.tick();
        }
        pump(&mut app);
        assert_eq!(app.source, Source::Claude);
        assert_eq!(app.prefs.ordered, ["claude", "codex"]);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        assert!(
            app.selection == expected
                && app.selection.session.as_deref() == Some("synthetic-claude")
        );
        assert!(app.usage.can_go_back());
        assert!(app.stop());
    }
}

#[test]
fn reselecting_the_current_service_preserves_its_session_search_and_back_stack() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    input(&p);
    let mut app = new(p, Arc::default());
    app.start();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    app.push_usage(usage::Detail::Sessions, Selection::default());
    app.dispatch(Action::Search("Orion".into())).unwrap();
    let screen = app.usage.current.destination;
    let before = app.selection.clone();
    assert_eq!(app.search, "Orion");
    assert!(app.usage.can_go_back());
    command(&mut app, "source/codex");
    assert_eq!(app.prefs.usage_provider.as_deref(), Some("codex"));
    assert_eq!(app.usage.current.destination, screen);
    assert_eq!(app.search, "Orion");
    assert!(app.selection == before && app.usage.can_go_back());
    assert!(app.stop());
}

#[test]
fn refresh_supersedes_an_older_login_even_if_logs_exist_or_the_service_is_registered() {
    for registered in [false, true] {
        for previous in [None, Some("a@example.invalid")] {
            let dir = tempfile::tempdir().unwrap();
            let p = paths(&dir, Profile::Mac);
            let mut app = new(p.clone(), Arc::default());
            app.prefs.cadence = Cadence::Manual;
            app.prefs.save(&p.root).unwrap();
            input(&p);
            if let Some(label) = previous {
                fixture(&p.codex, label);
            }
            if registered {
                app.start();
                pump(&mut app);
                assert!(app.services.contains_key("codex"));
            }
            app.discover_profile(Source::Codex, Duration::ZERO);
            let old = next_matching(&mut app, |e| matches!(e, Completed::Detected(_)));
            fixture(&p.codex, "b@example.invalid");
            app.local_profiles.lookup = Some(|req| {
                if req.id == "codex" {
                    let path = PathBuf::from(&req.config["codex_home"]).join("one.followup");
                    fs::File::create_new(path)
                        .expect("Overlapping refreshes must share one follow-up");
                }
                local_probe(req).map(providers::LocalSignIn::Account)
            });
            for _ in 0..3 {
                app.dispatch(Action::Refresh).unwrap();
            }
            app.complete(old).unwrap();
            assert!(
                app.local_profiles.checking("codex"),
                "registered={registered}, named={}",
                previous.is_some()
            );
            pump(&mut app);
            assert_eq!(app.prefs.ordered, ["codex"]);
            assert_eq!(
                app.local_profiles.identity("codex").unwrap().label,
                "b@example.invalid"
            );
            assert!(app.stats["codex"].events > 0);
            assert!(!app.prefs.allows_limits("codex"));
            assert!(app.stop());
        }
    }
}

#[test]
fn disabling_detection_before_install_survives_relaunch_and_ignores_late_samples() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let vault = Arc::<Memory>::default();
    let mut app = new(p.clone(), vault.clone());
    app.prefs.cadence = Cadence::Automatic;
    app.prefs.save(&p.root).unwrap();
    app.start();
    pump(&mut app);
    app.dispatch(Action::Search("코덱스 자동 감지 끄기".into()))
        .unwrap();
    assert!(
        app.render()
            .rows
            .iter()
            .any(|r| r.action == Some(Action::SelectProvider("codex".into())))
    );
    app.dispatch(Action::SelectProvider("codex".into()))
        .unwrap();
    let key = "auto-detect/codex";
    let enabled = |app: &App| {
        let state = app.render();
        let i = state
            .rows
            .iter()
            .position(|r| r.action == Some(Action::Command(key.into())))?;
        state.form.switches.get(&i).copied()
    };
    assert_eq!(enabled(&app), Some(true));
    fixture(&p.codex, "a@example.invalid");
    input(&p);
    app.discover_profile(Source::Codex, Duration::ZERO);
    let late = next_matching(&mut app, |e| matches!(e, Completed::Detected(_)));
    command(&mut app, key);
    app.complete(late).unwrap();
    assert_eq!(enabled(&app), Some(false));
    assert!(app.services.is_empty() && app.prefs.monitors.is_empty());
    assert!(!app.local_profiles.available("codex") && !p.db(Source::Codex).exists());
    assert_eq!(app.prefs.detection_disabled, ["codex"]);
    assert!(app.stop());
    drop(app);

    fixture(&p.claude, "b@example.invalid");
    let mut app = new(p.clone(), vault.clone());
    let probe = app.local_profiles.lookup;
    app.local_profiles.lookup = Some(|req| {
        assert_ne!(req.id, "codex");
        local_probe(req).map(providers::LocalSignIn::Account)
    });
    app.start();
    pump(&mut app);
    for action in [
        Action::Refresh,
        Action::Wake,
        Action::OpenSection(Section::General),
        Action::Command("detect-local".into()),
        Action::SelectProvider("codex".into()),
    ] {
        app.dispatch(action).unwrap();
        app.next_clock = Instant::now();
        app.tick();
        pump(&mut app);
        assert_eq!(app.prefs.ordered, ["claude"]);
        assert!(!app.local_profiles.available("codex") && !p.db(Source::Codex).exists());
    }
    assert_eq!(enabled(&app), Some(false));
    app.local_profiles.lookup = probe;
    command(&mut app, key);
    pump(&mut app);
    assert!(app.prefs.detection_disabled.is_empty());
    assert_eq!(app.prefs.ordered, ["claude", "codex"]);
    assert_eq!(enabled(&app), None);
    assert!(!app.prefs.allows_limits("codex") && app.stats["codex"].events > 0);
    command(&mut app, key);
    assert!(app.prefs.detection_disabled.is_empty());
    assert!(vault.0.lock().unwrap().is_empty());
    assert!(app.stop());
}

#[test]
fn failed_detection_opt_out_still_rejects_late_samples_and_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let mut app = new(p.clone(), Arc::default());
    app.dispatch(Action::SelectProvider("codex".into()))
        .unwrap();
    pump(&mut app);
    fixture(&p.codex, "a@example.invalid");
    input(&p);
    app.discover_profile(Source::Codex, Duration::ZERO);
    let late = next_matching(&mut app, |e| matches!(e, Completed::Detected(_)));
    let prefs = p.root.join("preferences.json");
    let moved = p.root.join("preferences.tmp");
    fs::rename(&prefs, &moved).unwrap();
    let toggle = Action::Command("auto-detect/codex".into());
    assert!(app.dispatch(toggle.clone()).is_err());
    assert!(!app.may_detect_new("codex") && !app.local_profiles.checking("codex"));
    // Turning it back on still requires a successful preference write.
    assert!(app.dispatch(toggle).is_err());
    fs::rename(&moved, &prefs).unwrap();
    app.complete(late).unwrap();
    app.dispatch(Action::Refresh).unwrap();
    pump(&mut app);
    assert!(!app.may_detect_new("codex") && !app.local_profiles.available("codex"));
    assert!(app.services.is_empty() && !p.db(Source::Codex).exists());
    assert!(Settings::existing(&p.root).unwrap().monitors.is_empty());
    assert!(app.stop());
}

#[test]
fn an_explicit_device_connection_after_opt_out_never_requests_limits() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let mut app = new(p.clone(), Arc::default());
    app.dispatch(Action::SelectProvider("codex".into()))
        .unwrap();
    command(&mut app, "auto-detect/codex");
    pump(&mut app);
    assert!(!app.may_detect_new("codex"));
    input(&p);
    command(&mut app, "connect-device/codex");
    pump(&mut app);
    assert_eq!(app.prefs.ordered, ["codex"]);
    assert!(app.prefs.detection_disabled.is_empty());
    assert!(app.stats["codex"].events > 0 && !app.prefs.allows_limits("codex"));
    app.dispatch(Action::Disconnect("codex".into())).unwrap();
    app.dispatch(Action::Refresh).unwrap();
    pump(&mut app);
    assert!(app.services.is_empty() && !app.may_detect_new("codex"));
    assert!(app.stop());
}

#[test]
fn failed_first_session_registration_keeps_setup_available_without_starting_a_scan() {
    for concurrent_edit in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        fixture(&p.codex, "a@example.invalid");
        input(&p);
        let mut app = new(p.clone(), Arc::default());
        app.prefs.cadence = Cadence::Manual;
        app.prefs.save(&p.root).unwrap();
        app.discover_profile(Source::Claude, Duration::ZERO);
        pump(&mut app);
        app.recheck_profile(Source::Codex);
        let hint = next_matching(&mut app, |e| matches!(e, Completed::Detected(_)));

        let file = p.root.join("preferences.json");
        let moved = p.root.join("preferences.tmp");
        let mut saved = Settings::existing(&p.root).unwrap();
        if concurrent_edit {
            saved.pace = !saved.pace;
            saved.save(&p.root).unwrap();
        } else {
            fs::rename(&file, &moved).unwrap();
        }
        assert!(app.complete(hint).is_err());
        if !concurrent_edit {
            fs::rename(&moved, &file).unwrap();
        }
        assert_eq!(Settings::existing(&p.root).unwrap(), saved);
        assert!(app.services.is_empty() && !p.db(Source::Codex).exists());
        assert!(!app.local_profiles.checking("codex") && app.local_profiles.checked("codex"));
        assert!(
            app.local_profiles.available("codex") && app.local_profiles.identity("codex").is_none()
        );
        let rows = app.render().rows;
        assert!(!rows.iter().any(|r| r.title.contains("Checking this Mac")));
        assert!(
            rows.iter()
                .any(|r| r.action == Some(Action::SelectProvider("codex".into())))
        );

        // Reload a changed preference set. A transient storage failure can
        // recover in the same session. Neither retries the old manual scan.
        if concurrent_edit {
            assert!(app.stop());
            drop(app);
            app = new(p.clone(), Arc::default());
            app.start();
        } else {
            app.discover_profile(Source::Codex, Duration::ZERO);
        }
        pump(&mut app);
        assert_eq!(app.prefs.pace, saved.pace);
        assert_eq!(app.prefs.ordered, ["codex"]);
        assert!(!app.prefs.allows_limits("codex") && !p.db(Source::Codex).exists());
        app.dispatch(Action::Refresh).unwrap();
        pump(&mut app);
        assert_eq!(app.stats["codex"].events, 1);
        assert!(app.stop());
    }
}

#[test]
fn first_codex_usage_is_ready_before_a_slow_sign_in_returns() {
    for disconnect in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        fixture(&p.codex, "a@example.invalid");
        input(&p);
        let mut app = new(p.clone(), Arc::default());
        app.local_profiles.lookup = Some(|req| {
            // A single file records exactly one synthetic account check.
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(req.data_root.join("probed"))
                .unwrap();
            local_probe(req).map(providers::LocalSignIn::Account)
        });
        app.discover_profile(Source::Codex, Duration::ZERO);
        let evidence = next_matching(&mut app, |e| matches!(e, Completed::Detected(_)));
        assert!(!p.root.join("probed").exists());
        app.complete(evidence).unwrap();
        assert_eq!(app.prefs.ordered, ["codex"]);
        assert!(app.local_profiles.checking("codex"));
        assert!(!app.prefs.allows_limits("codex"));
        // Hold the login result, as if the official tool were still starting.
        let login = next_matching(&mut app, |e| matches!(e, Completed::Detected(_)));
        while app.services["codex"].local_job.busy() {
            let e = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
            app.complete(e).unwrap();
        }
        assert!(app.stats["codex"].events > 0);
        assert!(app.local_profiles.identity("codex").is_none());
        assert!(app.local_profiles.pinnable("codex").is_none());
        if disconnect {
            app.dispatch(Action::Disconnect("codex".into())).unwrap();
        }
        app.complete(login).unwrap();
        pump(&mut app);
        assert_eq!(app.local_profiles.identity("codex").is_some(), !disconnect);
        assert_eq!(app.services.contains_key("codex"), !disconnect);
        assert!(app.prefs.monitors["codex"].accounts.is_empty());
        assert!(app.stop());
    }
}
