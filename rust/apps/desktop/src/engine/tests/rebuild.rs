use super::*;

fn has(app: &App, name: &str) -> bool {
    app.render()
        .rows
        .iter()
        .any(|row| row.action == Some(Action::Command(name.to_owned())))
}

fn diagnostic_details(app: &mut App, id: &str) {
    app.dispatch(Action::OpenSection(Section::Diagnostics))
        .unwrap();
    let cmd = format!("records-expand/{id}");
    if has(app, &cmd) {
        command(app, &cmd);
    }
}

#[test]
fn port_rebuild_from_diagnostics_requires_explicit_collection() {
    let mut issues = Vec::new();
    for id in ["codex", "claude"] {
        let dir = tempfile::tempdir().unwrap();
        let fixture = paths(&dir, Profile::Mac);
        input(&fixture);
        let dir = fixture.claude.join("projects").join("Lyra");
        fs::create_dir_all(&dir).unwrap();
        let record = serde_json::json!({
            "type":"assistant","timestamp":Timestamp::now().to_string(),"sessionId":"synthetic",
            "cwd":"/synthetic/Lyra","message":{"id":"reply","role":"assistant","model":"claude-sonnet-4-6",
            "usage":{"input_tokens":180,"output_tokens":20}}
        });
        fs::write(dir.join("synthetic.jsonl"), format!("{record}\n")).unwrap();
        let mut app = build(fixture, Arc::default());
        let rebuild = format!("rebuild/{id}");
        let pause = format!("pause/{id}");
        let settings = format!("rebuild-settings/{id}");
        app.dispatch(Action::Connect(id.into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::SelectProvider(id.into())).unwrap();
        assert!(has(&app, "expand/storage") && !has(&app, &rebuild));
        command(&mut app, "expand/storage");
        assert!(has(&app, &pause) && has(&app, &rebuild));
        command(&mut app, &pause);
        pump(&mut app);
        assert!(!app.prefs.collects(id) && !has(&app, &rebuild));
        diagnostic_details(&mut app, id);
        if has(&app, &rebuild) || !has(&app, &settings) {
            issues.push(format!(
                "{id} offered a disabled rebuild or no settings link"
            ));
        }
        let before = app.banner.clone();
        command(&mut app, &rebuild);
        assert!(!app.services[id].local_job.busy());
        if before == app.banner {
            issues.push(format!("{id} ignored a late command without explanation"));
        }
        if has(&app, &settings) {
            command(&mut app, &settings);
        } else {
            app.dispatch(Action::SelectProvider(id.into())).unwrap();
        }
        assert!(has(&app, &pause) && !app.prefs.collects(id));
        command(&mut app, &pause);
        pump(&mut app);
        diagnostic_details(&mut app, id);
        assert!(has(&app, &rebuild));
        command(&mut app, &rebuild);
        assert!(app.services[id].local_job.busy());
        assert!(!has(&app, &rebuild));
        command(&mut app, &rebuild);
        assert!(app.banner.contains("already being processed"));
        pump(&mut app);
        assert!(app.banner.contains("rebuilt"), "{id}: {}", app.banner);
        assert_eq!(app.stats[id].events, 1);
        let totals = app.services[id]
            .provider
            .local_usage
            .as_ref()
            .unwrap()
            .totals[&Period::AllTime]
            .total();
        assert_eq!(totals, if id == "codex" { 1200 } else { 200 });
        assert!(app.stop());
    }
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn blocked_rebuild_preserves_pending_work_and_allows_read_only_projection() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    input(&fixture);
    let mut app = build(fixture, Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    diagnostic_details(&mut app, "codex");
    let key = "rebuild/codex";
    let pending = app.services.get_mut("codex").unwrap().local_job.begin();
    command(&mut app, key);
    assert!(pending.active());
    assert!(app.banner.contains("already being processed"));
    app.services.get_mut("codex").unwrap().local_job.cancel();
    app.incomplete_clear.insert("codex".into());
    command(&mut app, key);
    assert!(app.banner.contains("interrupted deletion"));
    assert!(!has(&app, key) && has(&app, "clear/codex"));
    app.incomplete_clear.clear();
    app.clearing.insert("codex".into());
    command(&mut app, key);
    assert!(app.banner.contains("Clearing"));
    app.clearing.clear();
    let transfer = app.transfer.job.begin();
    command(&mut app, key);
    assert!(transfer.active());
    assert!(app.banner.contains("migration"));
    app.transfer.job.cancel();
    app.prefs.monitor("codex").unwrap().paused = true;
    app.prefs.save(&app.paths.root).unwrap();
    command(&mut app, key);
    assert!(app.banner.contains("paused") && !has(&app, key));
    assert!(!app.services["codex"].local_job.busy());
    assert!(has(&app, "reconnect/codex"));
    app.local("codex", jobs::Operation::Reopen);
    assert!(app.services["codex"].local_job.busy());
    pump(&mut app);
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
    assert!(app.prefs.monitors["codex"].paused);
    assert!(app.stop());
}

#[test]
fn queued_cancel_missing_source_and_rejected_writer_keep_the_successful_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    let log = input(&fixture);
    let original = fs::read(&log).unwrap();
    let mut app = build(fixture, Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::SelectProvider("codex".into()))
        .unwrap();
    let unchanged = |app: &App| {
        let snapshot = contract::read_snapshot(&app.paths.snapshot, Profile::Mac).unwrap();
        assert_eq!(
            snapshot.providers[0].local_usage.as_ref().unwrap().totals[&Period::AllTime].total(),
            1200
        );
    };
    let (release, wait) = mpsc::channel();
    assert!(app.writer.submit(move || {
        let _ = wait.recv_timeout(Duration::from_secs(10));
    }));
    command(&mut app, "rebuild/codex");
    command(&mut app, "halt");
    assert!(app.banner.contains("cancelled") && !app.services["codex"].local_job.busy());
    release.send(()).unwrap();
    unchanged(&app);
    let old = app.paths.codex.join("old");
    fs::rename(log.parent().unwrap(), &old).unwrap();
    command(&mut app, "rebuild/codex");
    pump(&mut app);
    assert!(app.banner.contains("did not finish"));
    unchanged(&app);
    fs::rename(&old, log.parent().unwrap()).unwrap();
    assert!(app.writer.finish());
    command(&mut app, "rebuild/codex");
    assert!(!app.services["codex"].local_job.busy());
    assert!(app.banner.contains("Could not start"));
    unchanged(&app);
    assert_eq!(fs::read(log).unwrap(), original);
    assert!(app.stop());
}
