#[test]
fn recheck_mac_dashboard_session() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    conversation_logs(&fixture);
    let mut app = build(fixture, Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    pump(&mut app);
    for verb in ["expand", "pick"] {
        let a = Action::Command(format!("usage/{verb}/session/0/{}", app.usage.generation));
        assert!(app.render().usage.unwrap().contains(&a));
        app.dispatch(a).unwrap();
        pump(&mut app);
    }
    let visible_rows = |app: &App| {
        app.render()
            .usage
            .unwrap()
            .sections
            .into_iter()
            .flat_map(|s| s.content)
            .filter_map(|item| match item {
                coderim_presentation::usage::Item::Row(r) => {
                    Some(format!("{} {}", r.title, r.detail))
                }
                _ => None,
            })
            .collect::<Vec<String>>()
            .join("\n")
    };
    let dashboard = visible_rows(&app);
    assert!(dashboard.contains("Extra High · 1 / 1 · 100.0%"));
    assert!(dashboard.contains("Fast · 1 / 1 · 100.0%"));
    assert!(!dashboard.contains("private-turn"));
    app.dispatch(Action::SetPrivacy(true)).unwrap();
    pump(&mut app);
    let hidden = visible_rows(&app);
    assert!(!hidden.contains("Extra High ·"));
    assert!(!hidden.contains("Fast ·"));
    assert!(app.stop());
}
