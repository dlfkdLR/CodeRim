use super::*;
use coderim_runtime::accounts::Account;
use providers::Identity;

fn no_import(app: &mut App, id: &str) {
    let frame = app.render();
    assert!(
        frame
            .rows
            .iter()
            .chain(frame.accounts.iter().flat_map(|p| &p.rows))
            .all(
                |row| !matches!(&row.action, Some(Action::Command(c)) if c.starts_with("previous/"))
            )
    );
    let before = app.prefs.clone();
    command(app, &format!("previous/{id}"));
    assert!(app.pending.is_none());
    assert_eq!(app.prefs, before);
}

#[test]
fn fresh_setup_offers_only_new_connections_and_keeps_history_import_separate() {
    for id in ["codex", "claude", "ollama"] {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(Memory::default());
        let mut app = build(paths(&dir, Profile::Mac), vault.clone());
        app.dispatch(Action::OpenSection(Section::General)).unwrap();
        no_import(&mut app, id);
        assert!(app.services.is_empty() && app.prefs.monitors.is_empty());
        assert!(
            app.render()
                .rows
                .iter()
                .any(|r| r.action == Some(Action::Command("import".into())))
        );
        app.dispatch(Action::SelectProvider(id.into())).unwrap();
        no_import(&mut app, id);
        if matches!(id, "codex" | "claude") {
            app.dispatch(Action::Connect(id.into())).unwrap();
            app.dispatch(Action::OpenAccounts(id.into())).unwrap();
            no_import(&mut app, id);
            let panel = app.render().accounts.unwrap();
            for cmd in ["account-new", "account-save", "account-add"] {
                assert!(
                    panel
                        .rows
                        .iter()
                        .any(|r| r.action == Some(Action::Command(cmd.into())))
                );
            }
            let monitor = &app.prefs.monitors[id];
            assert!(monitor.accounts.is_empty() && monitor.selected.is_none());
        }
        assert!(vault.0.lock().unwrap().is_empty());
        assert!(app.stop());
    }
}

#[test]
fn verified_profile_survives_restart_and_obsolete_references_are_not_login_folders() {
    let dir = tempfile::tempdir().unwrap();
    let path = paths(&dir, Profile::Mac);
    let vault = Arc::new(Memory::default());
    let mut app = build(path.clone(), vault.clone());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    let profile = Account::new(
        Identity {
            label: "new@example.invalid".into(),
            workspace: "example".into(),
            scope: "a".repeat(64),
        },
        path.codex.clone(),
        false,
    )
    .unwrap();
    app.save_profile("codex", profile.clone()).unwrap();
    app.save_profile("codex", profile.clone()).unwrap();
    assert_eq!(app.prefs.monitors["codex"].accounts.len(), 1);
    let key = app.prefs.monitors["codex"].accounts[0].clone();
    assert!(app.stop());
    drop(app);
    let mut reopened = build(path, vault.clone());
    reopened
        .dispatch(Action::OpenAccounts("codex".into()))
        .unwrap();
    assert!(rendered(&reopened).contains("new@example.invalid"));
    no_import(&mut reopened, "codex");
    let mut obsolete = serde_json::to_value(profile).unwrap();
    obsolete["previous"] = serde_json::json!("b".repeat(64));
    vault.store("codex", &key, &obsolete.to_string()).unwrap();
    assert!(matches!(
        Account::load(vault.as_ref(), "codex", &key),
        Err(Failure::Invalid)
    ));
    reopened.open_accounts("codex");
    assert!(!rendered(&reopened).contains("new@example.invalid"));
    reopened.forget_profile("codex", &key).unwrap();
    assert!(vault.0.lock().unwrap().is_empty());
    assert!(reopened.stop());
}
