//! The provider list, notch and account menu all consume the same stored order.
use super::*;

fn connected(paths: Paths, vault: Arc<Memory>) -> App {
    input(&paths);
    let mut app = build(paths, vault);
    for id in ["codex", "claude"] {
        app.dispatch(Action::SelectProvider(id.into())).unwrap();
        app.dispatch(Action::Connect(id.into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Providers))
            .unwrap();
    }
    app
}

fn check_order(app: &App, ids: [&str; 2]) {
    let state = app.render();
    let expected = ids.map(str::to_owned);
    assert_eq!(state.added_providers.as_deref(), Some(&expected[..]));
    assert_eq!(
        state
            .rows
            .iter()
            .filter_map(|row| match &row.action {
                Some(Action::SelectProvider(id)) => Some(id.as_str()),
                _ => None,
            })
            .take(2)
            .collect::<Vec<_>>(),
        ids
    );
    assert_eq!(state.rings.len(), ids.len());
    for (ring, id) in state.rings.iter().zip(ids) {
        assert_eq!(ring.id, id);
        assert_eq!(ring.card.account, Some(Action::OpenAccounts(id.into())));
    }
    let snapshot = contract::read_snapshot(&app.paths.snapshot, Profile::Mac).unwrap();
    assert_eq!(
        snapshot
            .providers
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        ids
    );
}

#[test]
fn mac_ring_refresh_rechecks_provider_and_account_before_starting_a_job() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(paths(&dir, Profile::Mac), Arc::default());
    let busy = |app: &App, id: &str| {
        let s = &app.services[id];
        s.busy() || s.local_job.busy()
    };
    let action = app.render().rings[0].card.refresh.clone().unwrap();
    let scope = app.notch_scope("codex").unwrap();
    for invalid in [
        "ring-refresh/codex".to_owned(),
        format!("ring-refresh/claude/{scope}"),
        format!("ring-refresh/codex/{scope}/extra"),
    ] {
        command(&mut app, &invalid);
        assert!(!busy(&app, "codex") && !busy(&app, "claude"));
    }
    app.prefs.visible = false;
    app.dispatch(action.clone()).unwrap();
    assert!(!busy(&app, "codex"));
    app.prefs.visible = true;
    app.prefs.monitors.get_mut("codex").unwrap().paused = true;
    app.dispatch(action.clone()).unwrap();
    assert!(!busy(&app, "codex"));
    app.prefs.monitors.get_mut("codex").unwrap().paused = false;
    app.dispatch(Action::SetPrivacy(true)).unwrap();
    app.dispatch(Action::SetPrivacy(false)).unwrap();
    pump(&mut app);
    app.dispatch(action).unwrap();
    assert!(!busy(&app, "codex"));
    let fresh = app.render().rings[0].card.refresh.clone().unwrap();
    app.dispatch(fresh).unwrap();
    assert!(busy(&app, "codex") && !busy(&app, "claude"));
    pump(&mut app);
    assert!(app.stop());
}

#[test]
fn mac_provider_reorder_restores_list_notch_and_account_actions_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let vault = Arc::default();
    let mut app = connected(paths.clone(), Arc::clone(&vault));
    check_order(&app, ["codex", "claude"]);
    // Moving the first down and moving the second up reach the same result.
    for (key, ids) in [
        ("reorder/codex/claude", ["claude", "codex"]),
        ("reorder/codex/claude", ["codex", "claude"]),
        ("reorder/claude/codex", ["claude", "codex"]),
    ] {
        command(&mut app, key);
        check_order(&app, ids);
    }
    assert!(app.stop());
    drop(app);
    let mut app = build(paths, vault);
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Providers))
        .unwrap();
    check_order(&app, ["claude", "codex"]);
    assert!(app.stop());
}

#[test]
fn mac_provider_diagnostics_share_scan_export_and_privacy_with_common_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(paths(&dir, Profile::Mac), Arc::default());
    // Model an inaccessible source alongside the log read by the worker.
    let stats = app.stats.get_mut("codex").unwrap();
    assert!(stats.scanned && stats.files == 1 && stats.events > 0);
    stats.unavailable = 2;
    stats.size_bytes = 1_572_864;
    for private in [false, true] {
        app.dispatch(Action::SetPrivacy(private)).unwrap();
        pump(&mut app);
        for id in ["codex", "claude"] {
            app.dispatch(Action::SelectProvider(id.into())).unwrap();
            let shortcut = app
                .render()
                .rows
                .into_iter()
                .find(|row| row.title == "Device diagnostics")
                .unwrap();
            app.dispatch(shortcut.action.unwrap()).unwrap();
            let via_provider = app.render();
            assert_eq!(via_provider.section, Section::Diagnostics);
            let rows = via_provider.rows;
            let summary = rows.iter().find(|r| r.title == id).unwrap();
            assert_eq!(summary.detail, shortcut.detail);
            if id == "codex" {
                assert!(summary.detail.starts_with("1 file at last scan"));
                assert!(summary.detail.ends_with("1.5 MiB"));
                assert!(
                    rows.iter()
                        .any(|r| r.title == "Unreadable sources" && r.detail.starts_with("2 · "))
                );
                for name in ["First · latest", "Source checked", "CLI snapshot exported"] {
                    assert!(
                        rows.iter().any(|r| r.title == name
                            && !r.detail.is_empty()
                            && !r.detail.contains('—')),
                        "{name}"
                    );
                }
            }
            assert_eq!(rows.iter().any(|r| r.title == "Log source"), !private);
            app.dispatch(Action::OpenSection(Section::Providers))
                .unwrap();
            app.dispatch(Action::OpenSection(Section::Diagnostics))
                .unwrap();
            assert_eq!(app.render().rows, rows);
        }
    }
    assert!(app.stop());
}
