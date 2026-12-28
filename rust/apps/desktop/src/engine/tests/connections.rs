use super::*;
mod mac_list;

pub(super) fn sample_input(id: &str, field: &str) -> String {
    match (id, field) {
        (_, "quota_file" | "cost_file") => {
            return std::env::temp_dir()
                .join("sample-private-value.json")
                .to_string_lossy()
                .into_owned();
        }
        ("windsurf", "token") => {
            let rows: Vec<serde_json::Value> = serde_json::from_str(include_str!(
                "../../../../../crates/providers/tests/fixtures/editors.json"
            ))
            .unwrap();
            return rows.iter().find(|v| v["id"] == id).unwrap()["config"][field]
                .as_str()
                .unwrap()
                .replace("{marker}", "sample-private-value");
        }
        ("azureopenai", "endpoint") => "https://sample-private-value.openai.azure.com",
        ("wayfinder", "endpoint") => "http://localhost:1234",
        (_, "endpoint") => "https://sample-private-value.invalid/v1",
        ("doubao", "region") => "cn-beijing",
        ("bedrock" | "kiro" | "vertexai", "region") => "us-east-1",
        ("minimax", "region") => "global",
        (_, "region") => "intl",
        ("kiro", "profile_arn") => {
            "arn:aws:codewhisperer:us-east-1:123:profile/sample-private-value"
        }
        _ => "sample-private-value",
    }
    .into()
}

fn enter(app: &mut App, field: &str, value: &str) {
    command(app, &format!("set/{field}"));
    let request = app.render().request.unwrap();
    app.dispatch(Action::Reply(
        request.serial,
        Reply::Text(value.to_string()),
    ))
    .unwrap();
}

#[test]
fn mac_privacy_explains_unavailable_file_pickers_and_restores_them() {
    for ko in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = build(paths(&dir, Profile::Mac), Arc::default());
        app.prefs.ko = ko;
        app.prefs.save(&app.paths.root).unwrap();
        for (id, field) in [
            ("codex", "codex_path"),
            ("deepseek", "quota_file"),
            ("deepseek", "cost_file"),
        ] {
            app.dispatch(Action::SelectProvider(id.into())).unwrap();
            if field == "quota_file" {
                enter(&mut app, field, &sample_input(id, field));
            }
            let label = app.field_name(id, field);
            let action = Action::Command(format!("set/{field}"));
            app.dispatch(Action::SetPrivacy(true)).unwrap();
            let state = app.render();
            let row = state.rows.iter().find(|r| r.title == label).unwrap();
            assert!(row.action.is_none());
            assert!(row.detail.contains(if ko {
                "화면 공유 모드"
            } else {
                "screen sharing mode"
            }));
            assert!(
                !state
                    .rows
                    .iter()
                    .any(|r| r.action.as_ref() == Some(&action))
            );
            if field == "quota_file" {
                assert!(
                    state
                        .rows
                        .iter()
                        .any(|r| r.action == Some(Action::Command("erase/quota_file".into())))
                );
            }
            assert!(!rendered(&app).contains("sample-private-value"));
            app.dispatch(Action::SetPrivacy(false)).unwrap();
            assert!(
                app.render()
                    .rows
                    .iter()
                    .any(|r| r.action.as_ref() == Some(&action))
            );
            app.dispatch(action).unwrap();
            let request = app.render().request.unwrap();
            assert!(matches!(request.effect, Effect::ChoosePath { .. }));
            app.dispatch(Action::Reply(request.serial, Reply::Cancel))
                .unwrap();
        }
        assert!(app.stop());
    }
}

#[test]
fn every_route_change_discards_only_the_previous_credentials() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::<Memory>::default();
        let mut app = build(paths(&dir, profile), vault.clone());
        for desc in contract::catalog().iter().filter(|r| {
            r.fields
                .iter()
                .any(|k| providers::connection::destination(&r.id, k))
        }) {
            let id = desc.id.as_str();
            app.dispatch(Action::SelectProvider(id.into())).unwrap();
            let fields: Vec<_> = app
                .render()
                .rows
                .iter()
                .filter_map(|row| {
                    if let Some(Action::Command(k)) = &row.action {
                        return k.strip_prefix("set/").map(String::from);
                    }
                    None
                })
                .collect();
            assert!(providers::connection::destination(id, &fields[0]), "{id}");
            for key in &fields {
                enter(&mut app, key, &sample_input(id, key));
            }
            let route = &fields[0];
            let replacement = match (id, route.as_str()) {
                ("azureopenai", _) => "https://new.openai.azure.com",
                (_, "endpoint") => "https://new.invalid",
                ("doubao", _) => "cn-shanghai",
                ("bedrock" | "kiro", _) => "eu-central-1",
                _ => "cn",
            };
            let original = app.prefs.clone();
            let old = vault.config(id, &original.monitors[id]).unwrap();
            command(&mut app, &format!("set/{route}"));
            let request = app.render().request.unwrap();
            assert!(
                matches!(request.effect, Effect::Input {detail, ..} if detail.contains("saved keys"))
            );
            app.dispatch(Action::Reply(request.serial, Reply::Cancel))
                .unwrap();
            assert_eq!(app.prefs, original);
            enter(&mut app, route, "not valid");
            assert_eq!(app.prefs, original);
            assert_eq!(vault.config(id, &original.monitors[id]).unwrap(), old);
            enter(&mut app, route, replacement);
            let saved = vault.config(id, &app.prefs.monitors[id]).unwrap();
            assert_eq!(saved[route], replacement, "{id}");
            assert!(app.banner.contains("Old keys removed"), "{id}");
            for key in old.keys().filter(|k| *k != route) {
                if matches!(
                    key.as_str(),
                    "project_id"
                        | "organization_id"
                        | "budget"
                        | "deployment"
                        | "api_version"
                        | "profile_arn"
                ) {
                    assert_eq!(saved.get(key), old.get(key), "{id} {key}");
                } else {
                    assert!(!saved.contains_key(key), "{id} {key}");
                    assert_eq!(vault.load(id, key), Err(VaultError::Missing), "{id} {key}");
                }
            }
            assert!(!rendered(&app).contains("sample-private-value"));
        }
        assert!(app.stop());
    }
}

#[test]
fn switching_moonshot_regions_never_refreshes_with_the_previous_key() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    fn check(req: &providers::Request) -> std::result::Result<Provider, Failure> {
        let country = req
            .config
            .get("region")
            .map(String::as_str)
            .unwrap_or("intl");
        let expected = if matches!(country, "cn" | "china") {
            "second-key"
        } else {
            "first-key"
        };
        assert_eq!(
            req.config.get("api_key").map(String::as_str),
            Some(expected)
        );
        COUNT.fetch_add(1, Ordering::SeqCst);
        sample(req)
    }
    let id = "moonshot";
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::<Memory>::default();
        let mut app = build(paths(&dir, profile), vault.clone());
        app.fetch = check;
        app.dispatch(Action::SelectProvider(id.into())).unwrap();
        enter(&mut app, "api_key", "first-key");
        app.dispatch(Action::Connect(id.into())).unwrap();
        pump(&mut app);
        enter(&mut app, "region", "international");
        pump(&mut app);
        let before = COUNT.load(Ordering::SeqCst);
        assert!(before >= 2);
        enter(&mut app, "region", "cn");
        pump(&mut app);
        assert_eq!(COUNT.load(Ordering::SeqCst), before);
        assert!(app.services[id].provider.limits.windows.is_empty());
        assert_eq!(vault.load(id, "api_key"), Err(VaultError::Missing));
        enter(&mut app, "api_key", "second-key");
        pump(&mut app);
        assert_eq!(COUNT.load(Ordering::SeqCst), before + 1);
        command(&mut app, "erase/region");
        assert!(rendered(&app).contains("also removes"));
        command(&mut app, "confirm");
        pump(&mut app);
        assert_eq!(COUNT.load(Ordering::SeqCst), before + 1);
        assert_eq!(vault.load(id, "api_key"), Err(VaultError::Missing));
        assert_eq!(vault.load(id, "region"), Err(VaultError::Missing));
        assert!(app.stop());
    }
}

#[test]
fn windsurf_rejects_an_incomplete_account_before_storage() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::<Memory>::default();
        let mut app = build(paths(&dir, profile), vault.clone());
        app.dispatch(Action::SelectProvider("windsurf".into()))
            .unwrap();
        let good = sample_input("windsurf", "token");
        enter(&mut app, "token", &good);
        for raw in [
            "sample-private-value",
            r#"{"sessionToken":"sample-private-value"}"#,
        ] {
            enter(&mut app, "token", raw);
            assert_eq!(vault.load("windsurf", "token").unwrap(), good);
            assert!(app.banner.contains("Nothing was changed"));
            assert!(rendered(&app).contains("Windsurf account JSON"));
            assert!(!rendered(&app).contains("sample-private-value"));
        }
        assert!(app.stop());
    }
}

/// Model a credential manager that completed a write but failed to return
/// confirmation. Record only field names, never the private input.
struct FailingVault {
    memory: Arc<Memory>,
    fail_once: Mutex<Option<String>>,
    changed: Mutex<Vec<String>>,
}
impl FailingVault {
    fn after_write(&self, key: &str) -> std::result::Result<(), VaultError> {
        self.changed.lock().unwrap().push(key.to_string());
        let mut fail = self.fail_once.lock().unwrap();
        if fail.as_deref() == Some(key) {
            *fail = None;
            return Err(VaultError::Unavailable);
        }
        Ok(())
    }
}
impl Vault for FailingVault {
    fn load(&self, id: &str, key: &str) -> std::result::Result<String, VaultError> {
        self.memory.load(id, key)
    }
    fn store(&self, id: &str, key: &str, value: &str) -> std::result::Result<(), VaultError> {
        self.memory.store(id, key, value)?;
        self.after_write(key)
    }
    fn remove(&self, id: &str, key: &str) -> std::result::Result<(), VaultError> {
        self.memory.remove(id, key)?;
        self.after_write(key)
    }
}

#[test]
fn any_failed_route_write_restores_the_old_destination_before_its_keys() {
    let id = "openrouter";
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let memory = Arc::<Memory>::default();
        let mut app = build(paths(&dir, profile), memory.clone());
        app.dispatch(Action::SelectProvider(id.into())).unwrap();
        enter(&mut app, "endpoint", "https://original.invalid/api");
        enter(&mut app, "api_key", "sample-private-value");
        enter(&mut app, "management_key", "sample-private-value-2");
        app.dispatch(Action::Connect(id.into())).unwrap();
        pump(&mut app);
        let original = app.prefs.clone();
        let reading = app.services[id].provider.clone();
        let old = memory.config(id, &original.monitors[id]).unwrap();
        for (key, order) in [
            ("api_key", vec!["api_key", "api_key"]),
            (
                "management_key",
                vec!["api_key", "management_key", "management_key", "api_key"],
            ),
            (
                "endpoint",
                vec![
                    "api_key",
                    "management_key",
                    "endpoint",
                    "endpoint",
                    "management_key",
                    "api_key",
                ],
            ),
        ] {
            let broken = Arc::new(FailingVault {
                memory: memory.clone(),
                fail_once: Mutex::new(Some(key.to_owned())),
                changed: Mutex::default(),
            });
            app.vault = broken.clone();
            assert!(
                app.update_field(id, "endpoint", Some("https://new.invalid/api"))
                    .is_err()
            );
            assert_eq!(*broken.changed.lock().unwrap(), order);
            assert_eq!(app.prefs, original);
            assert_eq!(Settings::existing(&app.paths.root).unwrap(), original);
            assert_eq!(memory.config(id, &original.monitors[id]).unwrap(), old);
            assert_eq!(app.services[id].provider, reading);
        }
        assert!(app.stop());
    }
}

#[test]
fn grouped_form_is_atomic_and_private_across_cancel_destination_and_store_errors() {
    let dir = tempfile::tempdir().unwrap();
    let memory = Arc::<Memory>::default();
    let mut app = build(paths(&dir, Profile::Mac), memory.clone());
    let id = "openrouter";
    app.dispatch(Action::SelectProvider(id.into())).unwrap();
    let original = vec![
        "mock-first".into(),
        "mock-second".into(),
        "https://original.invalid/api".into(),
    ];
    let changed = vec![
        "mock-third".into(),
        "mock-fourth".into(),
        "https://second.invalid/api".into(),
    ];
    command(&mut app, "edit-connection");
    let req = app.render().request.unwrap();
    assert!(
        matches!(req.effect,Effect::Connection{fields,..} if fields.len()==3 && fields.iter().all(|(_,secret,_)|*secret))
    );
    app.dispatch(Action::Reply(req.serial, Reply::Fields(original)))
        .unwrap();
    assert!(!rendered(&app).contains("mock-"));
    assert!(!format!("{:?}", Reply::Fields(changed.clone())).contains("mock-"));
    let prefs = app.prefs.clone();
    let values = memory.config(id, &prefs.monitors[id]).unwrap();
    let mut invalid = changed.clone();
    invalid[2] = "file:///tmp/invalid".into();
    assert!(app.save_connection(id, &invalid).is_err());
    assert_eq!(memory.config(id, &prefs.monitors[id]).unwrap(), values);
    for key in ["endpoint", "api_key", "management_key"] {
        app.vault = Arc::new(FailingVault {
            memory: memory.clone(),
            fail_once: Mutex::new(Some(key.into())),
            changed: Mutex::default(),
        });
        assert!(app.save_connection(id, &changed).is_err());
        assert_eq!(app.prefs, prefs);
        assert!(prefs.matches_saved(&app.paths.root).unwrap());
        assert_eq!(memory.config(id, &prefs.monitors[id]).unwrap(), values);
    }
    app.vault = memory.clone();
    command(&mut app, "edit-connection");
    let req = app.render().request.unwrap();
    app.dispatch(Action::SetPrivacy(true)).unwrap();
    app.dispatch(Action::Reply(req.serial, Reply::Fields(changed.clone())))
        .unwrap();
    assert_eq!(memory.config(id, &prefs.monitors[id]).unwrap(), values);
    app.dispatch(Action::SetPrivacy(false)).unwrap();
    app.save_connection(id, &changed).unwrap();
    assert_eq!(memory.load(id, "api_key").unwrap(), "mock-third");
    assert_eq!(
        memory.load(id, "endpoint").unwrap(),
        "https://second.invalid/api"
    );
    app.save_connection(
        id,
        &[
            String::new(),
            String::new(),
            "https://third.invalid/".into(),
        ],
    )
    .unwrap();
    assert!(memory.load(id, "api_key").is_err());
    assert!(memory.load(id, "management_key").is_err());
    assert!(app.stop());
}
