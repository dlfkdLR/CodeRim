use super::*;
use coderim_contracts::{Period, Window};
use coderim_runtime::vault::VaultError;
use std::sync::Mutex;
mod activity_settings;
mod analysis;
mod connections;
mod conversation;
mod deletion;
mod fresh_accounts;
mod general_settings;
mod local_discovery;
mod monitoring;
mod phone_preview;
mod restoration;
mod session_jumps;
mod source_clock;
mod switch;
mod usage_dashboard;
mod widget;
#[derive(Default)]
pub(super) struct Memory(Mutex<BTreeMap<(String, String), String>>);
impl Vault for Memory {
    fn load(&self, id: &str, k: &str) -> std::result::Result<String, VaultError> {
        self.0
            .lock()
            .unwrap()
            .get(&(id.into(), k.into()))
            .cloned()
            .ok_or(VaultError::Missing)
    }
    fn store(&self, id: &str, k: &str, value: &str) -> std::result::Result<(), VaultError> {
        self.0
            .lock()
            .unwrap()
            .insert((id.into(), k.into()), value.into());
        Ok(())
    }
    fn remove(&self, id: &str, k: &str) -> std::result::Result<(), VaultError> {
        self.0.lock().unwrap().remove(&(id.into(), k.into()));
        Ok(())
    }
}
fn sample(request: &providers::Request) -> std::result::Result<Provider, Failure> {
    let mut row = Provider::new(&request.id, true).unwrap();
    let now = Timestamp::now();
    row.limits.state = State::Ready;
    row.limits.updated_at = Some(now);
    row.limits.windows.push(Window {
        id: "primary".into(),
        name: "Private account".into(),
        duration_minutes: 300,
        used_percent: Some(60.),
        resets_at: Timestamp::from_second(now.as_second() + 3 * 3600).ok(),
        ..Window::default()
    });
    row.plan = Some("Private plan".into());
    Ok(row)
}
fn build(paths: Paths, vault: Arc<Memory>) -> App {
    let (wake, _) = mpsc::channel();
    let mut app = App::open(paths, wake, Some(vault), sample).unwrap();
    app.prefs.ko = false;
    app.prefs.cadence = Cadence::Manual;
    app.prefs.save(&app.paths.root).unwrap();
    app.start();
    // Most fixtures start in the provider catalog. Perform the same
    // first-launch navigation as a user browsing the provider catalog.
    if app.paths.profile == Profile::Mac
        && app.section == Section::General
        && app.services.is_empty()
    {
        let action = app
            .render()
            .rows
            .into_iter()
            .find(|row| row.action == Some(Action::OpenSection(Section::Providers)))
            .and_then(|r| r.action)
            .unwrap();
        app.dispatch(action).unwrap();
    }
    app
}
pub(super) fn paths(dir: &tempfile::TempDir, profile: Profile) -> Paths {
    paths_at(dir.path().to_owned(), profile)
}
fn paths_at(home: PathBuf, profile: Profile) -> Paths {
    let root = home.join("preview");
    Paths {
        snapshot: root.join("snapshot.json"),
        root,
        codex: home.join("codex"),
        claude: home.join("claude"),
        claude_override: false,
        helpers: home.join("helpers"),
        home,
        profile,
    }
}
#[track_caller]
fn pump(app: &mut App) {
    // A history transfer validates and moves multiple SQLite databases
    // before posting one result. On Windows allow for the cost of flushing
    // those files. Scan performance tests have separate deadlines.
    let budget = if cfg!(windows) && app.transfer.job.busy() {
        Duration::from_secs(45)
    } else {
        Duration::from_secs(15)
    };
    let deadline = Instant::now() + budget;
    while !app.clearing.is_empty()
        || app.local_profiles.first_use.busy()
        || app.local_profiles.checking("codex")
        || app.local_profiles.checking("claude")
        || app.query_job.busy()
        || app.signin.job.busy()
        || app.transfer.job.busy()
        || app.transfer.pruning
        || app.accounts.job.busy()
        || app.login_cleanup.busy()
        || app
            .services
            .values()
            .any(|s| s.busy() || s.local_job.busy())
        || app.hook_busy
    {
        // A burst of unrelated events must never reset the deadline.
        let completion = deadline
            .checked_duration_since(Instant::now())
            .ok_or(mpsc::RecvTimeoutError::Timeout)
            .and_then(|remaining| app.results.recv_timeout(remaining));
        let result = match completion {
            Ok(result) => result,
            Err(error) => panic!(
                "Worker wait failed with {error:?} in {budget:?} (transfer={}, committing={}, pruning={}, query={}, accounts={}, services={})",
                app.transfer.job.busy(),
                app.transfer.committing,
                app.transfer.pruning,
                app.query_job.busy(),
                app.accounts.job.busy(),
                app.services
                    .values()
                    .filter(|s| s.busy() || s.local_job.busy())
                    .count(),
            ),
        };
        app.complete(result).unwrap();
    }
}
// Check the actual on-screen strings as well as the redacted diagnostic view.
fn rendered(app: &App) -> String {
    let frame = app.render();
    let mut output = format!("{frame:?}");
    for row in frame.rows.into_iter().chain(
        frame
            .accounts
            .into_iter()
            .flat_map(|a| a.local.into_iter().map(|login| login.profile).chain(a.rows)),
    ) {
        output.push_str(&row.title);
        output.push_str(&row.detail);
    }
    output
}
fn command(app: &mut App, id: &str) {
    app.dispatch(Action::Command(id.into())).unwrap();
}
fn input(dir: &Paths) -> PathBuf {
    let folder = dir.codex.join("sessions");
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("session.jsonl");
    let meta = serde_json::json!({"type":"session_meta","payload":{"id":"session-one","cwd":"/private/Orion","model":"gpt-5.5"}});
    let u = serde_json::json!({"input_tokens":1000,"cached_input_tokens":400,"output_tokens":200});
    let event = serde_json::json!({"type":"event_msg","timestamp":Timestamp::now().to_string(),"payload":{"type":"token_count","info":{"last_token_usage":u,"total_token_usage":u}}});
    fs::write(&file, format!("{meta}\n{event}\n")).unwrap();
    file
}

#[test]
fn connected_view_and_cli_read_the_same_values_for_both_profiles() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        assert!(app.render().rings.is_empty());
        assert!(app.render().rows.len() >= 70);
        // Swift hides pace on new Macs. Explicitly opt in before checking
        // that the same 20-point comparison reaches each platform.
        assert_eq!(app.prefs.pace, profile == Profile::Windows);
        if !app.prefs.pace {
            command(&mut app, "pace");
        }
        app.dispatch(Action::SelectProvider("codex".into()))
            .unwrap();
        let action = app
            .render()
            .rows
            .iter()
            .find_map(|r| r.action.clone().filter(|a| matches!(a, Action::Connect(_))))
            .unwrap();
        app.dispatch(action).unwrap();
        pump(&mut app);
        let settings = app.render();
        assert!(settings.rows.iter().any(|r| r.detail.contains("20%p")));
        assert_eq!(settings.rings[0].used_percent, Some(60.));
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        let frame = app.render();
        assert_eq!(frame.chart.unwrap().bars.len(), 7);
        assert!(frame.rows.iter().any(|r| r.detail == "1,200"));
        let snapshot = contract::read_snapshot(&paths.snapshot, profile).unwrap();
        assert_eq!(
            snapshot.providers[0].local_usage.as_ref().unwrap().totals[&Period::AllTime].total(),
            1200
        );
        if profile == Profile::Mac {
            let history = snapshot.providers[0].history.as_ref().unwrap();
            assert_eq!(history.total_tokens, 1200);
            assert_eq!(history.days.len(), 30);
            assert!(history.estimated_cost_usd.unwrap() > 0.);
        }
        app.dispatch(Action::Disconnect("codex".into())).unwrap();
        assert!(app.render().rings.is_empty());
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
        assert!(paths.db(Source::Codex).is_file());
        assert!(app.stop());
    }
}

#[test]
fn legacy_screen_mask_and_pending_marker_cannot_hide_local_names_or_search() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let (settings, _) = Settings::load_for(&paths.root, paths.profile).unwrap();
        let mut legacy = serde_json::to_value(&settings).unwrap();
        legacy["privacy"] = true.into();
        fs::write(
            paths.root.join("preferences.json"),
            serde_json::to_vec(&legacy).unwrap(),
        )
        .unwrap();
        fs::write(
            paths.root.join("screen-sharing.request"),
            &settings.namespace,
        )
        .unwrap();
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        command(&mut app, "dimension/project");
        app.dispatch(Action::Search("Orion".into())).unwrap();
        pump(&mut app);
        assert!(app.render().rows.iter().any(|r| r.title == "Orion"));
        assert_eq!(app.render().search, "Orion");
        app.dispatch(Action::SelectProvider("codex".into()))
            .unwrap();
        let view = rendered(&app);
        assert!(
            view.contains("Private account") && view.contains("Private plan"),
            "{view}"
        );
        for section in Section::ALL {
            app.dispatch(Action::OpenSection(section)).unwrap();
            pump(&mut app);
            let view = rendered(&app);
            assert!(!view.to_lowercase().contains("screen sharing mode"));
            assert!(!view.contains("화면 공유 모드"));
        }
        let saved = fs::read_to_string(paths.root.join("preferences.json")).unwrap();
        assert!(!saved.contains("\"privacy\""));
        assert!(app.stop());
    }
}

#[test]
fn clear_invalidates_a_concurrent_query_and_prevents_reimport_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let log = input(&paths);
    let mut app = build(paths.clone(), Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
    command(&mut app, "clear/codex");
    let confirmation = app.render().rows;
    assert_eq!(confirmation.len(), 2);
    for expected in [
        "Codex",
        "Active history",
        "Retained histories",
        "Temporary copies",
        "Original logs stay intact",
    ] {
        assert!(confirmation[0].detail.contains(expected), "{expected}");
    }
    command(&mut app, "confirm");
    let snapshot = contract::read_snapshot(&paths.snapshot, Profile::Mac).unwrap();
    assert!(snapshot.providers[0].local_usage.is_none());
    pump(&mut app);
    assert_eq!(app.analysis.as_ref().unwrap().data.usage.total(), 0);
    assert!(app.stop());
    drop(app);
    fs::copy(&log, log.with_file_name("copy.jsonl")).unwrap();
    let mut app = build(paths.clone(), Arc::default());
    pump(&mut app);
    command(&mut app, "rebuild/codex");
    pump(&mut app);
    assert_eq!(app.stats["codex"].events, 0);
    assert!(log.exists());
    let raw = fs::read_to_string(paths.snapshot).unwrap();
    assert!(!raw.contains("Orion"));
    assert!(!raw.contains("\"totalTokens\":1200"));
    assert!(app.stop());
}

#[test]
fn catalogue_filters_and_secrets_do_not_enter_preferences_or_views() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let vault = Arc::<Memory>::default();
    let mut app = build(paths.clone(), vault.clone());
    app.dispatch(Action::Search("ollama".into())).unwrap();
    assert_eq!(app.render().rows.len(), 2);
    app.dispatch(Action::SelectProvider("ollama".into()))
        .unwrap();
    command(&mut app, "set/api_key");
    let request = app.render().request.unwrap();
    assert!(matches!(request.effect, Effect::Input { secret: true, .. }));
    let text = Reply::Text("synthetic-private-entry".into());
    assert!(!format!("{text:?}").contains("private-entry"));
    app.dispatch(Action::Reply(request.serial, text)).unwrap();
    assert_eq!(
        vault.load("ollama", "api_key").unwrap(),
        "synthetic-private-entry"
    );
    let prefs = fs::read_to_string(paths.root.join("preferences.json")).unwrap();
    assert!(!prefs.contains("private-entry"));
    assert!(!rendered(&app).contains("private-entry"));
    command(&mut app, "erase/api_key");
    command(&mut app, "confirm");
    assert_eq!(vault.load("ollama", "api_key"), Err(VaultError::Missing));
    app.dispatch(Action::OpenSection(Section::Notch)).unwrap();
    assert!(!rendered(&app).contains("api_key"));
    assert!(app.stop());
}

#[test]
fn hidden_notch_respects_completion_consent_and_cancels_idle_observers() {
    use coderim_runtime::activity::{Phase, Session, Snapshot as Activity};
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    input(&paths);
    let mut app = build(paths, Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    assert!(app.activity.next.is_some());
    app.dispatch(Action::ToggleVisible).unwrap();
    assert!(app.activity.next.is_none());
    command(&mut app, "completion");
    assert!(app.activity.next.is_some());
    let sample = |phase, since_ms| Activity {
        sessions: vec![Session {
            provider: "codex",
            id: "session".into(),
            key: "hash".into(),
            title: "Private session title".into(),
            phase,
            since_ms,
            ..Session::default()
        }],
        ..Activity::default()
    };
    for (phase, ms) in [(Phase::Running, 1), (Phase::Waiting, 2)] {
        let job = app.activity.job.begin();
        app.apply_activity(job, sample(phase, ms));
    }
    let frame = app.render();
    let notice = frame.notification.unwrap();
    assert_eq!(notice.body, "Private session title · Needs input");
    assert_eq!(notice.activity, Some(notice.serial));
    assert_eq!(notice.sound, NotificationSound::NeedsInput("Funk".into()));
    assert!(frame.expand_serial.is_none() && !frame.visible);
    let job = app.activity.job.begin();
    command(&mut app, "completion");
    app.apply_activity(job, sample(Phase::Done, 3));
    assert!(app.activity.next.is_none());
    assert!(app.activity.current.sessions.is_empty());
    assert!(app.stop());
}

#[test]
fn notification_memory_survives_restart_and_does_not_need_a_visible_notch() {
    use coderim_runtime::refresh::Reason;
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let vault = Arc::<Memory>::default();
    for (i, expected) in [Some("100% of the limit used"), None]
        .into_iter()
        .enumerate()
    {
        let mut app = build(paths.clone(), vault.clone());
        if i == 0 {
            app.dispatch(Action::ToggleAlerts).unwrap();
            app.dispatch(Action::ToggleVisible).unwrap();
            app.dispatch(Action::Connect("codex".into())).unwrap();
        }
        pump(&mut app);
        let service = app.services.get_mut("codex").unwrap();
        let ticket = service.request(Reason::User, Cadence::Manual, 0).unwrap();
        let mut row = sample(&providers::Request::new("codex", Profile::Mac, &paths.root)).unwrap();
        row.limits.windows[0].used_percent = Some(100.);
        app.complete(Completed::Limit(
            "codex".into(),
            ticket,
            Box::new(Ok(row)),
            None,
        ))
        .unwrap();
        let state = app.render();
        assert!(!state.visible);
        assert_eq!(
            state.notification.as_ref().map(|n| n.body.as_str()),
            expected
        );
        assert!(app.stop());
    }
}

pub(super) fn probe_fixture(
    request: &providers::Request,
) -> std::result::Result<providers::Identity, Failure> {
    let path = match request.id.as_str() {
        "codex" => PathBuf::from(&request.config["codex_home"]),
        "claude" => PathBuf::from(&request.config["claude_profile"])
            .parent()
            .unwrap()
            .to_owned(),
        _ => return Err(Failure::Invalid),
    };
    let label = fs::read_to_string(path.join("identity.mock")).map_err(|_| Failure::NeedsAuth)?;
    Ok(providers::Identity {
        scope: label.chars().take(1).collect::<String>().repeat(64),
        workspace: "Private Team".into(),
        label,
    })
}

#[test]
fn explicit_profile_change_verifies_identity_before_and_after_and_recovers_on_failure() {
    for (profile, id) in [(Profile::Mac, "codex"), (Profile::Windows, "claude")] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let vault = Arc::<Memory>::default();
        let mut app = build(paths.clone(), vault.clone());
        app.probe = probe_fixture;
        let folder = dir.path().join("second");
        fs::create_dir(&folder).unwrap();
        let label = folder.join("identity.mock");
        fs::write(&label, "b-profile").unwrap();
        app.dispatch(Action::Connect(id.into())).unwrap();
        pump(&mut app);
        let old = app.services[id].provider.local_usage.clone();
        command(&mut app, "accounts");
        command(&mut app, "account-add");
        let serial = app.render().request.unwrap().serial;
        app.dispatch(Action::Reply(
            serial,
            Reply::Text(folder.display().to_string()),
        ))
        .unwrap();
        pump(&mut app);
        let key = app.prefs.monitors[id].accounts[0].clone();
        let review = if profile == Profile::Mac && id == "codex" {
            format!("account-monitor/{key}")
        } else {
            format!("account-switch/{key}")
        };
        command(&mut app, &review);
        pump(&mut app);
        let frame = rendered(&app);
        assert!(
            frame.contains("Private Team")
                && frame.contains("b-profile")
                && frame.contains("Local history stays")
        );
        command(&mut app, "account-cancel");
        assert!(app.prefs.monitors[id].selected.is_none());
        command(&mut app, &review);
        pump(&mut app);
        let previous_limits = app.services[id].provider.limits.clone();
        fs::write(&label, "c-changed").unwrap();
        command(&mut app, "account-confirm");
        assert_eq!(app.services[id].provider.limits, previous_limits);
        assert_eq!(app.services[id].provider.local_usage, old);
        pump(&mut app);
        assert!(app.prefs.monitors[id].selected.is_none());
        fs::write(&label, "b-profile").unwrap();
        command(&mut app, &review);
        pump(&mut app);
        let mut settings = app.prefs.clone();
        settings.compact = !settings.compact;
        settings.save(&paths.root).unwrap();
        command(&mut app, "account-confirm");
        pump(&mut app);
        assert!(app.prefs.monitors[id].selected.is_none());
        assert_eq!(Settings::load(&paths.root).unwrap().0, settings);
        app.prefs.save(&paths.root).unwrap();
        command(&mut app, &review);
        pump(&mut app);
        command(&mut app, "account-confirm");
        pump(&mut app);
        assert_eq!(app.prefs.monitors[id].selected.as_ref(), Some(&key));
        assert!(!app.services[id].provider.limits.windows.is_empty());
        let text = fs::read_to_string(paths.root.join("preferences.json")).unwrap();
        assert!(
            !text.contains("b-profile")
                && !text.contains("Private Team")
                && !text.contains("second")
        );
        fs::write(&label, "d-replaced").unwrap();
        app.dispatch(Action::Refresh).unwrap();
        pump(&mut app);
        assert_eq!(app.services[id].failure, Some(Failure::NeedsAuth));
        assert!(app.services[id].provider.limits.windows.is_empty());
        assert!(app.stop());
    }
}

#[derive(Default)]
struct TestRelay {
    snapshots: Mutex<Vec<serde_json::Value>>,
    removals: Mutex<usize>,
}
impl coderim_mobile::Transport for TestRelay {
    fn execute(&self, call: &coderim_mobile::Call) -> coderim_mobile::Result<(u16, Vec<u8>)> {
        use serde_json::json;
        let now = Timestamp::now().as_second();
        let path = call
            .url()
            .strip_prefix(coderim_mobile::DEFAULT_RELAY)
            .unwrap();
        let ok = json!({"ok":true});
        let body = match path {
            "/v1/pairing/start" => {
                json!({"id":"fixture-pairing-id","secret":"fixture-pairing-secret","expiresAt":now+300})
            }
            "/v1/pairing/poll" => {
                json!({"token":"synthetic-desktop-grant-for-local-tests","expiresAt":now+86400,"deviceID":"fixture-mac"})
            }
            "/v1/device" => ok,
            "/v1/snapshot" => {
                self.snapshots
                    .lock()
                    .unwrap()
                    .push(serde_json::from_str(call.body().unwrap()).unwrap());
                ok
            }
            "/v1/session" => {
                *self.removals.lock().unwrap() += 1;
                ok
            }
            _ => panic!("unexpected request"),
        };
        Ok((200, serde_json::to_vec(&body).unwrap()))
    }
}
fn relay_event(app: &mut App) {
    app.mobile_tick();
    let event = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(event, Completed::Phone(..)));
    app.complete(event).unwrap();
}
fn offer(app: &mut App, relay: Arc<TestRelay>) {
    app.mobile.transport = Some(relay);
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    if let Some(open) = app
        .render()
        .rows
        .into_iter()
        .find(|r| r.action == Some(Action::Command("expand/phone".into())))
    {
        app.dispatch(open.action.unwrap()).unwrap();
    }
    let begin = app
        .render()
        .rows
        .into_iter()
        .find(|r| r.title == "Pair iPhone")
        .unwrap()
        .action
        .unwrap();
    app.dispatch(begin).unwrap();
    assert!(!app.mobile.client.is_pairing());
    command(app, "confirm");
    relay_event(app);
    let request = app.render().request.unwrap();
    assert!(!format!("{request:?}").contains("fixture-pairing-secret"));
    assert!(matches!(request.effect, Effect::ShowQr { .. }));
}

#[test]
fn manual_refresh_shares_only_the_last_measurement_and_monitors_activity_until_disconnect() {
    use coderim_runtime::activity::{Phase, Session};
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let vault = Arc::<Memory>::default();
        let relay = Arc::<TestRelay>::default();
        let mut app = build(paths.clone(), vault.clone());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        app.fetch = |_| panic!("manual mode must not poll providers");
        app.dispatch(Action::ToggleVisible).unwrap();
        assert!(app.activity.next.is_none());
        offer(&mut app, relay.clone());
        relay_event(&mut app);
        assert!(app.prefs.mobile_paired && app.activity.next.is_some());
        assert!(app.render().request.is_none());
        assert!(vault.load("mobile", "pairing").is_ok());
        let prefs = fs::read_to_string(paths.root.join("preferences.json")).unwrap();
        assert!(!prefs.contains("synthetic-desktop-grant"));
        app.activity.current.sessions.push(Session {
            provider: "codex",
            phase: Phase::Running,
            title: "Unreleased title".into(),
            ..Session::default()
        });
        relay_event(&mut app);
        relay_event(&mut app);
        let first = relay.snapshots.lock().unwrap()[0].clone();
        assert_eq!(first["providers"][0]["todayTokens"], 1200);
        assert!(!first.to_string().contains("Private"));
        assert_eq!(first["sessions"][0]["title"], "");
        command(&mut app, "phone-titles");
        relay_event(&mut app);
        assert_eq!(
            relay.snapshots.lock().unwrap()[1]["sessions"][0]["title"],
            "Unreleased title"
        );
        command(&mut app, "phone-titles");
        relay_event(&mut app);
        assert_eq!(
            relay.snapshots.lock().unwrap()[2]["sessions"][0]["title"],
            ""
        );
        assert!(app.stop());
        drop(app);
        assert_eq!(*relay.removals.lock().unwrap(), 0);
        let (wake, _) = mpsc::channel();
        let mut app = App::open(paths.clone(), wake, Some(vault.clone()), |_| {
            panic!("unexpected auto refresh")
        })
        .unwrap();
        app.mobile.transport = Some(relay.clone());
        app.start();
        pump(&mut app);
        assert!(app.mobile.client.is_connected());
        assert!(app.activity.next.is_some());
        app.dispatch(Action::Wake).unwrap();
        assert!(app.next_refresh.is_none() && app.watch.is_none() && !app.services["codex"].busy());
        // A wake can recompute the local comparison without polling a provider.
        pump(&mut app);
        assert_eq!(app.analysis.as_ref().unwrap().data.usage.total(), 1200);
        command(&mut app, "phone-disconnect");
        assert!(app.activity.next.is_none());
        relay_event(&mut app);
        assert!(!Settings::load(&paths.root).unwrap().0.mobile_paired);
        assert_eq!(vault.load("mobile", "pairing"), Err(VaultError::Missing));
        assert!(app.stop());
        assert_eq!(*relay.removals.lock().unwrap(), 1);
    }
}

#[test]
fn cancelling_a_qr_revokes_an_unconsumed_grant_even_when_quitting() {
    for quit in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::<Memory>::default();
        let mut app = build(paths(&dir, Profile::Mac), vault.clone());
        let relay = Arc::<TestRelay>::default();
        offer(&mut app, relay.clone());
        let serial = app.render().request.unwrap().serial;
        app.mobile_tick();
        // Guarantee receipt before closing the QR sheet. If cancel wins
        // before transport there is no grant, and thus no DELETE to assert.
        let received = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(received, Completed::Phone(..)));
        app.post.send(received);
        if !quit {
            app.dispatch(Action::Reply(serial, Reply::Cancel)).unwrap();
            relay_event(&mut app);
            relay_event(&mut app);
        }
        assert!(app.stop());
        assert_eq!(*relay.removals.lock().unwrap(), 1);
        assert!(!app.prefs.mobile_paired && !app.mobile.client.is_connected());
        assert_eq!(vault.load("mobile", "pairing"), Err(VaultError::Missing));
        assert!(relay.snapshots.lock().unwrap().is_empty());
    }
}

#[test]
fn revoke_invalidates_an_already_queued_phone_projection_before_transport() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        let relay = Arc::<TestRelay>::default();
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        offer(&mut app, relay.clone());
        relay_event(&mut app);
        relay_event(&mut app);
        // Keep the snapshot waiting behind a deterministic queue barrier.
        app.network = Pool::new("paused", 1).unwrap();
        let (tx, rx) = mpsc::channel();
        app.network.submit(move || {
            let _ = rx.recv_timeout(Duration::from_secs(5));
        });
        app.mobile_tick();
        let old = app
            .services
            .get_mut("codex")
            .unwrap()
            .request(Reason::User, Cadence::Manual, 0)
            .unwrap();
        app.dispatch(Action::Disconnect("codex".into())).unwrap();
        let stale = sample(&providers::Request::new("codex", profile, &paths.home)).unwrap();
        app.complete(Completed::Limit(
            "codex".into(),
            old,
            Box::new(Ok(stale)),
            None,
        ))
        .unwrap();
        tx.send(()).unwrap();
        relay_event(&mut app);
        relay_event(&mut app);
        let snapshots = relay.snapshots.lock().unwrap();
        assert_eq!(snapshots.len(), 1);
        assert!(snapshots[0]["providers"].as_array().unwrap().is_empty());
        assert!(snapshots[0]["sessions"].as_array().unwrap().is_empty());
        let frame = app.render();
        assert!(frame.rings.is_empty() && frame.notification.is_none());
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
        assert!(app.stop());
    }
}

fn analytics_input(paths: &Paths) {
    use jiff::ToSpan;
    use serde_json::json;
    let folder = paths.codex.join("sessions");
    fs::create_dir_all(&folder).unwrap();
    let now = Timestamp::now().to_zoned(TimeZone::system());
    for (id, ago, model, cwd, n) in [
        ("s1", 0, "gpt-5.5", "alpha", 1000),
        ("s2", 3, "unknown-version", "alpha", 200),
        ("s3", 14, "gpt-5.4", "beta", 400),
        ("s4", 80, "gpt-5.4", "archive", 800),
    ] {
        let at = now.checked_sub(ago.days()).unwrap().timestamp().to_string();
        let meta = json!({"type":"session_meta","timestamp":at,"payload":{"id":id,"cwd":format!("/private/{cwd}"),"model":model}});
        let u = json!({"input_tokens":n,"cached_input_tokens":n/2,"output_tokens":0});
        let evt = json!({"type":"event_msg","timestamp":at,"payload":{"type":"token_count","info":{"last_token_usage":u,"total_token_usage":u}}});
        let mut data = format!("{meta}\n{evt}\n");
        if ago == 80 {
            let img = json!({"type":"response_item","timestamp":at,"payload":{"type":"message","role":"user","content":[{"type":"input_image","image_url":"data:image/png;base64,PRIVATEIMAGE"}]}});
            data.push_str(&format!("{img}\n"));
        }
        fs::write(folder.join(format!("{id}.jsonl")), data).unwrap();
    }
}

#[test]
fn cross_profile_ranges_costs_search_drill_down_and_retained_images() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        analytics_input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        for (range, total, nanos) in [
            ("7", 1200, 2_750_000),
            ("30", 1600, 3_300_000),
            ("all", 2400, 4_400_000),
        ] {
            command(&mut app, &format!("range/{range}"));
            pump(&mut app);
            let report = app.analysis.as_ref().unwrap();
            assert_eq!(report.data.usage.total(), total);
            assert_eq!(report.data.usage.cached, total / 2);
            assert_eq!(report.data.cost.excluded_tokens, 200);
            assert_eq!(report.data.cost.subtotal.unwrap().nanos(), nanos);
            assert_eq!(report.stats.images, 1);
            assert_eq!(report.buckets.iter().map(|b| b.tokens).sum::<i64>(), total);
            if range == "all" {
                assert!(report.buckets.iter().all(|b| b.label.len() == 7));
            } else {
                assert_eq!(report.buckets.len().to_string(), range);
            }
            let view = app.render();
            assert!(view.rows.iter().any(|r| r.detail.contains("partial")));
            assert!(
                view.rows
                    .iter()
                    .any(|r| r.title.contains("Images across") && r.detail == "1")
            );
            assert!(
                view.rows
                    .iter()
                    .any(|r| r.title == "unknown-version" && r.detail.contains("No pricing"))
            );
        }
        if app.paths.profile == Profile::Mac {
            command(&mut app, "usage/search/usage");
        }
        app.dispatch(Action::Search("alpha".into())).unwrap();
        command(&mut app, "dimension/project");
        pump(&mut app);
        let data = &app.analysis.as_ref().unwrap().data;
        assert_eq!(data.groups.len(), 1);
        assert_eq!(data.groups[0].label, "alpha");
        assert_eq!(data.groups[0].sessions, 2);
        assert_eq!(data.usage.total(), 1200);
        command(&mut app, "drill/0");
        pump(&mut app);
        let first = &app.analysis.as_ref().unwrap().data.groups[0];
        let platform = if profile == Profile::Mac {
            coderim_ingest::Platform::Mac
        } else {
            coderim_ingest::Platform::Windows
        };
        assert_eq!(
            first.key,
            coderim_ingest::session_key(Source::Codex, "s1", platform)
        );
        assert_ne!(first.key, "s1");
        command(&mut app, "drill/0");
        pump(&mut app);
        let data = &app.analysis.as_ref().unwrap().data;
        assert_eq!(data.usage.total(), 1000);
        assert_eq!(data.cost.excluded_tokens, 0);
        assert_eq!(data.groups[0].key, "gpt-5.5");
        command(&mut app, "reset-filter");
        command(&mut app, "dimension/role");
        pump(&mut app);
        assert_eq!(app.analysis.as_ref().unwrap().data.groups[0].key, "main");
        command(&mut app, "cost");
        command(&mut app, "images");
        let rows = app.render().rows;
        assert!(
            !rows
                .iter()
                .any(|r| r.title.contains("Images across") || r.detail.contains("USD "))
        );
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        let diagnostic = app.render();
        assert!(
            diagnostic
                .rows
                .iter()
                .any(|r| r.detail.contains("4 events"))
        );
        assert!(app.stop());
        let bytes = fs::read(paths.db(Source::Codex)).unwrap();
        assert!(!bytes.windows(12).any(|b| b == b"PRIVATEIMAGE"));
    }
}

#[test]
fn local_and_account_sources_are_separate_and_old_profile_replies_cannot_reappear() {
    use coderim_runtime::refresh::AccountHistory;
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        app.prefs.compact = false;
        app.prefs.save(&app.paths.root).unwrap();
        let data = AccountHistory {
            daily: Vec::new(),
            measured: Timestamp::now(),
            as_of: "2026-11-24".parse().unwrap(),
            today: 22,
            week: 555,
            month: 777,
            all: 999_999,
        };
        let scope = "a".repeat(64);
        command(&mut app, "history-consent");
        let ticket = app.services.get_mut("codex").unwrap().account_job.begin();
        app.complete(Completed::History(
            ticket,
            Ok((data.clone(), scope.clone())),
        ))
        .unwrap();
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        pump(&mut app);
        let rows = app.render().rows;
        for value in ["2026-11-24", "555 / 777 / 999,999", "1,200"] {
            assert!(rows.iter().any(|r| r.detail == value), "{value}");
        }
        for label in ["Latest event", "Periods as of"] {
            assert!(rows.iter().any(|r| r.title == label && r.detail != "—"));
        }
        let before = fs::read(&paths.snapshot).unwrap();
        assert!(!String::from_utf8_lossy(&before).contains("999999"));
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        assert!(
            app.render()
                .rows
                .iter()
                .any(|r| r.title == "CLI snapshot exported" && r.detail != "—")
        );
        app.dispatch(Action::SelectProvider("codex".into()))
            .unwrap();
        let frame = app.render();
        assert!(
            frame
                .rows
                .iter()
                .any(|r| r.title == "Account limits · measured" && r.detail.contains("Ready"))
        );
        assert!(
            frame.rings[0]
                .details
                .iter()
                .any(|line| line.contains("Private plan"))
        );
        let old = app.services.get_mut("codex").unwrap().account_job.begin();
        command(&mut app, "history-consent");
        app.complete(Completed::History(old, Ok((data, scope))))
            .unwrap();
        assert!(app.services["codex"].account.is_none());
        assert_eq!(fs::read(&paths.snapshot).unwrap(), before);
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        assert!(!rendered(&app).contains("999,999"));
        assert!(app.stop());
    }
}

#[test]
fn completion_target_is_stable_after_reordering_and_falls_back_to_local_usage() {
    use coderim_runtime::activity::{Phase, Session, Snapshot as Activity};
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    input(&paths);
    let mut app = build(paths, Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    assert!(app.accounts.visible && app.section == Section::Providers);
    command(&mut app, "completion");
    let target = "bed73309-1440-4ad5-b292-756fe06baa7f";
    for (index, phase) in [Phase::Running, Phase::Waiting, Phase::Running, Phase::Done]
        .into_iter()
        .enumerate()
    {
        let ticket = app.activity.job.begin();
        let item = Session {
            id: target.into(),
            key: "first".into(),
            provider: "codex",
            title: "Selected".into(),
            phase,
            since_ms: index as i64,
            ..Session::default()
        };
        app.apply_activity(
            ticket,
            Activity {
                sessions: vec![item],
                ..Activity::default()
            },
        );
        if matches!(phase, Phase::Waiting | Phase::Done) {
            let notification = app.render().notification.unwrap();
            assert_eq!(notification.activity, Some(notification.serial));
            assert_eq!(
                matches!(notification.sound, NotificationSound::NeedsInput(_)),
                index == 1
            );
            assert_eq!(app.render().expand_serial, Some(notification.serial));
        }
    }
    let serial = app.notice.as_ref().unwrap().serial;
    app.activity.current = Activity::default();
    app.dispatch(Action::FocusSession(serial)).unwrap();
    let request = app.render().request.unwrap();
    assert_eq!(
        request.effect,
        Effect::Open(format!("codex://threads/{target}"))
    );
    app.dispatch(Action::Reply(request.serial, Reply::Failed))
        .unwrap();
    assert_eq!(app.section, Section::Usage);
    assert_eq!(app.selection.session.as_deref(), Some("first"));
    let opened = app.render().request.unwrap();
    assert_eq!(opened.effect, Effect::ShowSettings);
    app.dispatch(Action::Reply(opened.serial, Reply::Success))
        .unwrap();
    command(&mut app, "sessions");
    app.dispatch(Action::FocusSession(serial)).unwrap();
    assert!(app.render().request.is_none());
    assert!(app.stop());
}

fn legacy_history(home: &std::path::Path, profile: Profile) -> PathBuf {
    let dir = home.join("legacy");
    fs::create_dir(&dir).unwrap();
    if profile == Profile::Windows {
        let db = rusqlite::Connection::open(dir.join("usage.sqlite")).unwrap();
        db.execute_batch(include_str!(
            "../../../../compat/baseline/windows/usage.sql"
        ))
        .unwrap();
        fs::write(dir.join("settings.json"),br#"{"EnabledProviders":["claude","codex"],"WeekStart":0,"Visibility":2,"AlertsEnabled":true,"MutedAlertProviders":["codex"]}"#).unwrap();
    } else {
        for (name, rows) in [
            (
                "CodexMeter.sqlite",
                include_str!("../../../../compat/baseline/macos/codex.sql"),
            ),
            (
                "Claude.sqlite",
                include_str!("../../../../compat/baseline/macos/claude.sql"),
            ),
        ] {
            let db = rusqlite::Connection::open(dir.join(name)).unwrap();
            db.execute_batch(include_str!("../../../../compat/baseline/macos/schema.sql"))
                .unwrap();
            db.execute_batch(rows).unwrap();
        }
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
            <key>notchSelectedProviders</key><string>codex,claude</string>
            <key>notchProviderOrder</key><string>claude,codex</string>
            <key>weekStart</key><integer>1</integer>
            <key>showEdgeNotch</key><false/>
            <key>notchThresholdAlerts</key><true/>
            <key>notchMutedAlertProviders</key><string>codex</string>
        </dict></plist>"#;
        fs::write(dir.join("dev.codexmeter.CodexMeter.plist"), xml).unwrap();
    }
    dir
}
fn select_original(app: &mut App, folder: &std::path::Path) {
    command(app, "import");
    let serial = app.render().request.unwrap().serial;
    app.dispatch(Action::Reply(
        serial,
        Reply::Text(folder.display().to_string()),
    ))
    .unwrap();
    pump(app);
    assert!(app.transfer.review.is_some(), "{}", app.banner);
    let rows = app.render().rows;
    assert!(rows.iter().any(|x| x.title.contains("migration preview")));
    assert!(rows.iter().any(|x| x.title.contains("Activate verified")));
}
#[test]
fn app_preview_cancel_apply_reopen_and_revert_for_both_legacy_installations() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let original = legacy_history(dir.path(), profile);
        let data = original.join(if profile == Profile::Mac {
            "CodexMeter.sqlite"
        } else {
            "usage.sqlite"
        });
        let source = fs::read(&data).unwrap();
        let active = paths.root.join(coderim_migration::ACTIVE);
        let mut app = build(paths.clone(), Arc::default());
        app.fetch = |_| panic!("migration should not contact a service");
        let before = app.prefs.clone();
        select_original(&mut app, &original);
        assert!(history::exclusive(&paths.root).is_err());
        command(&mut app, "import-cancel");
        assert!(!active.exists());
        assert_eq!(before, app.prefs);
        select_original(&mut app, &original);
        command(&mut app, "import-apply");
        pump(&mut app);
        assert!(active.exists(), "{}", app.banner);
        assert_eq!(app.prefs.ordered, ["claude", "codex"]);
        assert!(app.prefs.monitors["codex"].muted);
        assert!(!app.prefs.visible && !app.prefs.thresholds && !app.prefs.completion);
        assert_eq!(app.prefs.week, WeekStart::Sunday);
        assert!(app.prefs.monitors.values().all(|v| v.paused));
        app.dispatch(Action::Wake).unwrap();
        assert!(app.services.values().all(|s| !s.busy()));
        let snapshot = contract::read_snapshot(&paths.snapshot, profile).unwrap();
        let row = &snapshot.providers[1];
        assert_eq!(row.id, "codex");
        let expected = if profile == Profile::Mac { 1577 } else { 1780 };
        assert_eq!(
            row.local_usage.as_ref().unwrap().totals[&Period::AllTime].total(),
            expected
        );
        assert!(app.stop());
        drop(app);
        let mut app = build(paths.clone(), Arc::default());
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        command(&mut app, "import-read");
        pump(&mut app);
        assert_eq!(app.transfer.recovered.as_ref().unwrap().len(), 2);
        command(&mut app, "import-rollback");
        command(&mut app, "confirm");
        pump(&mut app);
        assert!(!active.exists(), "{}", app.banner);
        assert!(app.prefs.ordered.is_empty() && app.services.is_empty());
        assert_eq!(source, fs::read(&data).unwrap());
        let copies = coderim_migration::recoveries(&app.lock).unwrap();
        assert_eq!(copies.len(), 1);
        let retired = paths.root.join(&copies[0].id);
        assert!(retired.join(coderim_migration::ACTIVE).is_dir());
        select_original(&mut app, &original);
        command(&mut app, "import-apply");
        pump(&mut app);
        command(&mut app, "clear/codex");
        command(&mut app, "confirm");
        pump(&mut app);
        assert!(!retired.exists());
        assert!(coderim_migration::recoveries(&app.lock).unwrap().is_empty());
        assert_eq!(source, fs::read(data).unwrap());
        assert!(app.stop());
    }
}

#[test]
fn migration_rechecks_preferences_after_the_user_review_and_never_restores_cleared_records() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Windows);
    let original = legacy_history(dir.path(), Profile::Windows);
    let active = paths.root.join(coderim_migration::ACTIVE);
    let mut app = build(paths.clone(), Arc::default());
    app.prefs.save(&paths.root).unwrap();
    select_original(&mut app, &original);
    fs::write(
        original.join("settings.json"),
        br#"{"EnabledProviders":["codex","claude"]}"#,
    )
    .unwrap();
    command(&mut app, "import-apply");
    pump(&mut app);
    assert!(!active.exists() && app.banner.contains("changed"));
    select_original(&mut app, &original);
    command(&mut app, "import-apply");
    pump(&mut app);
    assert!(app.prefs.monitors["codex"].paused);
    command(&mut app, "clear/codex");
    command(&mut app, "confirm");
    pump(&mut app);
    command(&mut app, "import-rollback");
    command(&mut app, "confirm");
    pump(&mut app);
    assert!(active.exists() && app.banner.contains("read-only"));
    command(&mut app, "import-read");
    pump(&mut app);
    let local = app
        .transfer
        .recovered
        .as_ref()
        .unwrap()
        .iter()
        .find(|v| v.id == "codex")
        .unwrap()
        .local_usage
        .as_ref()
        .unwrap();
    assert_eq!(local.totals[&Period::AllTime].total(), 0);
    assert!(app.stop());
}

#[test]
fn selected_profile_logs_are_collected_without_mutating_the_default_folder() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let first = input(&paths);
    let copy = fs::read_to_string(&first).unwrap();
    let second = dir.path().join("profile");
    let sessions = second.join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    fs::write(
        sessions.join("session.jsonl"),
        copy.replace("session-one", "other-session"),
    )
    .unwrap();
    fs::write(second.join("identity.mock"), "b-profile").unwrap();
    let vault = Arc::<Memory>::default();
    let mut app = build(paths.clone(), vault.clone());
    app.probe = probe_fixture;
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
    let switch = format!(
        "account-monitor/{}",
        app.prefs.monitors["codex"].accounts[0]
    );
    command(&mut app, &switch);
    pump(&mut app);
    command(&mut app, "account-confirm");
    pump(&mut app);
    assert_eq!(app.observed_paths(Source::Codex).unwrap().codex, second);
    assert_eq!(app.stats["codex"].events, 2);
    let total = app.services["codex"]
        .provider
        .local_usage
        .as_ref()
        .unwrap()
        .totals[&Period::AllTime]
        .total();
    assert_eq!(total, 2400);
    assert_eq!(fs::read_to_string(first).unwrap(), copy);
    assert!(app.stop());
    drop(app);
    let mut restored = build(paths, vault);
    pump(&mut restored);
    assert_eq!(
        restored.observed_paths(Source::Codex).unwrap().codex,
        second
    );
    assert!(restored.stop());
}

#[test]
fn every_catalog_setting_reaches_the_vault_with_sensitive_input_masked() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let vault = Arc::<Memory>::default();
        let mut app = build(paths.clone(), vault.clone());
        for provider in contract::catalog() {
            let id = &provider.id;
            app.dispatch(Action::SelectProvider(id.clone())).unwrap();
            if profile == Profile::Mac && id == "codex" {
                command(&mut app, "expand/connection");
            }
            let screen = app.render();
            // The local setup guide describes quota prerequisites only.
            // Device-only collection must be reachable without following it.
            let local = profile == Profile::Mac && local_source(id).is_some();
            assert!(
                screen.rows.iter().any(|row| row.detail == provider.guide
                    && if local {
                        row.action == Some(Action::Connect(id.clone()))
                    } else {
                        row.title == provider.display_name()
                    }),
                "{id}"
            );
            let mut fields = provider.fields.iter().collect::<Vec<_>>();
            fields.sort_by_key(|k| !providers::connection::destination(id, k));
            let mut entered = BTreeMap::new();
            for field in fields {
                let key = format!("set/{field}");
                assert!(
                    screen
                        .rows
                        .iter()
                        .any(|row| row.action == Some(Action::Command(key.clone()))),
                    "{id} {field}"
                );
                command(&mut app, &key);
                let request = app.render().request.unwrap();
                let secret = match request.effect {
                    Effect::Input { secret, .. } => secret,
                    Effect::ChoosePath {
                        directory: false, ..
                    } if profile == Profile::Mac
                        && matches!(field.as_str(), "quota_file" | "cost_file" | "codex_path") =>
                    {
                        false
                    }
                    _ => panic!("{id} {field}"),
                };
                if [
                    "key",
                    "token",
                    "csrf",
                    "credential",
                    "account",
                    "user",
                    "device",
                    "endpoint",
                    "oauth_client",
                ]
                .iter()
                .any(|s| field.contains(s))
                {
                    assert!(secret, "unmasked {id} {field}");
                }
                let value = connections::sample_input(id, field);
                app.dispatch(Action::Reply(request.serial, Reply::Text(value.clone())))
                    .unwrap();
                assert_eq!(vault.load(id, field).unwrap(), value);
                assert!(!rendered(&app).contains("sample-private-value"));
                if !field.starts_with("oauth_client_") {
                    entered.insert(field.clone(), value);
                }
            }
            if !provider.fields.is_empty() {
                let monitor = &app.prefs.monitors[id];
                assert_eq!(vault.config(id, monitor).unwrap(), entered, "{id}");
            }
        }
        assert!(
            !fs::read_to_string(paths.root.join("preferences.json"))
                .unwrap()
                .contains("sample-private-value")
        );
        assert!(app.services.is_empty());
        assert!(app.stop());
    }
}

#[test]
fn payment_consent_is_one_use_and_never_applies_to_bulk_refresh_or_relaunch() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static REQUESTS: AtomicUsize = AtomicUsize::new(0);
    fn check(request: &providers::Request) -> std::result::Result<Provider, Failure> {
        assert!(request.allow_paid);
        REQUESTS.fetch_add(1, Ordering::SeqCst);
        sample(request)
    }
    let mut seen = 0;
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let mut app = build(paths.clone(), Arc::default());
        app.fetch = check;
        app.prefs.cadence = Cadence::Automatic;
        app.prefs.save(&app.paths.root).unwrap();
        for item in contract::catalog().iter().filter(|p| p.paid) {
            let id = &item.id;
            app.dispatch(Action::SelectProvider(id.clone())).unwrap();
            command(&mut app, "paid");
            command(&mut app, "confirm");
            app.dispatch(Action::Connect(id.clone())).unwrap();
            assert!(
                app.render()
                    .rows
                    .iter()
                    .any(|r| r.action == Some(Action::Command("paid".into())))
            );
            command(&mut app, "paid");
            app.dispatch(Action::Refresh).unwrap();
            command(&mut app, "confirm");
            pump(&mut app);
            assert_eq!(REQUESTS.load(Ordering::SeqCst), seen);
            command(&mut app, "paid");
            command(&mut app, "confirm");
            pump(&mut app);
            seen += 1;
            assert_eq!(REQUESTS.load(Ordering::SeqCst), seen);
            command(&mut app, "confirm");
            app.dispatch(Action::Refresh).unwrap();
            app.dispatch(Action::Wake).unwrap();
            command(&mut app, "retry");
            pump(&mut app);
            assert_eq!(app.services[id].provider.limits.state, State::Ready);
            assert_eq!(REQUESTS.load(Ordering::SeqCst), seen);
        }
        assert!(
            !fs::read_to_string(paths.root.join("preferences.json"))
                .unwrap()
                .contains("allow_paid")
        );
        assert!(app.stop());
        drop(app);
        let mut app = build(paths, Arc::default());
        app.fetch = check;
        app.dispatch(Action::Refresh).unwrap();
        pump(&mut app);
        assert_eq!(REQUESTS.load(Ordering::SeqCst), seen);
        assert!(app.stop());
    }
    assert_eq!(seen, 6);
}

#[test]
fn every_saved_id_round_trips_between_app_picker_and_phone_filter() {
    use coderim_mobile::{Preference, ProviderOption, Snapshot as Mobile};
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = build(paths(&dir, profile), Arc::default());
        let picker = app.render();
        let rows = contract::catalog()
            .iter()
            .map(|d| {
                assert!(picker.rows.iter().any(|r| r.title == d.display_name()
                    && r.action == Some(Action::SelectProvider(d.id.clone()))));
                let mut row = sample(&providers::Request::new(&d.id, profile, dir.path())).unwrap();
                row.name = d.display_name().to_string();
                row
            })
            .collect();
        let now = Timestamp::now();
        let source = Snapshot {
            generated_at: now,
            providers: rows,
        };
        let mobile = Mobile::project(&source, profile, &[], false, now, &TimeZone::UTC);
        let choices: Vec<_> = mobile
            .providers
            .into_iter()
            .map(|p| ProviderOption {
                id: p.id,
                name: p.name,
                is_pinned: None,
                phase: None,
            })
            .collect();
        assert_eq!(choices.len(), 70);
        for (row, d) in choices.iter().zip(contract::catalog()) {
            assert_eq!(row.id, d.id);
            assert_eq!(row.name, d.display_name());
            let selected = Preference::default()
                .toggle(&choices, &row.id, false)
                .unwrap();
            assert!(!selected.includes(&row.id));
            assert_eq!(selected.provider_ids.len(), 69);
            let restored = selected.toggle(&choices, &row.id, true).unwrap();
            assert!(restored.includes(&d.id));
        }
        for (query, id) in [
            ("gemini cli", "gemini-cli"),
            ("antigravity", "gemini"),
            ("OpenCode Go", "opencode"),
            ("OpenCode Zen", "opencode-zen"),
        ] {
            app.dispatch(Action::Search(query.into())).unwrap();
            let found = app.render();
            assert_eq!(found.rows.len(), 1);
            assert_eq!(
                found.rows[0].action,
                Some(Action::SelectProvider(id.into()))
            );
        }
        assert!(app.stop());
    }
}

#[test]
fn power_loss_after_revert_move_reopens_without_stale_cli_or_replacing_user_edits() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let source = legacy_history(dir.path(), profile);
        let mut app = build(paths.clone(), Arc::default());
        let before = app.prefs.clone();
        select_original(&mut app, &source);
        command(&mut app, "import-apply");
        pump(&mut app);
        assert!(!app.prefs.visible);
        app.prefs.size = coderim_presentation::Size::Large;
        app.prefs.mobile_name = "Example device".into();
        app.prefs.save(&paths.root).unwrap();
        let previous = paths.root.join("records/previous-settings.json");
        let prev = fs::read_to_string(&previous).unwrap();
        assert!(!prev.contains("namespace") && !prev.contains("mobile_name"));
        assert!(app.stop());
        drop(app);
        let lock = history::exclusive(&paths.root).unwrap();
        let folder = coderim_migration::rollback_with(&lock, true, || Ok(())).unwrap();
        assert!(coderim_migration::recoveries(&lock).unwrap()[0].pending);
        drop(lock);
        let mut resumed = build(paths.clone(), Arc::default());
        assert!(resumed.prefs.ordered.is_empty());
        assert!(resumed.services.is_empty());
        assert_eq!(resumed.prefs.visible, before.visible);
        assert_eq!(resumed.prefs.week, before.week);
        assert_eq!(resumed.prefs.size, coderim_presentation::Size::Large);
        assert_eq!(resumed.prefs.mobile_name, "Example device");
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
        assert!(folder.join("records").is_dir());
        resumed
            .dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        let copy = resumed
            .render()
            .rows
            .into_iter()
            .find(|r| r.title == "Inactive recovery copy")
            .unwrap();
        assert!(copy.detail.contains("Deletes"));
        command(&mut resumed, "import-purge");
        command(&mut resumed, "cancel");
        assert!(folder.exists());
        command(&mut resumed, "import-purge");
        command(&mut resumed, "confirm");
        pump(&mut resumed);
        assert!(!folder.exists());
        assert!(resumed.stop());
    }
}

fn save_input(app: &mut App, key: &str, value: &str) {
    command(app, &format!("set/{key}"));
    let request = app.render().request.unwrap();
    assert!(matches!(request.effect, Effect::Input { secret: true, .. }));
    app.dispatch(Action::Reply(request.serial, Reply::Text(value.into())))
        .unwrap();
}

fn show_device_code(app: &mut App) -> Ticket {
    let ticket = app.prepare_sign_in("copilot").unwrap();
    let prompt = coderim_runtime::signin::Prompt {
        url: "https://github.com/login/device".into(),
        code: Some("X1YZ-2345".into()),
        expires_in: 900,
    };
    app.complete(Completed::SignIn(signin::Update::Browser(
        ticket.clone(),
        prompt,
    )))
    .unwrap();
    let frame = app.render();
    assert!(frame.rows.iter().any(|r| r.detail == "X1YZ-2345"));
    assert!(!format!("{frame:?}").contains("X1YZ-2345"));
    let request = frame.request.unwrap();
    assert_eq!(
        request.effect,
        Effect::Open("https://github.com/login/device".into())
    );
    ticket
}

#[test]
fn interactive_sign_in_requires_consent_and_keeps_registration_out_of_service_requests() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::<Memory>::default();
        let mut app = build(paths(&dir, profile), vault.clone());
        assert!(!app.can_sign_in("copilot"));
        for id in ["gemini", "gemini-cli", "copilot"] {
            app.dispatch(Action::SelectProvider(id.into())).unwrap();
            command(&mut app, "signin");
            assert!(app.pending.is_none());
            save_input(&mut app, "oauth_client_id", "not a valid registration");
            if id != "copilot" {
                save_input(&mut app, "oauth_client_secret", "sample-private-client");
            }
            assert!(app.can_sign_in(id));
            command(&mut app, "signin");
            assert!(matches!(app.pending, Some(Pending::SignIn(_))));
            let consent = rendered(&app);
            if id == "copilot" {
                assert!(consent.contains("read:user"));
            } else {
                assert!(
                    consent.contains("cloud-platform") && consent.contains("delete Cloud data")
                );
            }
            assert!(!app.signin.job.busy());
            command(&mut app, "cancel");
            assert!(!app.signin.job.busy());
            command(&mut app, "signin");
            command(&mut app, "confirm");
            assert!(app.signin.job.busy());
            // Invalid registration fails before the network transport is created.
            pump(&mut app);
            assert!(app.banner.contains("OAuth"));
            assert!(
                vault
                    .config(id, &app.prefs.monitors[id])
                    .unwrap()
                    .is_empty()
            );
            assert!(app.render().request.is_none());
        }
        let ticket = show_device_code(&mut app);
        let serial = app.render().request.unwrap().serial;
        app.dispatch(Action::Reply(serial, Reply::Success)).unwrap();
        assert!(rendered(&app).contains("X1YZ-2345"));
        app.complete(Completed::SignIn(signin::Update::Finished(
            ticket.clone(),
            Ok("approved-fixture".into()),
        )))
        .unwrap();
        app.complete(Completed::SignIn(signin::Update::Finished(
            ticket,
            Ok("replay".into()),
        )))
        .unwrap();
        let cfg = vault
            .config("copilot", &app.prefs.monitors["copilot"])
            .unwrap();
        assert_eq!(
            cfg,
            BTreeMap::from([("token".into(), "approved-fixture".into())])
        );
        let prefs = fs::read_to_string(app.paths.root.join("preferences.json")).unwrap();
        for value in [
            "sample-private-client",
            "approved-fixture",
            "X1YZ-2345",
            "not a valid registration",
        ] {
            assert!(!prefs.contains(value));
            assert!(!rendered(&app).contains(value));
        }
        assert!(app.stop());
    }
}

#[test]
fn cancelled_failed_and_stale_sign_ins_preserve_the_previous_token() {
    use coderim_runtime::signin::Error;
    for case in 0..9 {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::<Memory>::default();
        let mut app = build(paths(&dir, Profile::Mac), vault.clone());
        app.dispatch(Action::SelectProvider("copilot".into()))
            .unwrap();
        save_input(&mut app, "token", "previous");
        save_input(&mut app, "oauth_client_id", "client");
        let ticket = show_device_code(&mut app);
        let serial = app.render().request.unwrap().serial;
        let mut result = Ok("late".into());
        match case {
            0 => app.dispatch(Action::OpenSection(Section::General)).unwrap(),
            1 => app
                .dispatch(Action::SelectProvider("gemini".into()))
                .unwrap(),
            2 => app.dispatch(Action::Reply(serial, Reply::Failed)).unwrap(),
            3 => command(&mut app, "signin-cancel"),
            4 => result = Err(Error::Expired),
            5 => result = Err(Error::Declined),
            6 => {
                let mut settings = app.prefs.clone();
                settings.ko = !settings.ko;
                settings.save(&app.paths.root).unwrap()
            }
            7 => {
                app.prefs.monitor("copilot").unwrap().revision = opaque_id().unwrap();
            }
            _ => app.dispatch(Action::Disconnect("copilot".into())).unwrap(),
        }
        app.complete(Completed::SignIn(signin::Update::Finished(ticket, result)))
            .unwrap();
        assert!(!app.signin.job.busy());
        assert!(app.render().request.is_none());
        assert!(!rendered(&app).contains("X1YZ-2345"));
        assert_eq!(vault.load("copilot", "token").unwrap(), "previous");
        assert!(app.stop());
    }
}

mod account_switch;
mod recovery_alerts;
mod transitions;

mod rebuild;
