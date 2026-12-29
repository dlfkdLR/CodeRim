use super::*;

#[test]
fn independent_local_and_limit_switches_revoke_queued_results_without_erasing_history() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    input(&paths);
    let mut app = build(paths.clone(), Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    let local = app.services["codex"].provider.local_usage.clone().unwrap();
    assert_eq!(local.totals[&Period::AllTime].total(), 1200);
    assert!(!app.services["codex"].provider.limits.windows.is_empty());
    let stale = app
        .services
        .get_mut("codex")
        .unwrap()
        .request(Reason::User, Cadence::Manual, 1)
        .unwrap();
    command(&mut app, "local-limits/codex");
    assert!(!stale.active());
    let result = sample(&providers::Request::new("codex", Profile::Mac, &paths.root));
    app.complete(Completed::Limit(
        "codex".into(),
        stale,
        Box::new(result),
        None,
    ))
    .unwrap();
    assert_eq!(
        app.services["codex"].provider.local_usage.as_ref(),
        Some(&local)
    );
    let exported = contract::read_snapshot(&paths.snapshot, Profile::Mac).unwrap();
    let row = exported.providers.iter().find(|p| p.id == "codex").unwrap();
    assert!(row.limits.windows.is_empty() && row.plan.is_none());
    app.dispatch(Action::Refresh).unwrap();
    assert!(app.services["codex"].local_job.busy() && !app.services["codex"].busy());
    pump(&mut app);
    command(&mut app, "pause/codex");
    command(&mut app, "local-limits/codex");
    assert!(!app.services["codex"].local_job.busy() && app.services["codex"].busy());
    pump(&mut app);
    assert_eq!(app.services["codex"].provider.limits.windows.len(), 1);
    assert!(app.stop());
    drop(app);
    let mut app = build(paths, Arc::default());
    pump(&mut app);
    assert!(!app.prefs.collects("codex") && app.prefs.allows_limits("codex"));
    assert_eq!(
        app.services["codex"]
            .provider
            .local_usage
            .as_ref()
            .unwrap()
            .totals[&Period::AllTime]
            .total(),
        1200
    );
    assert!(app.stop());
}

#[test]
fn back_restores_the_query_and_explicit_choices_are_validated() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    app.dispatch(Action::Search("bedrock".into())).unwrap();
    app.dispatch(Action::SelectProvider("bedrock".into()))
        .unwrap();
    let frame = app.render();
    assert_eq!(frame.selected_provider.as_deref(), Some("bedrock"));
    assert!(!frame.can_search() && frame.search.is_empty());
    app.dispatch(Action::OpenSection(Section::Providers))
        .unwrap();
    assert_eq!(app.search, "bedrock");
    assert!(app.services.is_empty());
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    command(&mut app, "choose/week/1");
    command(&mut app, "choose/week/1");
    assert_eq!(app.prefs.week, WeekStart::Sunday);
    command(&mut app, "choose/cadence/5");
    command(&mut app, "choose/cadence/9999");
    assert_eq!(app.prefs.cadence, Cadence::Every15m);
    command(&mut app, "choose/resets/2");
    assert!(!app.prefs.automatic_resets && !app.prefs.relative_resets);
    assert!(app.stop());
}

#[test]
fn first_mac_opens_general_once_and_an_intentional_empty_setup_stays_empty() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let create = || {
        App::open(
            paths.clone(),
            mpsc::channel().0,
            Some(Arc::new(Memory::default())),
            sample,
        )
        .unwrap()
    };
    let mut app = create();
    let initial = app.render();
    assert_eq!(initial.section, Section::General);
    assert_eq!(initial.request.unwrap().effect, Effect::ShowSettings);
    for expected in [
        Action::Command("import".into()),
        Action::SelectProvider("codex".into()),
        Action::OpenSection(Section::Providers),
    ] {
        assert!(
            initial
                .rows
                .iter()
                .any(|row| row.action.as_ref() == Some(&expected)),
            "{expected:?}"
        );
    }
    app.dispatch(Action::OpenSection(Section::Providers))
        .unwrap();
    assert!(app.services.is_empty());
    assert!(app.stop());
    drop(app);
    let mut reopened = create();
    assert!(reopened.services.is_empty() && reopened.render().request.is_none());
    reopened.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut reopened);
    reopened
        .dispatch(Action::Disconnect("codex".into()))
        .unwrap();
    assert!(reopened.stop());
    drop(reopened);
    let mut empty = create();
    assert!(empty.services.is_empty() && empty.render().request.is_none());
    assert!(empty.stop());
}

#[test]
fn account_history_is_separately_scheduled_rate_limited_and_respects_manual_mode() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let mut app = build(paths.clone(), Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    command(&mut app, "history-consent");
    command(&mut app, "local-limits/codex");
    assert!(!app.prefs.allows_limits("codex"));
    // No secrets are stored, so a real request cannot leave the worker.
    app.prefs
        .monitor("codex")
        .unwrap()
        .fields
        .extend(["profile_token".into(), "profile_account".into()]);
    app.prefs.save(&paths.root).unwrap();
    assert_eq!(app.history_delay(), Duration::from_secs(900));
    command(&mut app, "choose/history-interval/0");
    assert_eq!(app.history_delay(), Duration::from_secs(300));
    assert!(
        Settings::existing(&paths.root)
            .unwrap()
            .history_five_minutes
    );
    app.account_history(Reason::Timer);
    assert!(!app.services["codex"].account_job.busy());
    let manual = |app: &App| {
        app.render()
            .rows
            .iter()
            .any(|r| matches!(&r.action,Some(Action::Command(key)) if key=="history-refresh"))
    };
    assert!(manual(&app));
    command(&mut app, "history-refresh");
    assert!(app.services["codex"].account_job.busy());
    let ticket = app.services.get_mut("codex").unwrap().account_job.begin();
    app.complete(Completed::History(ticket, Err(Failure::RateLimited)))
        .unwrap();
    let hold = app.history_limited_until.unwrap();
    assert!(hold > Instant::now() + Duration::from_secs(890));
    command(&mut app, "choose/history-interval/1");
    command(&mut app, "choose/history-interval/0");
    assert!(app.profile_retry.unwrap() >= hold);
    command(&mut app, "history-refresh");
    assert!(!app.services["codex"].account_job.busy());
    assert!(app.stop());
    drop(app);
    let mut app = build(paths, Arc::default());
    app.prefs.cadence = Cadence::Automatic;
    app.prefs.save(&app.paths.root).unwrap();
    app.refresh("codex", Reason::FileChanged);
    assert!(!app.services["codex"].account_job.busy());
    app.refresh("codex", Reason::Timer);
    assert!(app.services["codex"].account_job.busy() && !app.services["codex"].busy());
    assert!(app.stop());
}

#[test]
fn provider_list_uses_the_ring_reading_and_bell_targets_only_its_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    input(&app.paths);
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Providers))
        .unwrap();
    if !app.prefs.thresholds {
        app.dispatch(Action::ToggleAlerts).unwrap();
    }
    let frame = app.render();
    let row = frame
        .rows
        .iter()
        .find(|row| row.action == Some(Action::SelectProvider("codex".into())))
        .unwrap();
    assert!(row.detail.contains(&frame.rings[0].detail) && row.detail.contains("Private account"));
    command(&mut app, "list-mute/codex");
    command(&mut app, "list-mute/claude");
    let frame = app.render();
    assert!(frame.selected_provider.is_none());
    assert_eq!(frame.form.muted_providers.len(), 1);
    assert!(frame.form.muted_providers.contains("codex"));
    assert!(!app.prefs.monitors.contains_key("claude"));
    assert!(rendered(&app).contains("Private account"));
    app.dispatch(Action::ToggleAlerts).unwrap();
    command(&mut app, "list-mute/codex");
    assert!(app.prefs.monitors["codex"].muted);
    app.dispatch(Action::ToggleAlerts).unwrap();
    command(&mut app, "list-mute/codex");
    assert!(!app.prefs.monitors["codex"].muted);
    assert!(app.stop());
}

#[test]
fn disconnect_clears_only_the_removed_usage_selection_after_a_concurrent_edit() {
    for switch in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        let mut app = build(p.clone(), Arc::default());
        for id in ["codex", "claude"] {
            app.dispatch(Action::Connect(id.into())).unwrap();
        }
        pump(&mut app);
        command(&mut app, "source/codex");
        let mut changed = Settings::existing(&p.root).unwrap();
        assert_eq!(changed.usage_provider.as_deref(), Some("codex"));
        changed.pace = !changed.pace;
        if switch {
            changed.usage_provider = Some("claude".into());
        }
        changed.save(&p.root).unwrap();
        app.dispatch(Action::Disconnect("codex".into())).unwrap();
        assert!(app.stop());
        drop(app);

        let mut resumed = build(p, Arc::default());
        pump(&mut resumed);
        assert_eq!(resumed.prefs.ordered, ["claude"]);
        assert_eq!(resumed.prefs.pace, changed.pace);
        assert_eq!(
            resumed.prefs.usage_provider.as_deref(),
            switch.then_some("claude")
        );
        assert!(!resumed.services.contains_key("codex"));
        assert!(resumed.stop());
    }
}

#[test]
fn restart_removes_a_revoked_export_even_when_no_job_will_replace_it() {
    for id in ["codex", "claude"] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        let mut app = build(p.clone(), Arc::default());
        app.prefs.collection_disabled.push(id.into());
        app.prefs.save(&p.root).unwrap();
        app.dispatch(Action::Connect(id.into())).unwrap();
        pump(&mut app);
        assert!(!p.db(local_source(id).unwrap()).exists());
        // Keep the last good snapshot on disk while failing its replacement.
        app.paths.snapshot = p.root.clone();
        assert!(
            app.dispatch(Action::Command(format!("local-limits/{id}")))
                .is_err()
        );
        assert!(app.stop());
        drop(app);
        let exported = || contract::read_snapshot(&p.snapshot, p.profile).unwrap();
        assert!(!exported().providers[0].limits.windows.is_empty());

        let mut app = App::open(
            p.clone(),
            mpsc::channel().0,
            Some(Arc::<Memory>::default()),
            |_| panic!("Revoked limits must stay off"),
        )
        .unwrap();
        assert!(!app.prefs.allows_limits(id) && !app.prefs.collects(id));
        let clean = Provider::new(id, true).unwrap();
        assert_eq!(exported().providers[0], clean);
        assert_eq!(app.services[id].provider, clean);
        let phone = app.phone_projection(Timestamp::now(), false);
        assert!(phone.providers[0].windows.is_empty() && phone.providers[0].updated_at.is_none());
        app.start();
        app.dispatch(Action::Refresh).unwrap();
        pump(&mut app);
        assert_eq!(exported().providers[0], clean);
        assert!(app.stop());
        drop(app);

        let mut clean_restart = build(p, Arc::default());
        assert!(clean_restart.published.is_none());
        assert!(clean_restart.stop());
    }
}

#[test]
fn restart_clears_partial_quota_metadata_but_keeps_local_history_and_clocks() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    input(&p);
    let mut app = build(p.clone(), Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    app.dispatch(Action::Connect("claude".into())).unwrap();
    pump(&mut app);
    let mut old = contract::read_snapshot(&p.snapshot, p.profile).unwrap();
    assert_eq!(old.providers[1].id, "claude");
    assert!(!old.providers[1].limits.windows.is_empty());
    let row = &mut old.providers[0];
    assert!(row.local_usage.is_some() && row.history.is_some());
    row.fidelity = "cached".into();
    row.limits.windows.clear();
    row.limits.state = State::Unavailable;
    row.limits.message = Some("Old account".into());
    row.limits.headline_id = Some("primary".into());
    contract::write_snapshot(&p.snapshot, &old, p.profile).unwrap();
    app.paths.snapshot = p.root.clone();
    assert!(
        app.dispatch(Action::Command("local-limits/codex".into()))
            .is_err()
    );
    assert!(app.stop());
    drop(app);
    let mut app = App::open(
        p.clone(),
        mpsc::channel().0,
        Some(Arc::<Memory>::default()),
        |_| panic!("Revoked limits must stay off"),
    )
    .unwrap();
    let repaired = contract::read_snapshot(&p.snapshot, p.profile).unwrap();
    // Leave the unrelated reading on disk with its original timestamp.
    // Neither cached account should enter the live desktop/phone projection.
    assert_eq!(repaired.providers[1], old.providers[1]);
    assert!(
        app.phone_projection(Timestamp::now(), false)
            .providers
            .iter()
            .all(|row| {
                row.windows.is_empty() && row.updated_at.is_none() && row.today_tokens.is_none()
            })
    );
    let row = old.providers.remove(0);
    let expected = Provider {
        local_usage: row.local_usage,
        history: row.history,
        ..Provider::new("codex", true).unwrap()
    };
    assert_eq!(repaired.providers[0], expected);
    assert_eq!(
        app.services["codex"].provider,
        Provider::new("codex", true).unwrap()
    );
    app.start();
    pump(&mut app);
    let refreshed = contract::read_snapshot(&p.snapshot, p.profile).unwrap();
    assert_eq!(refreshed.providers[0].limits, contract::Limits::default());
    assert_eq!(refreshed.providers[0].plan, None);
    assert_eq!(
        refreshed.providers[0].local_usage.as_ref().unwrap().totals[&Period::AllTime].total(),
        1200
    );
    assert!(app.stop());
}

#[test]
fn revoking_limits_survives_export_errors_and_reopening_the_app() {
    for id in ["codex", "claude"] {
        for blocked in ["snapshot.json", "notifications.json"] {
            let dir = tempfile::tempdir().unwrap();
            let paths = paths(&dir, Profile::Mac);
            let mut app = build(paths.clone(), Arc::default());
            app.dispatch(Action::Connect(id.into())).unwrap();
            pump(&mut app);
            assert!(app.prefs.allows_limits(id));
            assert!(!app.services[id].provider.limits.windows.is_empty());
            let target = paths.root.join(blocked);
            if target.exists() {
                fs::remove_file(&target).unwrap();
            }
            fs::create_dir(&target).unwrap();
            let result = app.dispatch(Action::Command(format!("local-limits/{id}")));
            assert!(result.is_err(), "export failure must remain visible");
            assert!(!app.prefs.allows_limits(id));
            assert!(app.services[id].provider.limits.windows.is_empty());
            let saved = Settings::existing(&paths.root).unwrap();
            assert!(
                !saved.allows_limits(id),
                "{id} after failing to write {blocked}"
            );
            assert!(saved.collects(id));
            if blocked == "notifications.json" {
                let snapshot = contract::read_snapshot(&paths.snapshot, Profile::Mac).unwrap();
                assert!(snapshot.providers[0].limits.windows.is_empty());
            }
            assert!(app.stop());
            drop(app);
            fs::remove_dir(&target).unwrap();
            let mut reopened = App::open(
                paths,
                mpsc::channel().0,
                Some(Arc::new(Memory::default())),
                |_| panic!("Restart must not restore account checks"),
            )
            .unwrap();
            reopened.start();
            pump(&mut reopened);
            assert!(!reopened.prefs.allows_limits(id) && reopened.prefs.collects(id));
            assert!(reopened.services[id].provider.limits.windows.is_empty());
            reopened.dispatch(Action::Refresh).unwrap();
            assert!(!reopened.services[id].busy());
            pump(&mut reopened);
            assert!(reopened.stop());
        }
    }
}

fn retry_button(app: &App) -> Option<Action> {
    let action = Action::Command("retry-exports".into());
    app.render()
        .rows
        .into_iter()
        .find(|r| r.action.as_ref() == Some(&action))
        .and_then(|r| {
            assert_eq!(r.button_title(true), "다시 저장");
            assert_eq!(r.button_title(false), "Retry save");
            r.action
        })
}

#[test]
fn diagnostics_retries_both_exports_independently_without_fetching_or_changing_consent() {
    for first in ["snapshot.json", "notifications.json"] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, Profile::Mac);
        input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        // Compare public values at the snapshot schema's whole-second precision.
        let before = contract::read_snapshot(&paths.snapshot, Profile::Mac)
            .unwrap()
            .providers
            .remove(0);
        assert!(before.local_usage.is_some() && before.history.is_some());
        let revision = app.widget_revision.publication;
        app.fetch = |_| panic!("Retrying files must never start a limit check");
        for name in ["snapshot.json", "notifications.json"] {
            let path = paths.root.join(name);
            fs::rename(&path, path.with_extension("old")).unwrap();
            fs::create_dir(path).unwrap();
        }
        let failed = app
            .dispatch(Action::Command("local-limits/codex".into()))
            .unwrap_err();
        app.report_error(failed.as_ref());
        assert!(app.render().status.contains("Diagnostics"));
        app.report_error(&std::io::Error::other("settings"));
        assert!(app.render().status.contains("Could not apply"));
        assert!(
            !Settings::existing(&paths.root)
                .unwrap()
                .allows_limits("codex")
        );
        let prefs = fs::read(paths.root.join("preferences.json")).unwrap();
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        let retry =
            retry_button(&app).expect("Diagnostics should offer to retry the failed writes");
        assert!(app.render().status.contains("Diagnostics"));
        fs::remove_dir(paths.root.join(first)).unwrap();
        assert!(app.dispatch(retry.clone()).is_err());
        assert!(paths.root.join(first).is_file());
        assert_eq!(retry_button(&app), Some(retry.clone()));
        let second = if first == "snapshot.json" {
            "notifications.json"
        } else {
            "snapshot.json"
        };
        fs::remove_dir(paths.root.join(second)).unwrap();
        app.dispatch(retry.clone()).unwrap();
        let exported = contract::read_snapshot(&paths.snapshot, Profile::Mac).unwrap();
        assert_eq!(exported.providers[0].local_usage, before.local_usage);
        assert_eq!(exported.providers[0].history, before.history);
        assert!(exported.providers[0].limits.windows.is_empty());
        assert_eq!(app.widget_revision.publication, revision + 1);
        assert_eq!(app.widget_revision.invalidation, revision + 1);
        assert_eq!(
            fs::read(paths.root.join("notifications.json")).unwrap(),
            serde_json::to_vec(&app.alerts).unwrap()
        );
        assert_eq!(
            fs::read(paths.root.join("preferences.json")).unwrap(),
            prefs
        );
        assert!(retry_button(&app).is_none());
        assert!(!app.render().status.contains("Diagnostics"));
        app.dispatch(retry).unwrap();
        assert_eq!(app.widget_revision.publication, revision + 1);
        assert!(!app.services["codex"].busy() && !app.services["codex"].local_job.busy());
        assert!(app.stop());
    }
}

#[test]
fn wake_or_refresh_recovers_disconnected_snapshot_without_reconnecting() {
    for action in [Action::Wake, Action::Refresh] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, Profile::Mac);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("claude".into())).unwrap();
        pump(&mut app);
        app.fetch = |_| panic!("Disconnected service cannot run");
        app.paths.snapshot = paths.root.clone();
        assert!(app.dispatch(Action::Disconnect("claude".into())).is_err());
        app.paths.snapshot = paths.snapshot.clone();
        let read = || contract::read_snapshot(&paths.snapshot, Profile::Mac).unwrap();
        assert!(read().providers[0].enabled);
        app.dispatch(action).unwrap();
        pump(&mut app);
        assert!(app.services.is_empty());
        assert!(
            read()
                .providers
                .iter()
                .all(|p| !p.enabled && p.limits.windows.is_empty())
        );
        assert!(app.stop());
    }
}

#[cfg(unix)]
#[test]
fn blocked_startup_repair_can_resume_without_discarding_other_cached_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = paths(&dir, Profile::Mac);
    input(&p);
    let mut app = build(p.clone(), Arc::default());
    for id in ["codex", "claude"] {
        app.dispatch(Action::Connect(id.into())).unwrap();
    }
    pump(&mut app);
    let stored = contract::read_snapshot(&p.snapshot, Profile::Mac).unwrap();
    app.paths.snapshot = p.root.clone();
    assert!(
        app.dispatch(Action::Command("local-limits/codex".into()))
            .is_err()
    );
    assert!(app.stop());
    drop(app);
    let archive = p.root.join("cache");
    let link = p.root.join("blocked");
    fs::create_dir(&archive).unwrap();
    fs::rename(&p.snapshot, archive.join("snapshot.json")).unwrap();
    std::os::unix::fs::symlink(&archive, &link).unwrap();
    p.snapshot = link.join("snapshot.json");
    let mut app = App::open(
        p.clone(),
        mpsc::channel().0,
        Some(Arc::<Memory>::default()),
        |_| panic!("Unexpected quota"),
    )
    .unwrap();
    app.dispatch(Action::OpenSection(Section::Diagnostics))
        .unwrap();
    let retry = retry_button(&app).unwrap();
    assert!(app.dispatch(retry.clone()).is_err());
    assert!(app.published.is_none());
    fs::remove_file(&link).unwrap();
    fs::rename(archive, link).unwrap();
    app.dispatch(retry).unwrap();
    assert!(retry_button(&app).is_none());
    let repaired = contract::read_snapshot(&p.snapshot, p.profile).unwrap();
    assert_eq!(repaired.providers[1], stored.providers[1]);
    assert_eq!(
        repaired.providers[0].local_usage,
        stored.providers[0].local_usage
    );
    assert_eq!(repaired.providers[0].history, stored.providers[0].history);
    assert!(repaired.providers[0].limits.windows.is_empty());
    assert_eq!(app.widget_revision.invalidation, 1);
    assert!(app.services["claude"].provider.limits.windows.is_empty());
    assert!(app.stop());
}
