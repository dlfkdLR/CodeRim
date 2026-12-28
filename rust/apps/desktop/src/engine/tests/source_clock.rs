use super::*;

fn local(app: &App) -> &contract::LocalUsage {
    app.services["codex"].provider.local_usage.as_ref().unwrap()
}

#[test]
fn accepted_scan_and_rebuild_advance_the_clock_but_superseded_jobs_and_reopens_do_not() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let file = input(&p);
    let old = Timestamp::from_second(Timestamp::now().as_second() - 600).unwrap();
    let mut log = fs::read_to_string(&file)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    log[1]["timestamp"] = serde_json::json!(old);
    fs::write(&file, format!("{}\n{}\n", log[0], log[1])).unwrap();
    let mut app = build(p.clone(), Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    let first = local(&app).updated_at.unwrap();
    assert!(first.as_second() >= old.as_second() + 600);
    assert_eq!(app.stats["codex"].latest_ms, Some(old.as_millisecond()));
    assert_eq!(local(&app).state, State::Ready);
    assert_eq!(local(&app).totals[&Period::AllTime].total(), 1200);

    // Let the writer finish the scan but replace the ticket before the
    // result reaches the app owner. Only the original check may survive.
    app.local("codex", jobs::Operation::Scan);
    let stale = loop {
        let event = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
        if matches!(&event,Completed::Local(id,_,jobs::Operation::Scan,Some(_)) if id=="codex") {
            break event;
        }
        app.complete(event).unwrap();
    };
    app.local("codex", jobs::Operation::Reopen);
    app.complete(stale).unwrap();
    pump(&mut app);
    assert_eq!(local(&app).updated_at, Some(first));
    app.local("codex", jobs::Operation::Rebuild);
    pump(&mut app);
    let rebuilt = local(&app).updated_at.unwrap();
    assert!(rebuilt > first);
    assert_eq!(app.stats["codex"].latest_ms, Some(old.as_millisecond()));
    fs::remove_file(file).unwrap();
    app.local("codex", jobs::Operation::Scan);
    pump(&mut app);
    assert_eq!(local(&app).updated_at, Some(rebuilt));
    command(&mut app, "week");
    pump(&mut app);
    assert_eq!(local(&app).updated_at, Some(rebuilt));
    assert!(app.stop());
    drop(app);
    let mut app = build(p, Arc::default());
    pump(&mut app);
    assert_eq!(local(&app).updated_at, Some(rebuilt));
    let key = opaque_id().unwrap();
    let monitor = app.prefs.monitor("codex").unwrap();
    monitor.accounts.push(key.clone());
    monitor.selected = Some(key);
    app.prefs.save(&app.paths.root).unwrap();
    app.local("codex", jobs::Operation::Reopen);
    pump(&mut app);
    assert_eq!(
        local(&app).updated_at,
        None,
        "selected profile is unavailable"
    );
    assert_eq!(local(&app).totals[&Period::AllTime].total(), 1200);
    assert!(app.stop());
}
