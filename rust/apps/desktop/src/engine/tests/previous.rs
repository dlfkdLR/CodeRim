use super::*;
use coderim_runtime::accounts::Account;
use coderim_runtime::legacy_vault::Item;
use providers::Identity;

fn click(app: &mut App, key: &str) {
    let action = Action::Command(key.to_owned());
    let model = app.render();
    assert!(
        model
            .rows
            .iter()
            .chain(model.accounts.iter().flat_map(|a| &a.rows))
            .any(|row| row.action == Some(action.clone())),
        "missing {key} in {:?}",
        app.section
    );
    app.dispatch(action).unwrap();
}

fn install(vault: &Memory, id: &str, data: &str) {
    let (service, key) = Item::for_provider(id).unwrap().address().unwrap();
    vault.store(service, key, data).unwrap();
}

const CODEX: &str = r#"[{"email":"shared@example.invalid","workspaceID":"team-01","id":"7:team-01mock-user","loginData":"c3ludGhldGlj"}]"#;

#[test]
fn review_on_mac_requires_consent_and_works_before_connect_and_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let vault = Arc::new(Memory::default());
    install(&vault, "codex", CODEX);
    let mut app = build(paths.clone(), vault.clone());
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    click(&mut app, "previous/codex");
    assert!(!rendered(&app).contains("shared@example.invalid"));
    click(&mut app, "confirm");
    assert!(rendered(&app).contains("shared@example.invalid"));
    assert!(!rendered(&app).contains("c3ludGhldGlj"));
    click(&mut app, "cancel");
    assert!(!app.prefs.monitors.contains_key("codex"));
    click(&mut app, "previous/codex");
    click(&mut app, "confirm");
    click(&mut app, "confirm");
    assert!(app.prefs.ordered.is_empty());
    assert_eq!(app.prefs.monitors["codex"].accounts.len(), 1);
    assert!(app.stop());
    drop(app);
    let mut app = build(paths, vault.clone());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    assert!(
        app.render()
            .accounts
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .any(|row| row.detail.contains("shared@example.invalid"))
    );
    click(&mut app, "previous/codex");
    click(&mut app, "confirm");
    assert!(app.pending.is_none());
    let key = app.prefs.monitors["codex"].accounts[0].clone();
    click(&mut app, &format!("account-remove/{key}"));
    click(&mut app, "confirm");
    assert!(app.prefs.monitors["codex"].accounts.is_empty());
    assert_eq!(
        vault.previous(Item::Codex).unwrap().as_slice(),
        CODEX.as_bytes()
    );
    assert!(app.stop());
}

#[test]
fn verified_login_directory_replaces_matching_link_without_touching_source() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Memory::default());
    let mut app = build(paths(&dir, Profile::Mac), vault.clone());
    install(&vault, "codex", CODEX);
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    click(&mut app, "previous/codex");
    click(&mut app, "confirm");
    click(&mut app, "confirm");
    app.dispatch(Action::Connect("codex".into())).unwrap();
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    let key = app.prefs.monitors["codex"].accounts[0].clone();
    let saved = Account::load(vault.as_ref(), "codex", &key).unwrap();
    let identity = Identity {
        scope: saved.scope,
        workspace: saved.workspace,
        label: saved.label,
    };
    app.save_profile(
        "codex",
        Account::new(identity, app.paths.codex.clone(), false).unwrap(),
    )
    .unwrap();
    let m = &app.prefs.monitors["codex"];
    assert_eq!(m.accounts.len(), 1);
    assert!(m.selected.is_none());
    assert_ne!(m.accounts[0], key);
    assert!(
        Account::load(vault.as_ref(), "codex", &m.accounts[0])
            .unwrap()
            .previous
            .is_none()
    );
    assert_eq!(
        vault.previous(Item::Codex).unwrap().as_slice(),
        CODEX.as_bytes()
    );
    assert!(app.stop());
}

#[test]
fn windows_never_offers_or_dispatches_the_apple_migration() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Memory::default());
    install(&vault, "codex", CODEX);
    let mut app = build(paths(&dir, Profile::Windows), vault);
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    assert!(!rendered(&app).contains("previous/"));
    app.dispatch(Action::Command("previous/codex".into()))
        .unwrap();
    assert!(app.pending.is_none());
    assert!(app.stop());
}

#[test]
fn provider_review_hides_key_and_never_enables_a_network_request() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Memory::default());
    let mut app = build(paths(&dir, Profile::Mac), vault.clone());
    install(&vault, "ollama", "no-live-credentials");
    app.dispatch(Action::Connect("ollama".into())).unwrap();
    app.dispatch(Action::SelectProvider("ollama".into()))
        .unwrap();
    click(&mut app, "previous/ollama");
    click(&mut app, "confirm");
    assert!(!rendered(&app).contains("no-live-credentials"));
    click(&mut app, "confirm");
    assert!(app.prefs.monitors["ollama"].paused);
    assert_eq!(
        vault.load("ollama", "api_key").unwrap(),
        "no-live-credentials"
    );
    assert!(app.stop());
}
