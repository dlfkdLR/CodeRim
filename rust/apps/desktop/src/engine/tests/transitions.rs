//! Exercise storage and event ordering faults with isolated data only.
use super::*;

#[test]
fn failed_publication_preserves_token_and_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Memory::default());
    let mut app = build(paths(&dir, Profile::Mac), vault.clone());
    app.dispatch(Action::Connect("copilot".into())).unwrap();
    pump(&mut app);
    save_input(&mut app, "token", "old");
    pump(&mut app);
    save_input(&mut app, "oauth_client_id", "fixture");
    pump(&mut app);
    let old_settings = app.prefs.clone();
    let ticket = show_device_code(&mut app);
    let serial = app.render().request.unwrap().serial;
    app.dispatch(Action::Reply(serial, Reply::Success)).unwrap();
    app.paths.snapshot = app.paths.root.clone();
    assert!(
        app.complete(Completed::SignIn(signin::Update::Finished(
            ticket,
            Ok("new".into())
        )))
        .is_err()
    );
    assert_eq!(vault.load("copilot", "token").unwrap(), "old");
    assert_eq!(Settings::load(&app.paths.root).unwrap().0, old_settings);
    assert_eq!(app.prefs, old_settings);
    assert!(app.stop());
}
#[test]
fn late_input_after_navigation_is_discarded() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Memory::default());
    let mut app = build(paths(&dir, Profile::Mac), vault.clone());
    app.dispatch(Action::SelectProvider("copilot".into()))
        .unwrap();
    command(&mut app, "set/token");
    let serial = app.render().request.unwrap().serial;
    app.dispatch(Action::SelectProvider("gemini".into()))
        .unwrap();
    app.dispatch(Action::Reply(serial, Reply::Text("late".into())))
        .unwrap();
    assert_eq!(vault.load("copilot", "token"), Err(VaultError::Missing));
    assert!(app.stop());
}
#[test]
fn history_cannot_overwrite_external_preferences() {
    use coderim_runtime::refresh::AccountHistory;
    let dir = tempfile::tempdir().unwrap();
    let mut app = build(paths(&dir, Profile::Mac), Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    command(&mut app, "history-consent");
    let ticket = app.services.get_mut("codex").unwrap().account_job.begin();
    let mut external = app.prefs.clone();
    external.ko = !external.ko;
    external.save(&app.paths.root).unwrap();
    let data = AccountHistory {
        daily: Vec::new(),
        measured: Timestamp::now(),
        as_of: "2026-01-15".parse().unwrap(),
        today: 1,
        week: 2,
        month: 3,
        all: 4,
    };
    app.complete(Completed::History(ticket, Ok((data, "a".repeat(64)))))
        .unwrap();
    assert_eq!(Settings::load(&app.paths.root).unwrap().0, external);
    assert!(app.stop());
}
#[test]
fn cancelling_during_verification_keeps_limits() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    input(&p);
    let mut app = build(p, Arc::default());
    app.probe = probe_fixture;
    let second = dir.path().join("second");
    std::fs::create_dir(&second).unwrap();
    std::fs::write(second.join("identity.mock"), "b-profile").unwrap();
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    command(&mut app, "accounts");
    command(&mut app, "account-add");
    let serial = app.render().request.unwrap().serial;
    app.dispatch(Action::Reply(
        serial,
        Reply::Text(second.display().to_string()),
    ))
    .unwrap();
    pump(&mut app);
    let action = format!("account-switch/{}", app.prefs.monitors["codex"].accounts[0]);
    command(&mut app, &action);
    pump(&mut app);
    assert!(!app.services["codex"].provider.limits.windows.is_empty());
    command(&mut app, "account-confirm");
    command(&mut app, "account-cancel");
    pump(&mut app);
    assert!(!app.services["codex"].provider.limits.windows.is_empty());
    assert!(!app.services["codex"].busy());
    assert_eq!(app.prefs.cadence, Cadence::Manual);
    assert!(app.prefs.monitors["codex"].selected.is_none());
    assert!(app.stop());
}

#[test]
fn failed_preferences_write_preserves_reference_and_value() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Memory::default());
    let mut app = build(paths(&dir, Profile::Mac), vault.clone());
    app.dispatch(Action::SelectProvider("copilot".into()))
        .unwrap();
    save_input(&mut app, "token", "previous");
    command(&mut app, "erase/token");
    let pref = app.paths.root.join("preferences.json");
    let backup = app.paths.root.join("fixture-original");
    fs::rename(&pref, &backup).unwrap();
    fs::create_dir(&pref).unwrap();
    assert!(app.dispatch(Action::Command("confirm".into())).is_err());
    fs::remove_dir(&pref).unwrap();
    fs::rename(&backup, &pref).unwrap();
    assert!(
        Settings::load(&app.paths.root).unwrap().0.monitors["copilot"]
            .fields
            .contains("token")
    );
    assert!(app.prefs.monitors["copilot"].fields.contains("token"));
    assert_eq!(vault.load("copilot", "token").unwrap(), "previous");
    assert!(app.stop());
}

#[test]
fn failed_request_rechecks_changed_identity() {
    use coderim_runtime::accounts::{Account, checked_fetch};
    let dir = tempfile::tempdir().unwrap();
    let vault = Memory::default();
    let mut prefs = Settings::default();
    let monitor = prefs.monitor("codex").unwrap();
    let folder = dir.path().join("mock");
    fs::create_dir(&folder).unwrap();
    let identity = folder.join("identity.mock");
    fs::write(&identity, "b-profile").unwrap();
    let account = Account::new(
        providers::Identity {
            label: "b-profile".into(),
            workspace: "Private Team".into(),
            scope: "b".repeat(64),
        },
        folder.clone(),
        false,
    )
    .unwrap();
    monitor.selected = Some(account.save(&vault, "codex", monitor).unwrap());
    let mut request = providers::Request::new("codex", Profile::Mac, dir.path());
    let result = checked_fetch(&mut request, monitor, &vault, probe_fixture, |_| {
        fs::write(&identity, "c-changed").unwrap();
        Err(Failure::Unavailable)
    });
    assert!(matches!(result, Err(Failure::NeedsAuth)));
    assert!(!coderim_runtime::refresh::retain(Failure::NeedsAuth, false));
    assert!(coderim_runtime::refresh::retain(
        Failure::Unavailable,
        false
    ));
    assert_ne!(probe_fixture(&request).unwrap().scope, account.scope);
}

#[test]
fn profile_save_respects_concurrent_changes() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    input(&p);
    let mut app = build(p, Arc::default());
    app.probe = probe_fixture;
    let second = dir.path().join("second");
    std::fs::create_dir(&second).unwrap();
    std::fs::write(second.join("identity.mock"), "b-profile").unwrap();
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    command(&mut app, "accounts");
    command(&mut app, "account-add");
    let serial = app.render().request.unwrap().serial;
    app.dispatch(Action::Reply(
        serial,
        Reply::Text(second.display().to_string()),
    ))
    .unwrap();
    let mut external = app.prefs.clone();
    external.ko = !external.ko;
    external.save(&app.paths.root).unwrap();
    pump(&mut app);
    assert_eq!(Settings::load(&app.paths.root).unwrap().0, external);
    assert!(app.stop());
}

#[test]
fn old_tool_feedback_cannot_replace_a_new_banner() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Memory::default());
    let mut app = build(paths(&dir, Profile::Mac), vault.clone());
    app.dispatch(Action::SelectProvider("copilot".into()))
        .unwrap();
    let ticket = app.launch_job.begin();
    save_input(&mut app, "token", "example");
    assert!(app.banner.contains("Saved"));
    app.complete(Completed::OpenedTool(
        ticket,
        "codex".into(),
        "obsolete".into(),
        true,
    ))
    .unwrap();
    assert!(app.banner.contains("Saved"));
    assert_eq!(app.selected.as_deref(), Some("copilot"));
    assert!(app.stop());
}

#[test]
fn interrupted_move_blocks_background_refresh_and_edits_until_reconciled() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, profile);
        let source = legacy_history(dir.path(), profile);
        let mut app = build(p.clone(), Arc::default());
        select_original(&mut app, &source);
        command(&mut app, "import-apply");
        pump(&mut app);
        let original = fs::read(p.root.join("preferences.json")).unwrap();
        let retained = coderim_migration::rollback_with(&app.lock, true, || Ok(())).unwrap();
        let active = p.root.join("records");
        assert!(!active.exists());
        let ticket = app.transfer.job.begin();
        app.transfer.committing = true;
        app.transfer_done(ticket, transfer::Outcome::Interrupted)
            .unwrap();
        assert!(app.services.is_empty());
        assert!(app.transfer.showing());
        assert!(rendered(&app).contains("Restart to finish"));
        app.dispatch(Action::OpenSection(Section::Providers))
            .unwrap();
        app.dispatch(Action::Wake).unwrap();
        app.next_refresh = Some(Instant::now());
        app.tick();
        assert_eq!(app.section, Section::Diagnostics);
        assert!(!active.exists());
        assert_eq!(fs::read(p.root.join("preferences.json")).unwrap(), original);
        assert!(app.stop());
        drop(app);
        let mut resumed = build(p.clone(), Arc::default());
        assert!(resumed.services.is_empty());
        assert!(!resumed.transfer.showing());
        assert!(!active.exists());
        assert!(retained.join("records").is_dir());
        assert!(!coderim_migration::recoveries(&resumed.lock).unwrap()[0].pending);
        assert!(resumed.stop());
    }
}

/// Simulate a settings edit while a blocking OS vault prompt is open. The
/// second call is the compensating write and must not repeat the edit.
struct EditingVault {
    memory: Arc<Memory>,
    root: PathBuf,
    edit: Mutex<Option<Settings>>,
}

impl EditingVault {
    fn edit_once(&self) {
        if let Some(edited) = self.edit.lock().unwrap().take() {
            edited.save(&self.root).unwrap();
        }
    }
}

impl Vault for EditingVault {
    fn load(&self, id: &str, key: &str) -> std::result::Result<String, VaultError> {
        self.memory.load(id, key)
    }
    fn store(&self, id: &str, key: &str, value: &str) -> std::result::Result<(), VaultError> {
        self.memory.store(id, key, value)?;
        self.edit_once();
        Ok(())
    }
    fn remove(&self, id: &str, key: &str) -> std::result::Result<(), VaultError> {
        self.memory.remove(id, key)?;
        self.edit_once();
        Ok(())
    }
}

#[test]
fn successful_vault_change_is_compensated_when_settings_change_during_the_prompt() {
    for profile in [Profile::Mac, Profile::Windows] {
        for (was, requested) in [
            (Some("old"), Some("new")),
            (Some("old"), None),
            (None, Some("new")),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let memory = Arc::new(Memory::default());
            let mut app = build(paths(&dir, profile), memory.clone());
            app.dispatch(Action::Connect("copilot".into())).unwrap();
            pump(&mut app);
            if let Some(value) = was {
                app.update_field("copilot", "token", Some(value)).unwrap();
                pump(&mut app);
            }
            let original = app.prefs.clone();
            let previous = app.services["copilot"].provider.clone();
            let mut edited = original.clone();
            edited.ko = !original.ko;
            let root = app.paths.root.clone();
            app.vault = Arc::new(EditingVault {
                root: root.clone(),
                memory: memory.clone(),
                edit: Mutex::new(Some(edited.clone())),
            });
            assert!(app.update_field("copilot", "token", requested).is_err());
            assert_eq!(Settings::existing(&root).unwrap(), edited);
            assert_eq!(app.prefs, original);
            assert_eq!(memory.load("copilot", "token").ok().as_deref(), was);
            assert_eq!(app.services["copilot"].provider, previous);
            let published = contract::read_snapshot(&app.paths.snapshot, profile).unwrap();
            assert_eq!(published.providers.iter().filter(|p| p.enabled).count(), 1);
            assert_eq!(published.providers[0].id, "copilot");
            assert!(app.stop());
        }
    }
}

#[test]
fn unsaved_consent_cannot_start_an_account_request_or_a_new_monitor() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = build(paths(&dir, profile), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        let before = app.prefs.clone();
        let mut edited = before.clone();
        edited.ko = !edited.ko;
        edited.save(&app.paths.root).unwrap();
        assert!(
            app.dispatch(Action::Command("history-consent".into()))
                .is_err()
        );
        assert!(!app.services["codex"].account_consent);
        assert!(!app.services["codex"].account_job.busy());
        assert!(app.dispatch(Action::Connect("copilot".into())).is_err());
        assert!(!app.services.contains_key("copilot"));
        assert_eq!(app.prefs, before);
        assert_eq!(Settings::existing(&app.paths.root).unwrap(), edited);
        assert!(app.stop());
    }
}

#[test]
fn pairing_storage_race_revokes_accepted_grant_and_never_shares_data() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let memory = Arc::new(Memory::default());
        let relay = Arc::<TestRelay>::default();
        let mut app = build(paths(&dir, profile), memory.clone());
        offer(&mut app, relay.clone());
        let mut edited = app.prefs.clone();
        edited.visible = !edited.visible;
        app.vault = Arc::new(EditingVault {
            root: app.paths.root.clone(),
            memory: memory.clone(),
            edit: Mutex::new(Some(edited.clone())),
        });
        relay_event(&mut app);
        assert!(!app.prefs.mobile_paired && !app.mobile.client.is_connected());
        assert_eq!(memory.load("mobile", "pairing"), Err(VaultError::Missing));
        assert_eq!(Settings::existing(&app.paths.root).unwrap(), edited);
        assert!(app.stop());
        assert_eq!(*relay.removals.lock().unwrap(), 1);
        assert!(relay.snapshots.lock().unwrap().is_empty());
    }
}

#[test]
fn a_late_settings_change_cannot_enable_sharing_or_undo_disconnect() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let memory = Arc::new(Memory::default());
        let relay = Arc::<TestRelay>::default();
        let mut app = build(paths(&dir, profile), memory.clone());
        offer(&mut app, relay.clone());
        relay_event(&mut app);
        let mut edited = app.prefs.clone();
        edited.ko = !edited.ko;
        edited.save(&app.paths.root).unwrap();
        assert!(
            app.dispatch(Action::Command("phone-titles".into()))
                .is_err()
        );
        assert!(!app.prefs.mobile_titles);
        command(&mut app, "phone-disconnect");
        edited.mobile_paired = false;
        assert_eq!(Settings::existing(&app.paths.root).unwrap(), edited);
        assert_eq!(memory.load("mobile", "pairing"), Err(VaultError::Missing));
        assert!(app.stop());
        assert_eq!(*relay.removals.lock().unwrap(), 1);
        assert!(relay.snapshots.lock().unwrap().is_empty());
    }
}

#[test]
fn diagnostics_are_opt_in_bounded_and_omit_private_measurements() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        let folder = paths.root.join("Diagnostics");
        let file = folder.join("events-v1.json");
        assert!(!folder.exists());
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        assert!(rendered(&app).contains("Codex · app-server"));
        assert!(rendered(&app).contains("Open log folder"));
        command(&mut app, "debug-log");
        app.dispatch(Action::Refresh).unwrap();
        pump(&mut app);
        let recorded = fs::read_to_string(&file).unwrap();
        assert!(recorded.contains("history_ready") && recorded.contains("quota_ready"));
        assert!(recorded.contains("codex"));
        for event in serde_json::from_str::<serde_json::Value>(&recorded).unwrap()["events"]
            .as_array()
            .unwrap()
        {
            assert!(
                event
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|v| matches!(v.as_str(), "utc" | "event" | "service"))
            );
        }
        for forbidden in [
            "Private",
            "fixture-secret",
            "session_id",
            "project",
            "tokens",
            "plan",
            paths.root.to_str().unwrap(),
        ] {
            assert!(!recorded.contains(forbidden));
        }
        app.dispatch(Action::SetPrivacy(true)).unwrap();
        assert!(!rendered(&app).contains("Open log folder"));
        app.dispatch(Action::Refresh).unwrap();
        pump(&mut app);
        assert_eq!(fs::read_to_string(&file).unwrap(), recorded);
        command(&mut app, "debug-log");
        app.dispatch(Action::SetPrivacy(false)).unwrap();
        app.dispatch(Action::Refresh).unwrap();
        pump(&mut app);
        assert_eq!(fs::read_to_string(&file).unwrap(), recorded);
        app.dispatch(Action::OpenSection(Section::Information))
            .unwrap();
        let info = rendered(&app);
        assert!(info.contains(env!("CARGO_PKG_VERSION")) && info.contains("MIT"));
        assert_eq!(info.contains("20141.1"), profile == Profile::Mac);
        assert!(app.stop());
        assert!(!Settings::existing(&paths.root).unwrap().diagnostics);
    }
}

#[test]
fn mac_option_drag_survives_restart_and_center_resets_both_position_formats() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::SetOffset(0.65)).unwrap();
        app.dispatch(Action::SetMacOffset(-85.5)).unwrap();
        app.dispatch(Action::SetMacOffset(f64::NAN)).unwrap();
        let points = (profile == Profile::Mac).then_some(-85.5);
        assert_eq!(app.render().macos_offset_points, points);
        pump(&mut app);
        drop(app);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::OpenSection(Section::Notch)).unwrap();
        let state = app.render();
        assert_eq!(state.macos_offset_points, points);
        // AppKit supplies the native Center button in its placement group.
        // Its action is also exercised in the macOS shell self-test.
        app.dispatch(Action::SetOffset(0.)).unwrap();
        let saved = Settings::existing(&paths.root).unwrap();
        assert_eq!(saved.macos_offset_points, None);
        assert_eq!(saved.offset, 0.);
    }
}

#[test]
fn windows_display_and_distance_survive_restart_and_center_keeps_the_display() {
    use coderim_presentation::WindowsPosition;
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Windows);
    let mut app = build(paths.clone(), Arc::default());
    let position = WindowsPosition {
        display: Some(2),
        offset_dip: Some(-48.5),
    };
    app.dispatch(Action::SetWindowsPosition(position)).unwrap();
    app.dispatch(Action::SetWindowsPosition(WindowsPosition {
        display: Some(1),
        offset_dip: Some(f64::NAN),
    }))
    .unwrap();
    assert_eq!(app.render().windows_position, position);
    pump(&mut app);
    drop(app);
    let mut app = build(paths.clone(), Arc::default());
    app.dispatch(Action::OpenSection(Section::Notch)).unwrap();
    let state = app.render();
    assert_eq!(state.windows_position, position);
    let center = state
        .rows
        .into_iter()
        .find_map(|r| r.action.filter(|a| a == &Action::SetOffset(0.)))
        .unwrap();
    app.dispatch(center).unwrap();
    let saved = Settings::existing(&paths.root).unwrap();
    assert_eq!(saved.windows_position.display, Some(2));
    assert_eq!(saved.windows_position.offset_dip, None);
    assert_eq!(saved.offset, 0.);
}

#[test]
fn login_item_needs_system_success_and_rejected_or_stale_replies_do_not_enable_it() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = build(paths(&dir, profile), Arc::default());
        app.dispatch(Action::OpenSection(Section::General)).unwrap();
        for (wanted, reply, expected) in [
            (true, Reply::NeedsApproval, false),
            (true, Reply::Cancel, false),
            (true, Reply::Failed, false),
            (true, Reply::Success, true),
            (false, Reply::Failed, true),
            (false, Reply::Success, false),
        ] {
            command(&mut app, "login");
            let req = app.render().request.unwrap();
            assert!(matches!(req.effect,Effect::LoginItem(state) if state==wanted));
            app.dispatch(Action::Reply(req.serial, reply)).unwrap();
            app.dispatch(Action::Reply(req.serial, Reply::Success))
                .unwrap();
            assert_eq!(app.prefs.launch_at_login, expected);
            assert_eq!(
                Settings::existing(&app.paths.root).unwrap().launch_at_login,
                expected
            );
        }
        assert!(app.stop());
    }
}

#[test]
#[cfg(unix)]
fn diagnostics_link_uses_only_the_packaged_preview_cli_and_preserves_a_collision() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    fs::create_dir(&p.helpers).unwrap();
    let cli = p.helper("coderim-preview");
    fs::write(&cli, "packaged-cli").unwrap();
    let bin = p.home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let stable = bin.join("coderim");
    fs::write(&stable, "current-installation").unwrap();
    let link = bin.join("coderim-preview");
    symlink(&stable, &link).unwrap();
    let mut app = build(p.clone(), Arc::default());
    app.dispatch(Action::OpenSection(Section::Diagnostics))
        .unwrap();
    assert!(app.dispatch(Action::Command("cli".into())).is_err());
    assert_eq!(fs::read_link(&link).unwrap(), stable);
    fs::remove_file(&link).unwrap();
    command(&mut app, "cli");
    assert_eq!(fs::read_link(&link).unwrap(), cli);
    assert!(rendered(&app).contains("Unlink CLI"));
    command(&mut app, "cli");
    assert!(!link.is_symlink());
    assert_eq!(fs::read_to_string(stable).unwrap(), "current-installation");
    assert_eq!(fs::read_to_string(cli).unwrap(), "packaged-cli");
    assert!(app.stop());
}

#[test]
fn quitting_after_a_disclosure_change_replaces_an_in_flight_phone_snapshot() {
    use coderim_runtime::activity::{Phase, Session};
    for profile in [Profile::Mac, Profile::Windows] {
        for change in ["keep", "titles", "privacy", "disconnect", "delivered"] {
            let dir = tempfile::tempdir().unwrap();
            let paths = paths(&dir, profile);
            input(&paths);
            let mut app = build(paths, Arc::default());
            app.dispatch(Action::Connect("codex".into())).unwrap();
            pump(&mut app);
            let relay = Arc::<TestRelay>::default();
            offer(&mut app, relay.clone());
            relay_event(&mut app);
            relay_event(&mut app);
            command(&mut app, "phone-titles");
            app.activity.current.sessions.push(Session {
                provider: "codex",
                phase: Phase::Running,
                title: "Synthetic private task".into(),
                ..Session::default()
            });
            app.mobile_tick();
            // The relay received the old payload. Delay its local acknowledgement
            // so that a setting change and exit can happen before the next tick.
            let received = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(matches!(received, Completed::Phone(..)));
            app.post.send(received);
            match change {
                "titles" | "delivered" => command(&mut app, "phone-titles"),
                "privacy" => app.dispatch(Action::SetPrivacy(true)).unwrap(),
                "disconnect" => app.dispatch(Action::Disconnect("codex".into())).unwrap(),
                _ => {}
            }
            if change == "delivered" {
                relay_event(&mut app);
                relay_event(&mut app);
            }
            assert!(app.stop());
            let snapshots = relay.snapshots.lock().unwrap();
            assert_eq!(
                snapshots.len(),
                if change == "keep" { 1 } else { 2 },
                "{change}"
            );
            assert_eq!(
                snapshots[0]["sessions"][0]["title"],
                "Synthetic private task"
            );
            if change != "keep" {
                assert!(!snapshots[1].to_string().contains("Synthetic private task"));
                assert_eq!(
                    snapshots[1]["providers"].as_array().unwrap().is_empty(),
                    change == "disconnect"
                );
                if change != "delivered" {
                    assert!(snapshots[1]["sessions"].as_array().unwrap().is_empty());
                }
            }
            assert_eq!(*relay.removals.lock().unwrap(), 0);
        }
    }
}

#[test]
fn disconnect_without_a_restored_pairing_explains_phone_side_removal() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let mut app = build(paths.clone(), Arc::default());
    app.prefs.mobile_paired = true;
    app.prefs.save(&paths.root).unwrap();
    app.restore_mobile();
    assert!(!app.mobile.client.is_connected());
    command(&mut app, "phone-disconnect");
    assert!(
        app.banner.contains("Remove this computer on iPhone"),
        "{}",
        app.banner
    );
    assert!(!Settings::load(&paths.root).unwrap().0.mobile_paired);
    assert!(app.mobile.client.next_revocation().is_none());
    assert!(app.stop());
}

#[test]
fn drill_down_keeps_the_selected_dates_when_the_chart_changes_scale() {
    use coderim_storage::Dimension;
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        analytics_input(&paths);
        let mut app = build(paths, Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        command(&mut app, "range/all");
        command(&mut app, "dimension/day");
        pump(&mut app);
        let report = app.analysis.as_ref().unwrap();
        assert!(report.buckets.iter().all(|b| b.label.len() == 7));
        let (index, row) = report
            .data
            .groups
            .iter()
            .enumerate()
            .find(|(_, g)| g.usage.total() == 800)
            .unwrap();
        let day = row.key.clone();
        command(&mut app, &format!("drill/{index}"));
        pump(&mut app);
        let report = app.analysis.as_ref().unwrap();
        assert_eq!(report.selection.bucket.as_ref(), Some(&day));
        assert_eq!(report.data.usage.total(), 800);
        assert_eq!(report.data.groups[0].key, "gpt-5.4");

        command(&mut app, "reset-filter");
        pump(&mut app);
        let (index, bucket) = app
            .analysis
            .as_ref()
            .unwrap()
            .buckets
            .iter()
            .enumerate()
            .next_back()
            .unwrap();
        let month = bucket.label.clone();
        command(&mut app, &format!("bucket/{index}"));
        pump(&mut app);
        let index = app
            .analysis
            .as_ref()
            .unwrap()
            .data
            .groups
            .iter()
            .position(|g| g.key == "gpt-5.5")
            .unwrap();
        command(&mut app, &format!("drill/{index}"));
        pump(&mut app);
        let report = app.analysis.as_ref().unwrap();
        assert_eq!(report.selection.bucket.as_ref(), Some(&month));
        assert!(report.buckets.iter().all(|b| b.label.len() == 10));
        assert_eq!(report.data.usage.total(), 1000);
        assert_eq!(report.selection.dimension, Dimension::Day);

        command(&mut app, "reset-filter");
        if app.prefs.show_sessions {
            command(&mut app, "sessions");
        }
        command(&mut app, "dimension/project");
        pump(&mut app);
        let index = app
            .analysis
            .as_ref()
            .unwrap()
            .data
            .groups
            .iter()
            .position(|g| g.label == "alpha")
            .unwrap();
        command(&mut app, &format!("drill/{index}"));
        pump(&mut app);
        let report = app.analysis.as_ref().unwrap();
        assert_eq!(report.selection.dimension, Dimension::Model);
        assert_eq!(report.data.usage.total(), 1200);
        command(&mut app, "dimension/session");
        assert_eq!(app.selection.dimension, Dimension::Model);
        assert!(app.stop());
    }
}

#[test]
fn revocations_survive_an_unrelated_preferences_edit_and_restart() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::<Memory>::default();
        let paths = paths(&dir, profile);
        let mut app = build(paths.clone(), vault.clone());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        command(&mut app, "history-consent");
        pump(&mut app);
        command(&mut app, "debug-log");
        let relay = Arc::<TestRelay>::default();
        offer(&mut app, relay.clone());
        relay_event(&mut app);
        command(&mut app, "phone-titles");
        app.dispatch(Action::SelectProvider("codex".into()))
            .unwrap();

        let mut external = app.prefs.clone();
        assert!(
            external.mobile_titles
                && external.diagnostics
                && external.monitors["codex"].account_history
        );
        external.ko = !external.ko;
        external.save(&paths.root).unwrap();
        command(&mut app, "phone-titles");
        command(&mut app, "history-consent");
        command(&mut app, "debug-log");
        app.dispatch(Action::SetPrivacy(true)).unwrap();
        let after = Settings::existing(&paths.root).unwrap();
        assert!(after.privacy);
        assert!(
            !after.mobile_titles && !after.diagnostics && !after.monitors["codex"].account_history
        );
        assert!(after.mobile_paired);
        assert_eq!(after.ko, external.ko);
        // A stale owner may revoke but cannot silently re-enable a permission.
        assert!(app.dispatch(Action::SetPrivacy(false)).is_err());
        assert!(app.prefs.privacy);
        app.dispatch(Action::Disconnect("codex".into())).unwrap();
        command(&mut app, "phone-disconnect");
        assert!(app.stop());
        assert_eq!(*relay.removals.lock().unwrap(), 1);
        drop(app);
        let (wake, _) = mpsc::channel();
        let resumed = App::open(paths, wake, Some(vault), |_| {
            panic!("reopened an opted-out monitor")
        })
        .unwrap();
        assert!(resumed.services.is_empty());
        assert!(
            resumed.prefs.privacy && !resumed.prefs.mobile_paired && !resumed.prefs.mobile_titles
        );
        assert!(!resumed.prefs.diagnostics && !resumed.prefs.monitors["codex"].account_history);
        assert_eq!(resumed.prefs.ko, external.ko);
    }
}

#[test]
fn cancelling_a_refresh_does_not_cancel_a_confirmed_deletion_or_reopen_old_details() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let log = input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        assert_eq!(app.stats["codex"].events, 1);

        let (resume, wait) = mpsc::channel();
        app.writer.submit(move || {
            let _ = wait.recv_timeout(Duration::from_secs(10));
        });
        command(&mut app, "clear/codex");
        command(&mut app, "confirm");
        command(&mut app, "halt");
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        let (sent, received) = mpsc::channel();
        app.reader.submit(move || {
            let _ = sent.send(());
        });
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        while let Ok(event) = app.results.try_recv() {
            app.complete(event).unwrap();
        }
        let visible = app.analysis.as_ref().map(|r| r.data.usage.total());
        resume.send(()).unwrap();
        assert!(
            visible.is_none(),
            "stale rows shown while removing {visible:?}"
        );
        pump(&mut app);
        assert_eq!(app.analysis.as_ref().unwrap().data.usage.total(), 0);
        assert_eq!(app.stats["codex"].events, 0);
        assert!(!rendered(&app).contains("Orion"));
        assert!(app.stop());
        assert!(log.exists());
    }
}

#[test]
fn a_failed_snapshot_write_does_not_restore_a_removed_monitor_on_restart() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        assert_eq!(
            contract::read_snapshot(&paths.snapshot, profile)
                .unwrap()
                .providers
                .iter()
                .filter(|p| p.enabled)
                .count(),
            1
        );
        app.paths.snapshot = paths.root.clone();
        assert!(app.dispatch(Action::Disconnect("codex".into())).is_err());
        assert!(app.stop());
        drop(app);
        let (wake, _) = mpsc::channel();
        let mut resumed = App::open(paths.clone(), wake, Some(Arc::<Memory>::default()), |_| {
            panic!("unexpected monitor")
        })
        .unwrap();
        assert!(resumed.services.is_empty());
        assert!(
            contract::read_snapshot(&paths.snapshot, profile)
                .unwrap()
                .providers
                .iter()
                .all(|row| !row.enabled
                    && row.limits.state == State::Disabled
                    && row.local_usage.is_none()
                    && row.history.is_none())
        );
        assert!(resumed.stop());
    }
}

#[test]
fn imported_monitors_do_not_read_logs_or_account_history_before_resuming() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let original = legacy_history(dir.path(), profile);
        let mut app = build(paths.clone(), Arc::default());
        app.fetch = |_| panic!("paused provider request");
        select_original(&mut app, &original);
        command(&mut app, "import-apply");
        pump(&mut app);
        let events = app.stats["codex"].events;
        let first = fs::read(&paths.snapshot).unwrap();
        input(&paths);
        app.dispatch(Action::SelectProvider("codex".into()))
            .unwrap();
        assert!(!rendered(&app).contains("Read ChatGPT account history"));
        command(&mut app, "history-consent");
        assert!(!app.prefs.monitors["codex"].account_history);
        assert!(!app.services["codex"].account_consent);
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        assert!(!rendered(&app).contains("Rebuild history"));
        command(&mut app, "rebuild/codex");
        assert!(!app.services["codex"].local_job.busy());
        assert_eq!(app.stats["codex"].events, events);
        assert_eq!(fs::read(&paths.snapshot).unwrap(), first);
        app.fetch = sample;
        app.dispatch(Action::SelectProvider("codex".into()))
            .unwrap();
        command(&mut app, "resume");
        pump(&mut app);
        assert!(!app.prefs.monitors["codex"].paused);
        assert!(rendered(&app).contains("Read ChatGPT account history"));
        assert!(app.stats["codex"].events > events);
        assert!(app.stop());
    }
}

#[test]
fn privacy_applies_during_rollback_and_survives_termination_before_the_reply() {
    for finish in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, Profile::Mac);
        input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        app.activity
            .current
            .sessions
            .push(coderim_runtime::activity::Session {
                provider: "codex",
                title: "Synthetic private task".into(),
                ..Default::default()
            });
        let ticket = app.transfer.job.begin();
        app.transfer.committing = true;
        let original = fs::read(paths.root.join("preferences.json")).unwrap();
        app.dispatch(Action::SetPrivacy(true)).unwrap();
        assert!(app.render().privacy);
        assert!(!rendered(&app).contains("Synthetic private task"));
        assert!(app.render().notification.is_none());
        assert_eq!(
            original,
            fs::read(paths.root.join("preferences.json")).unwrap()
        );
        if finish {
            app.transfer_done(
                ticket,
                transfer::Outcome::Failure(coderim_migration::Error::Changed),
            )
            .unwrap();
            assert!(app.prefs.privacy && Settings::existing(&paths.root).unwrap().privacy);
        }
        assert!(app.stop());
        drop(app);
        let mut resumed = build(paths.clone(), Arc::default());
        pump(&mut resumed);
        assert!(resumed.prefs.privacy && !paths.root.join("screen-sharing.request").exists());
        resumed.dispatch(Action::SetPrivacy(false)).unwrap();
        assert!(!Settings::existing(&paths.root).unwrap().privacy);
        assert!(resumed.stop());
    }
}

#[test]
fn manual_calendar_changes_cancel_old_history_and_recompute_cached_totals() {
    use jiff::ToSpan;
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        command(&mut app, "history-consent");
        pump(&mut app);
        app.fetch = |_| panic!("manual calendar change contacted a provider");
        let now = Timestamp::now().to_zoned(app.zone.clone());
        let bounds = Bounds::new(&now, WeekStart::Monday).unwrap();
        let monday = Timestamp::from_millisecond(bounds.week)
            .unwrap()
            .to_zoned(app.zone.clone())
            .date();
        // Use a fixed Wednesday for the controlled switch across week starts.
        let sunday = monday.checked_sub(1.day()).unwrap();
        let wednesday = monday.checked_add(2.days()).unwrap();
        let mut account = coderim_runtime::refresh::AccountHistory {
            measured: now.timestamp(),
            as_of: wednesday,
            today: 20,
            week: 70,
            month: 220,
            all: 500,
            daily: vec![(sunday, 150), (monday, 50), (wednesday, 20)],
        };
        let reference = wednesday.to_zoned(app.zone.clone()).unwrap();
        account.reproject(&reference, WeekStart::Monday).unwrap();
        let service = app.services.get_mut("codex").unwrap();
        service.account = Some(account.clone());
        let outstanding = service.account_job.begin();
        app.prefs.week = WeekStart::Sunday;
        app.prefs.save(&paths.root).unwrap();
        app.recompute_periods(&reference);
        assert!(!outstanding.active());
        app.complete(Completed::History(
            outstanding,
            Ok((account, "a".repeat(64))),
        ))
        .unwrap();
        pump(&mut app);
        assert_eq!(app.services["codex"].account.as_ref().unwrap().week, 220);

        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        assert_eq!(app.analysis.as_ref().unwrap().data.usage.total(), 1200);
        app.calendar_day = now.date().checked_sub(1.day()).unwrap();
        assert!(app.sync_calendar(now.timestamp(), app.zone.clone()));
        assert!(app.analysis.is_none());
        pump(&mut app);
        assert!(app.analysis.is_some());
        assert!(!app.sync_calendar(now.timestamp(), app.zone.clone()));
        app.zone = if app.zone == TimeZone::UTC {
            TimeZone::get("Asia/Seoul").unwrap()
        } else {
            TimeZone::UTC
        };
        app.dispatch(Action::Wake).unwrap();
        assert!(app.analysis.is_none());
        pump(&mut app);
        assert!(app.analysis.is_some() && !app.services["codex"].busy());
        assert!(app.stop());
    }
}

#[test]
fn closing_with_a_confirmed_deletion_finishes_it_before_restarting() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let log = input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        assert_eq!(app.stats["codex"].events, 1);
        let before = fs::read(&log).unwrap();
        command(&mut app, "clear/codex");
        command(&mut app, "confirm");
        assert!(app.clearing.contains("codex"));
        assert!(app.stop());
        assert!(app.clearing.is_empty());
        drop(app);
        assert_eq!(fs::read(&log).unwrap(), before);

        let mut app = build(paths, Arc::default());
        pump(&mut app);
        command(&mut app, "retry");
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        assert_eq!(app.stats["codex"].events, 0);
        assert_eq!(app.analysis.as_ref().unwrap().data.usage.total(), 0);
        assert!(!rendered(&app).contains("Orion"));
        assert!(app.stop());
    }
}

#[test]
fn connecting_another_source_discards_the_previous_project_and_pending_detail() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let projects = paths.claude.join("projects").join("Lyra");
        fs::create_dir_all(&projects).unwrap();
        let row = serde_json::json!({"type":"assistant","timestamp":Timestamp::now().to_string(),"sessionId":"claude-sample","cwd":"/synthetic/Lyra","message":{"id":"reply","role":"assistant","model":"claude-sonnet-4-6","usage":{"input_tokens":180,"output_tokens":20}}});
        fs::write(projects.join("chat.jsonl"), format!("{row}\n")).unwrap();
        let mut app = build(paths, Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        command(&mut app, "dimension/project");
        pump(&mut app);
        command(&mut app, "drill/0");
        pump(&mut app);
        assert!(app.selection.project.is_some());
        assert_eq!(app.analysis.as_ref().unwrap().data.usage.total(), 1200);

        app.dispatch(Action::SelectProvider("claude".into()))
            .unwrap();
        app.dispatch(Action::Connect("claude".into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        assert_eq!(app.analysis.as_ref().unwrap().data.usage.total(), 200);
        assert_eq!(app.selection, Selection::default());
        assert!(app.stop());
    }
}

#[test]
fn ring_preferences_persist_and_never_move_notification_thresholds() {
    use coderim_presentation::{RingAccent, RingGradient, RingStyle};
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Notch)).unwrap();
        let thresholds = app.prefs.thresholds;
        let has = |state: &DesktopState, id: &str| {
            state
                .rows
                .iter()
                .any(|r| r.action == Some(Action::Command(id.into())))
        };
        assert!(has(&app.render(), "accent"));
        assert!(!has(&app.render(), "palette"));
        command(&mut app, "style");
        command(&mut app, "accent");
        command(&mut app, "accent");
        let frame = app.render();
        assert_eq!(frame.ring_style, RingStyle::Fixed);
        assert_eq!(frame.accent, RingAccent::Blue);
        assert_eq!(frame.rings[0].color, RingAccent::Blue.rgb());
        command(&mut app, "style");
        assert!(has(&app.render(), "palette"));
        assert!(!has(&app.render(), "accent"));
        command(&mut app, "palette");
        command(&mut app, "palette");
        command(&mut app, "gradient");
        assert_eq!(app.prefs.thresholds, thresholds);
        assert!(app.stop());
        drop(app);
        let mut restored = build(paths, Arc::default());
        pump(&mut restored);
        let frame = restored.render();
        assert_eq!(frame.ring_style, RingStyle::Gradient);
        assert_eq!(frame.accent, RingAccent::Blue);
        assert_eq!(frame.gradient, RingGradient::Sunset);
        assert!(frame.animate_gradient);
        assert_eq!(restored.prefs.thresholds, thresholds);
        assert!(restored.stop());
    }
}
