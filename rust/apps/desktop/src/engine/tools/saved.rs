//! Synthetic CLI handoff. No Terminal, Keychain, real login or service access.
use super::*;
use crate::engine::tests::{Memory, paths, probe_fixture};
use coderim_runtime::activity::{Phase, Session};

fn identity(req: &providers::Request) -> std::result::Result<providers::Identity, Failure> {
    let mut value = probe_fixture(req)?;
    value.workspace = value.label;
    value.label = "Same name".into();
    Ok(value)
}

fn fixture(
    dir: &tempfile::TempDir,
    id: &'static str,
    selected: bool,
) -> (App, Arc<Memory>, String) {
    let paths = paths(dir, Profile::Mac);
    fs::create_dir(&paths.root).unwrap();
    let (mut prefs, _) = Settings::load_for(&paths.root, Profile::Mac).unwrap();
    prefs.ko = false;
    prefs.connect(id).unwrap();
    let monitor = prefs.monitor(id).unwrap();
    monitor.account_history = id == "codex";
    monitor.muted = true;
    let vault = Arc::new(Memory::default());
    let mut save = |name: &str| {
        let folder = paths.home.join(name);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("identity.mock"), name).unwrap();
        let request = providers::Request::new(id, Profile::Mac, &paths.root);
        coderim_runtime::accounts::identify(request, folder, false, identity)
            .unwrap()
            .save(vault.as_ref(), id, monitor)
            .unwrap()
    };
    let current = save("a-current");
    let target = save("b-target");
    monitor.selected = selected.then_some(current);
    prefs.save(&paths.root).unwrap();
    let mut app = App::open(paths, mpsc::channel().0, Some(vault.clone()), |_| {
        panic!("A new terminal must not trigger provider refresh")
    })
    .unwrap();
    app.resolve_profile(id);
    app.stats.insert(id.into(), Statistics::default());
    app.activity.current.sessions.push(Session {
        provider: id,
        phase: Phase::Running,
        key: "existing".into(),
        ..Session::default()
    });
    app.publish().unwrap();
    app.dispatch(Action::OpenAccounts(id.into())).unwrap();
    (app, vault, target)
}

fn review(app: &mut App, key: &str) {
    let action = Action::Command(format!("account-launch/{key}"));
    if !app
        .render()
        .accounts
        .unwrap()
        .rows
        .iter()
        .any(|r| r.action.as_ref() == Some(&action))
    {
        app.dispatch(Action::Command(format!("account-more/{key}")))
            .unwrap();
    }
    let panel = app.render().accounts.unwrap();
    assert!(
        panel
            .rows
            .iter()
            .any(|r| r.action.as_ref() == Some(&action))
    );
    app.dispatch(action).unwrap();
    let panel = app.render().accounts.unwrap();
    assert!(panel.reviewing);
    let current = if app.prefs.monitors[&panel.provider].selected.is_some() {
        "Same name · a-current"
    } else {
        "Default login"
    };
    assert!(panel.rows.iter().any(|r| r.detail == current));
    assert!(panel.rows.iter().any(|r| r.title == "Active sessions"));
    assert!(
        panel
            .rows
            .iter()
            .any(|r| r.detail == "Same name · b-target")
    );
    assert!(
        panel
            .rows
            .iter()
            .any(|r| r.action == Some(Action::Command("confirm".into())))
    );
}

#[test]
fn new_cli_uses_the_reviewed_workspace_without_switching_monitoring_or_existing_tasks() {
    for id in ["codex", "claude"] {
        for selected in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (mut app, vault, key) = fixture(&dir, id, selected);
            let before = app.prefs.clone();
            let roots = app.profile_roots.clone();
            let tasks = app.activity.current.sessions.clone();
            assert_eq!(tasks.len(), 1);
            let published = fs::read(&app.paths.snapshot).unwrap();
            let widgets = app.widget_revision;
            let alerts = serde_json::to_vec(&app.alerts).unwrap();

            review(&mut app, &key);
            app.dispatch(Action::Command("cancel".into())).unwrap();
            assert!(app.pending.is_none());
            assert!(!permitted(&app.paths, id).unwrap().exists());
            assert!(!app.launch_job.busy());

            review(&mut app, &key);
            let Some(Pending::OpenTool(launch)) = app.pending.take() else {
                panic!("Missing launch confirmation");
            };
            app.launch_with(launch, move |paths, id| {
                let payload = fs::read_to_string(permitted(paths, id)?)?;
                assert!(!payload.contains("Same name") && !payload.contains("b-target"));
                let grant = consume(paths, id, Timestamp::now().as_second())?;
                assert_eq!(grant.permit.key, key);
                assert_ne!(grant.prefs.monitors[id].selected.as_ref(), Some(&key));
                let command = prepared(paths, id, &grant, vault.as_ref(), identity, |_| {
                    Ok(std::env::current_exe()?)
                })?;
                let env = if id == "codex" {
                    "CODEX_HOME"
                } else {
                    "CLAUDE_CONFIG_DIR"
                };
                assert!(
                    command.get_envs().any(
                        |(k, v)| k == env && v == Some(paths.home.join("b-target").as_os_str())
                    )
                );
                Ok(())
            })
            .unwrap();
            let result = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(matches!(result, Completed::OpenedTool(_, _, _, true)));
            app.complete(result).unwrap();
            assert!(!app.launch_job.busy());
            assert_eq!(app.prefs, before);
            assert_eq!(Settings::existing(&app.paths.root).unwrap(), before);
            assert_eq!(app.profile_roots, roots);
            assert_eq!(app.activity.current.sessions, tasks);
            assert_eq!(app.services[id].account_consent, id == "codex");
            assert_eq!(fs::read(&app.paths.snapshot).unwrap(), published);
            assert_eq!(app.widget_revision, widgets);
            assert_eq!(serde_json::to_vec(&app.alerts).unwrap(), alerts);
            assert!(app.stop());
        }
    }
}

#[test]
fn changed_removed_or_replaced_cli_target_never_falls_back_to_the_monitored_profile() {
    for id in ["codex", "claude"] {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, vault, key) = fixture(&dir, id, true);
        let before = app.prefs.clone();
        review(&mut app, &key);
        let Some(Pending::OpenTool(launch)) = app.pending.take() else {
            panic!("Missing launch confirmation");
        };
        let paths = &app.paths;
        let mut windows = paths.clone();
        windows.profile = Profile::Windows;
        assert!(authorize(&windows, &before, &launch, 1).is_err());

        authorize(paths, &before, &launch, 2).unwrap();
        let mut removed = before.clone();
        Account::forget_reference(removed.monitor(id).unwrap(), &key).unwrap();
        removed.save(&paths.root).unwrap();
        assert!(consume(paths, id, 3).is_err());
        before.save(&paths.root).unwrap();

        authorize(paths, &before, &launch, 4).unwrap();
        let grant = consume(paths, id, 5).unwrap();
        let prepare = || {
            prepared(paths, id, &grant, vault.as_ref(), identity, |_| {
                Ok(std::env::current_exe()?)
            })
        };
        fs::write(paths.home.join("b-target/identity.mock"), "b-new-workspace").unwrap();
        assert!(prepare().is_err());

        let selected = before.monitors[id].selected.as_deref().unwrap();
        vault
            .store(id, &key, &vault.load(id, selected).unwrap())
            .unwrap();
        assert!(prepare().is_err());
        assert!(
            app.launch_with(launch, |_, _| panic!("Changed profile must not launch"))
                .is_err()
        );
        assert!(!app.launch_job.busy());
        assert!(app.stop());
    }
}
