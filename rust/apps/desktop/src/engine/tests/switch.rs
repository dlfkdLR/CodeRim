//! End-to-end occupied migration tests use private roots, synthetic Swift
//! schema-v18 stores and an in-memory vault. No account access is needed.
use super::*;
use coderim_migration::exchange;

fn active(paths: &Paths) -> Vec<(String, i64)> {
    contract::read_snapshot(&paths.snapshot, Profile::Mac)
        .unwrap()
        .providers
        .into_iter()
        .filter(|v| v.enabled)
        .map(|p| {
            (
                p.id,
                p.local_usage.unwrap().totals[&Period::AllTime].total(),
            )
        })
        .collect()
}

fn trial(paths: &Paths) -> App {
    input(paths);
    let mut app = build(paths.clone(), Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    app.fetch = |_| panic!("preview or activation attempted a quota request");
    app.dispatch(Action::OpenSection(Section::Diagnostics))
        .unwrap();
    assert_eq!(active(paths), [("codex".into(), 1200)]);
    app
}

#[test]
fn occupied_comparison_cancel_switch_restart_return_and_explicit_discard() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let original = legacy_history(dir.path(), Profile::Mac);
    let swift = original.join("CodexMeter.sqlite");
    let unchanged = fs::read(&swift).unwrap();
    let mut app = trial(&p);
    app.prefs.mobile_titles = true;
    app.prefs.mobile_paired = true;
    app.prefs.monitor("codex").unwrap().account_history = true;
    app.prefs.save(&p.root).unwrap();
    let before = app.prefs.clone();
    for section in [Section::General, Section::Providers, Section::Diagnostics] {
        app.dispatch(Action::OpenSection(section)).unwrap();
        assert!(rendered(&app).contains("History migration and recovery"));
    }
    select_original(&mut app, &original);
    let view = rendered(&app);
    for expected in [
        "Active · day",
        "Copy · day",
        "Deleted through",
        "retained size",
        "1,200",
        "1,577",
        "Keep current history",
    ] {
        assert!(view.contains(expected), "missing {expected}");
    }
    command(&mut app, "import-cancel");
    assert_eq!(app.prefs, before);
    assert!(app.transfer.kept.is_empty());
    assert_eq!(active(&p), [("codex".into(), 1200)]);
    select_original(&mut app, &original);
    command(&mut app, "import-apply");
    pump(&mut app);
    assert!(!app.transfer.interrupted, "{}", app.banner);
    assert_eq!(active(&p), [("claude".into(), 324), ("codex".into(), 1577)]);
    assert!(
        app.prefs
            .monitors
            .values()
            .all(|m| m.paused && !m.account_history)
    );
    assert!(!app.prefs.mobile_paired && !app.prefs.mobile_titles);
    assert!(!app.prefs.thresholds && !app.prefs.completion);
    assert_eq!(app.transfer.kept.len(), 1);
    let id = app.transfer.kept[0].id.clone();
    assert!(!rendered(&app).contains("Revert migration"));
    assert!(app.stop());
    drop(app);
    let mut app = build(p.clone(), Arc::default());
    app.fetch = |_| panic!("restoring paused monitors attempted a quota request");
    pump(&mut app);
    assert_eq!(app.transfer.kept[0].id, id);
    command(&mut app, &format!("import-restore/{id}"));
    pump(&mut app);
    assert!(
        rendered(&app).contains("Retained history preview"),
        "{}",
        app.banner
    );
    command(&mut app, "import-apply");
    pump(&mut app);
    assert_eq!(active(&p), [("codex".into(), 1200)], "{}", app.banner);
    assert_eq!(app.prefs.ordered, before.ordered);
    assert_ne!(
        app.prefs.monitors["codex"].revision,
        before.monitors["codex"].revision
    );
    assert!(app.prefs.monitors["codex"].paused);
    assert!(!app.prefs.monitors["codex"].account_history);
    assert_eq!(app.transfer.kept.len(), 1);
    let retained = &app.transfer.kept[0];
    assert!(retained.imported());
    let remove = format!("import-discard/{}", retained.id);
    command(&mut app, &remove);
    command(&mut app, "cancel");
    assert_eq!(app.transfer.kept.len(), 1);
    command(&mut app, &remove);
    command(&mut app, "confirm");
    pump(&mut app);
    assert!(exchange::kept(&app.lock).unwrap().is_empty());
    assert_eq!(active(&p), [("codex".into(), 1200)]);
    assert_eq!(fs::read(swift).unwrap(), unchanged);
    assert!(app.stop());
}

#[test]
fn after_disconnect_or_empty_directory_import_remains_available_and_preserves_empty_selection() {
    for connected in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        let original = legacy_history(dir.path(), Profile::Mac);
        let mut app = if connected {
            let mut app = trial(&p);
            app.dispatch(Action::Disconnect("codex".into())).unwrap();
            app
        } else {
            let app = build(p.clone(), Arc::default());
            fs::create_dir_all(p.root.join("records")).unwrap();
            app
        };
        for section in [Section::Providers, Section::Diagnostics] {
            app.dispatch(Action::OpenSection(section)).unwrap();
            assert!(rendered(&app).contains("History migration and recovery"));
        }
        command(&mut app, "import");
        let serial = app.render().request.unwrap().serial;
        app.dispatch(Action::Reply(serial, Reply::Cancel)).unwrap();
        assert!(!app.transfer.showing());
        app.dispatch(Action::SetPrivacy(true)).unwrap();
        assert!(rendered(&app).contains("Turn off screen sharing"));
        command(&mut app, "import");
        assert!(app.render().request.is_none());
        app.dispatch(Action::SetPrivacy(false)).unwrap();
        select_original(&mut app, &original);
        command(&mut app, "import-apply");
        pump(&mut app);
        assert_eq!(app.transfer.kept.len(), 1, "{}", app.banner);
        let id = app.transfer.kept[0].id.clone();
        command(&mut app, &format!("import-restore/{id}"));
        pump(&mut app);
        command(&mut app, "import-apply");
        pump(&mut app);
        assert!(app.services.is_empty(), "{}", app.banner);
        assert!(active(&p).is_empty());
        if connected {
            command(&mut app, "import-read");
            pump(&mut app);
            let rows = app.transfer.recovered.as_ref().unwrap();
            assert_eq!(
                rows[0].local_usage.as_ref().unwrap().totals[&Period::AllTime].total(),
                1200
            );
        }
        assert!(app.stop());
    }
}

#[test]
fn clearing_after_switch_propagates_and_blocks_older_swift_reimport() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let original = legacy_history(dir.path(), Profile::Mac);
    let mut app = trial(&p);
    select_original(&mut app, &original);
    command(&mut app, "import-apply");
    pump(&mut app);
    command(&mut app, "clear/codex");
    command(&mut app, "confirm");
    pump(&mut app);
    assert!(app.incomplete_clear.is_empty(), "{}", app.banner);
    let id = app.transfer.kept[0].id.clone();
    command(&mut app, &format!("import-restore/{id}"));
    pump(&mut app);
    command(&mut app, "import-apply");
    pump(&mut app);
    assert_eq!(active(&p), [("codex".into(), 0)], "{}", app.banner);
    app.begin_preview(original);
    pump(&mut app);
    assert!(rendered(&app).contains("Deletion conflict"));
    assert!(!rendered(&app).contains("Activate verified"));
    command(&mut app, "import-apply");
    pump(&mut app);
    assert_eq!(active(&p), [("codex".into(), 0)]);
    assert!(app.stop());
}

#[test]
fn interrupted_switch_resumes_before_starting_workers_at_each_durable_boundary() {
    use coderim_runtime::legacy;
    const PARENT: &str = "CODERIM_TEST_SWITCH_PARENT";
    const PHASE: &str = "CODERIM_TEST_SWITCH_PHASE";
    if let Some(parent) = std::env::var_os(PARENT) {
        let phase = std::env::var(PHASE).unwrap();
        let dir = tempfile::tempdir_in(parent).unwrap();
        let p = paths(&dir, Profile::Mac);
        let original = legacy_history(dir.path(), Profile::Mac);
        let mut app = trial(&p);
        let before = app.prefs.clone();
        assert!(app.stop());
        drop(app);
        let lock = Arc::new(history::exclusive(&p.root).unwrap());
        let inputs = coderim_migration::Input::from_directory(&original).unwrap();
        let now = Timestamp::now();
        let zone = TimeZone::system();
        let bounds = Bounds::at(now.as_millisecond(), zone.clone(), before.week).unwrap();
        let review =
            exchange::prepare(&inputs, lock.clone(), bounds, u64::MAX, |_| Ok(())).unwrap();
        let mut next = before.clone();
        next.ordered.clear();
        next.thresholds = false;
        next.completion = false;
        for id in ["claude", "codex"] {
            next.connect(id).unwrap();
            let monitor = next.monitor(id).unwrap();
            monitor.paused = true;
            monitor.profile_binding = None;
        }
        let handoff = legacy::handoff(&before, &next).unwrap();
        review
            .commit(
                exchange::Selection {
                    ordered: before.ordered,
                    ..Default::default()
                },
                &handoff,
                || Ok(()),
            )
            .unwrap();
        let stop = |point| {
            if phase == point {
                // No destructor, App::stop, cleanup or journal acknowledgement.
                std::process::exit(41);
            }
        };
        stop("decision");
        let journal = exchange::resume(&lock, |step| {
            stop(match step {
                exchange::Step::Archived => "archived",
                exchange::Step::Installed => "installed",
            });
            Ok(())
        })
        .unwrap();
        let prefs = legacy::finish_switch(lock.root(), &journal.handoff().unwrap()).unwrap();
        stop("preferences");
        let rows =
            crate::offline::selected_rows(lock.root(), &prefs, Profile::Mac, bounds, &zone, vec![])
                .unwrap();
        history::publish(&p.snapshot, Profile::Mac, rows, now).unwrap();
        stop("published");
        unreachable!();
    }
    for phase in [
        "decision",
        "archived",
        "installed",
        "preferences",
        "published",
    ] {
        let parent = tempfile::tempdir().unwrap();
        let name = std::thread::current().name().unwrap().to_owned();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture"])
            .env(PARENT, parent.path())
            .env(PHASE, phase)
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(41), "{phase}: {child:?}");
        let home = fs::read_dir(parent.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let p = paths_at(home, Profile::Mac);
        let mut app = build(p.clone(), Arc::default());
        assert!(!exchange::pending(&app.lock).unwrap());
        assert_eq!(
            active(&p),
            [("claude".into(), 324), ("codex".into(), 1577)],
            "{phase}"
        );
        assert!(app.prefs.monitors.values().all(|m| m.paused));
        assert_eq!(app.transfer.kept.len(), 1);
        let db = p
            .root
            .join(&app.transfer.kept[0].id)
            .join("records/codex.sqlite");
        assert_eq!(
            Store::read_only(&db, Source::Codex)
                .unwrap()
                .event_count()
                .unwrap(),
            1
        );
        pump(&mut app);
        assert_eq!(active(&p), [("claude".into(), 324), ("codex".into(), 1577)]);
        assert!(app.stop());
    }
}

#[test]
fn failed_publication_pauses_and_changed_account_generation_requires_a_new_review() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let original = legacy_history(dir.path(), Profile::Mac);
    let mut app = trial(&p);
    select_original(&mut app, &original);
    let mut edited = app.prefs.clone();
    edited.monitor("codex").unwrap().revision = opaque_id().unwrap();
    edited.save(&p.root).unwrap();
    command(&mut app, "import-apply");
    pump(&mut app);
    assert!(app.banner.contains("changed"));
    assert_eq!(active(&p), [("codex".into(), 1200)]);
    assert!(app.transfer.kept.is_empty() && !exchange::pending(&app.lock).unwrap());
    app.prefs.save(&p.root).unwrap();
    select_original(&mut app, &original);
    app.paths.snapshot = p.root.clone();
    command(&mut app, "import-apply");
    pump(&mut app);
    assert!(app.transfer.interrupted);
    assert!(exchange::pending(&app.lock).unwrap());
    assert_eq!(active(&p), [("codex".into(), 1200)]);
    assert!(app.stop());
    drop(app);
    let mut app = build(p.clone(), Arc::default());
    pump(&mut app);
    assert_eq!(active(&p), [("claude".into(), 324), ("codex".into(), 1577)]);
    assert!(!exchange::pending(&app.lock).unwrap());
    assert!(app.stop());
}
