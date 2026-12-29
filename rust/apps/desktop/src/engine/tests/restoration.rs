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
    app.complete(Completed::Limit("codex".into(), stale, Box::new(result)))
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
    app.prefs.privacy = true;
    assert!(!manual(&app));
    app.prefs.privacy = false;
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
    app.dispatch(Action::SetPrivacy(true)).unwrap();
    assert!(
        !app.render()
            .rows
            .iter()
            .any(|row| row.detail.contains("Private account"))
    );
    app.dispatch(Action::ToggleAlerts).unwrap();
    command(&mut app, "list-mute/codex");
    assert!(app.prefs.monitors["codex"].muted);
    app.dispatch(Action::ToggleAlerts).unwrap();
    command(&mut app, "list-mute/codex");
    assert!(!app.prefs.monitors["codex"].muted);
    assert!(app.stop());
}
