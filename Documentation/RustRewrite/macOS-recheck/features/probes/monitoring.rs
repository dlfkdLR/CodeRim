#[test]
fn recheck_mac_rebuild_when_collection_off() {
    for id in ["codex", "claude"] {
        let dir = tempfile::tempdir().unwrap();
        let fixture = paths(&dir, Profile::Mac);
        input(&fixture);
        let mut app = build(fixture, Arc::default());
        let visible = |app: &App, name: &str| {
            app.render()
                .rows
                .iter()
                .any(|row| row.action == Some(Action::Command(name.to_string())))
        };
        let rebuild = format!("rebuild/{id}");
        let pause = format!("pause/{id}");
        app.dispatch(Action::Connect(id.into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::SelectProvider(id.into())).unwrap();
        assert!(visible(&app, &pause) && visible(&app, &rebuild));
        app.dispatch(Action::Command(pause.clone())).unwrap();
        pump(&mut app);
        assert!(!app.prefs.collects(id) && !visible(&app, &rebuild));
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        assert!(visible(&app, &rebuild));
        let before = app.banner.clone();
        app.dispatch(Action::Command(rebuild.clone())).unwrap();
        assert!(!app.services[id].local_job.busy());
        assert_eq!(before, app.banner);
        app.dispatch(Action::SelectProvider(id.into())).unwrap();
        app.dispatch(Action::Command(pause)).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        assert!(visible(&app, &rebuild));
        app.dispatch(Action::Command(rebuild)).unwrap();
        assert!(app.services[id].local_job.busy());
        pump(&mut app);
        assert!(app.stop());
    }
}
