#[test]
fn recheck_macos_provider_cards() {
    let output = PathBuf::from(std::env::var_os("FEATURE_EVIDENCE").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let paths = seed(dir.path().join("probe"), Profile::Mac).unwrap();
    let snapshot =
        contract::read_snapshot(&output.join("fixtures/macos.json"), Profile::Mac).unwrap();
    contract::write_snapshot(
        &paths.root.join("projections.json"),
        &snapshot,
        Profile::Mac,
    )
    .unwrap();
    let (wake, _) = mpsc::channel();
    let mut app = App::open(paths.clone(), wake, Some(Arc::new(Empty)), reading).unwrap();
    app.effect = None;
    app.prefs.cadence = Cadence::Manual;
    app.prefs.ko = true;
    app.prefs.save(&app.paths.root).unwrap();
    app.start();
    let mut evidence = Vec::new();
    for d in contract::catalog() {
        let id = &d.id;
        let click = |app: &mut App, action: Action| {
            let available = app
                .render()
                .rows
                .iter()
                .any(|r| r.action.as_ref() == Some(&action));
            assert!(available, "{id} {action:?}");
            app.dispatch(action).unwrap();
            settle(app).unwrap();
        };
        app.dispatch(Action::OpenSection(Section::Providers))
            .unwrap();
        click(&mut app, Action::SelectProvider(id.clone()));
        click(&mut app, Action::Connect(id.clone()));
        if d.paid {
            click(&mut app, Action::Command("paid".into()));
            click(&mut app, Action::Command("confirm".into()));
        }
        let frame = app.render();
        let ring = frame.rings.iter().find(|r| r.id == *id).unwrap();
        let data = app.snapshot(Timestamp::now());
        let item = data.providers.iter().find(|p| p.id == *id).unwrap();
        assert!(!item.limits.windows.is_empty(), "{id}");
        assert_eq!(item.limits.windows.len(), ring.card.limits.len(), "{id}");
        let mut rows = frame.rows.iter();
        let mut readings = Vec::new();
        for (w, c) in item.limits.windows.iter().zip(&ring.card.limits) {
            assert_eq!(w.id, c.id);
            let title = w
                .group
                .as_ref()
                .map_or_else(|| w.name.clone(), |g| format!("{g} · {}", w.name));
            let row = rows
                .find(|r| r.action.is_none() && r.title == title)
                .unwrap();
            assert!(!c.reading.is_empty() && c.reading != "—", "{id} {title}");
            assert!(row.detail.starts_with(&c.reading), "{id} {title}");
            readings.push(json!({
                "id": c.id, "title": title, "reading": c.reading,
                "pct": c.used_percent, "unit": w.unit, "reset": c.reset.is_some()
            }));
        }
        app.prefs.show_extra = false;
        let reduced = app.render();
        app.prefs.show_extra = true;
        app.prefs.remaining = true;
        let remaining = app.render();
        app.prefs.remaining = false;
        app.prefs.privacy = true;
        let shared = app.render();
        app.prefs.privacy = false;
        let hidden = &shared.rings[0].card;
        assert!(hidden.account.is_none() && hidden.plan.is_none());
        assert_eq!(hidden.limits.len(), readings.len());
        assert_eq!(remaining.rings[0].card.limits.len(), readings.len());
        for (index, ((entry, original), masked)) in readings
            .iter_mut()
            .zip(&ring.card.limits)
            .zip(&hidden.limits)
            .enumerate()
        {
            assert_eq!(format!("limit-{index}"), masked.id);
            let other = &remaining.rings[0].card.limits[index];
            assert_eq!(original.id, other.id);
            assert_eq!(original.used_percent, other.used_percent);
            entry["remaining_reading"] = json!(other.reading);
            entry["hidden"] = json!(masked.reading == "—");
            entry["essential"] = json!(
                reduced.rings[0]
                    .card
                    .limits
                    .iter()
                    .any(|w| w.id == original.id)
            );
        }
        evidence.push(json!({
            "id": id, "state": ring.state, "label": ring.label, "summary": ring.detail,
            "headline": item.headline(Profile::Mac).map(|w| w.name.clone()),
            "readings": readings, "extra_off": reduced.rings[0].card.limits.len(),
            "privacy_dashes": hidden.limits.iter().filter(|l| l.reading=="—").count(),
            "account": ring.card.account.is_some(), "refresh": ring.card.refresh.is_some()
        }));
        click(&mut app, Action::Disconnect(id.clone()));
    }
    assert_eq!(evidence.len(), 70);
    assert!(app.stop());
    fs::write(
        output.join("card-probe.json"),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    )
    .unwrap();
}

#[test]
fn recheck_mac_companion_for_cli() {
    let output = PathBuf::from(std::env::var_os("FEATURE_EVIDENCE").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let paths = seed(dir.path().join("cli"), Profile::Mac).unwrap();
    let (wake, _) = mpsc::channel();
    let mut app = App::open(paths.clone(), wake, Some(Arc::new(Empty)), reading).unwrap();
    app.effect = None;
    app.prefs.cadence = Cadence::Manual;
    app.prefs.save(&app.paths.root).unwrap();
    app.start();
    for id in ["codex", "claude"] {
        app.dispatch(Action::Connect(id.into())).unwrap();
        settle(&mut app).unwrap();
    }
    let snap = contract::read_snapshot(&paths.snapshot, Profile::Mac).unwrap();
    assert_eq!(snap.providers.len(), 70);
    assert_eq!(snap.providers.iter().filter(|p| p.enabled).count(), 2);
    assert_eq!(app.snapshot(Timestamp::now()).providers.len(), 2);
    fs::copy(&paths.snapshot, output.join("app-v1.json")).unwrap();
    assert!(app.stop());
}
