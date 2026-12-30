use super::*;
use crate::engine::accounts::official::{
    Binding, Driver, Id, Run, SavedSwitch, SwitchError, SwitchResult,
};
use coderim_presentation::focus::Process;
use coderim_runtime::accounts::Account;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, Sender, channel};

struct QuitPause {
    after_request: bool,
    entered: Sender<()>,
    resume: Receiver<()>,
}

impl QuitPause {
    fn wait(&self) {
        self.entered.send(()).unwrap();
        self.resume.recv_timeout(Duration::from_secs(5)).unwrap();
    }
}

struct Fake {
    running: AtomicBool,
    active: AtomicBool,
    refuse: bool,
    identity: &'static str,
    journal: Mutex<Vec<&'static str>>,
    pause: Mutex<Option<QuitPause>>,
}

fn fixture_id(folder: &Path) -> Option<Id> {
    let data = fs::read(folder.join("identity.mock")).ok()?;
    Some([*data.first()?; 32])
}

impl Driver for Fake {
    fn tool(&self, _: &providers::Request, _: &Path) -> Option<PathBuf> {
        Some("/test-only".into())
    }
    fn desktop(&self) -> Result<Option<(PathBuf, Process)>> {
        Ok(self.running.load(SeqCst).then(|| {
            (
                "/synthetic".into(),
                Process {
                    pid: 1,
                    parent: 0,
                    started_us: 2,
                },
            )
        }))
    }
    fn close(&self, _: &Path, _: Process, request: &Ticket, cleanup: &Ticket) -> bool {
        let pause = self.pause.lock().unwrap().take();
        if let Some(pause) = pause.as_ref().filter(|p| !p.after_request) {
            pause.wait();
        }
        if !request.active() {
            return false;
        }
        self.journal.lock().unwrap().push("close");
        if self.refuse {
            return false;
        }
        if let Some(pause) = pause.filter(|p| p.after_request) {
            pause.wait();
        }
        self.running.swap(false, SeqCst) && cleanup.active()
    }
    fn reopen(&self, _: &Path) -> bool {
        self.journal.lock().unwrap().push("reopen");
        !self.running.swap(true, SeqCst)
    }
    fn stopped(&self, _: &str) -> bool {
        !self.active.load(SeqCst)
    }
    fn inspect_saved(
        &self,
        _: &providers::Request,
        current: &Path,
        previous: Option<&Account>,
        target: &Account,
    ) -> SwitchResult<Binding> {
        let binding = Binding {
            previous: fixture_id(current),
            selected: fixture_id(&target.folder).ok_or(SwitchError::Invalid)?,
        };
        assert_eq!(binding.previous.is_some(), previous.is_some());
        Ok(binding)
    }
    fn matches_saved(&self, current: &Path, expected: Option<Id>) -> bool {
        fixture_id(current) == expected
    }
    fn switch_saved(&self, job: SavedSwitch<'_>) -> SwitchResult<()> {
        self.journal.lock().unwrap().push("switch");
        if self.identity == "wait" {
            let deadline = Instant::now() + Duration::from_secs(5);
            while (job.valid)() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
            return Err(SwitchError::Changed);
        }
        if self.identity.is_empty()
            || !(job.valid)()
            || fixture_id(job.current) != job.binding.previous
            || fixture_id(job.target) != Some(job.binding.selected)
        {
            return Err(SwitchError::Changed);
        }
        if let Some(backup) = job.backup {
            fs::copy(
                job.current.join("identity.mock"),
                backup.join("identity.mock"),
            )
            .unwrap();
            if !(job.saved)() {
                return Err(SwitchError::Backup);
            }
        }
        if self.identity == "c-other" {
            fs::write(job.current.join("identity.mock"), self.identity).unwrap();
        } else {
            fs::copy(
                job.target.join("identity.mock"),
                job.current.join("identity.mock"),
            )
            .unwrap();
        }
        Ok(())
    }
    fn login(&self, run: &Run<'_>, ticket: &Ticket) -> bool {
        self.journal.lock().unwrap().push("login");
        assert_eq!(run.program, Path::new("/test-only"));
        if self.identity == "wait" {
            let deadline = Instant::now() + Duration::from_secs(5);
            while ticket.active() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
            return false;
        }
        if self.identity.is_empty() {
            return false;
        }
        fs::write(run.folder.join("identity.mock"), self.identity).unwrap();
        true
    }
}

fn setup(id: &str, running: bool, refuse: bool, identity: &'static str) -> (Trial, Arc<Fake>) {
    let mut trial = trial_at(Profile::Mac, id, true);
    let driver = Arc::new(Fake {
        running: AtomicBool::new(running),
        active: AtomicBool::new(false),
        refuse,
        identity,
        journal: Mutex::default(),
        pause: Mutex::default(),
    });
    trial.app.official = driver.clone();
    if id == "claude" {
        trial.switch = trial.switch.replace("account-switch", "account-login");
    }
    (trial, driver)
}
fn review(trial: &mut Trial) {
    if !can(&trial.app, &trial.switch) {
        let more = trial.switch.replace("account-login", "account-more");
        assert!(can(&trial.app, &more));
        command(&mut trial.app, &more);
    }
    assert!(can(&trial.app, &trial.switch));
    command(&mut trial.app, &trial.switch);
    pump(&mut trial.app);
}
fn confirm(trial: &mut Trial) {
    assert!(can(&trial.app, "account-login-confirm"));
    command(&mut trial.app, "account-login-confirm");
    pump(&mut trial.app);
}

#[test]
fn use_saved_codex_or_interactive_claude_only_after_review_and_preserve_local_data() {
    for (id, running) in [("codex", true), ("codex", false), ("claude", false)] {
        let (mut trial, driver) = setup(id, running, false, "b-next");
        if id == "codex" {
            // SQLite compares sub-millisecond event times against an exact
            // whole-millisecond cutoff. Seed an event strictly before it.
            let path = input(&trial.app.paths);
            let data = fs::read_to_string(&path).unwrap();
            let (meta, line) = data.trim_end().split_once('\n').unwrap();
            let mut event: serde_json::Value = serde_json::from_str(line).unwrap();
            event["timestamp"] = (Timestamp::now() - Duration::from_secs(1))
                .to_string()
                .into();
            fs::write(path, format!("{meta}\n{event}\n")).unwrap();
            trial.app.refresh(id, Reason::User);
            pump(&mut trial.app);
        }
        let before = trial.app.prefs.clone();
        let totals = |app: &App| {
            app.services[id]
                .provider
                .local_usage
                .as_ref()
                .map(|v| v.totals.clone())
        };
        let original = totals(&trial.app);
        if id == "codex" {
            assert_eq!(original.as_ref().unwrap()[&Period::AllTime].total(), 1200);
        }
        review(&mut trial);
        let view = rendered(&trial.app);
        assert!(
            view.contains("Fixture team A") && view.contains("Fixture team B"),
            "{id}: {}",
            trial.app.render().status
        );
        if id == "claude" {
            assert!(view.contains("Claude Desktop"));
        }
        if running {
            assert!(view.contains("Quit Codex and switch"));
        }
        assert!(driver.journal.lock().unwrap().is_empty());
        assert_eq!(trial.app.prefs, before);
        confirm(&mut trial);
        let expected = if running {
            vec!["close", "switch", "reopen"]
        } else if id == "codex" {
            vec!["switch"]
        } else {
            vec!["login"]
        };
        assert_eq!(*driver.journal.lock().unwrap(), expected);
        assert_eq!(
            fs::read_to_string(trial.current.join("identity.mock")).unwrap(),
            "b-next"
        );
        assert_ne!(
            before.monitors[id].revision,
            trial.app.prefs.monitors[id].revision
        );
        assert!(trial.app.prefs.monitors[id].selected.is_none());
        assert!(trial.app.prefs.allows_limits(id));
        assert_eq!(totals(&trial.app), original);
        assert!(trial.app.stop());
    }
}

#[test]
fn quit_refusal_busy_session_changed_identity_and_cancellation_leave_default_untouched() {
    for case in ["refuse", "busy", "changed", "cancel"] {
        let id = if case == "busy" { "claude" } else { "codex" };
        let (mut trial, driver) = setup(id, id == "codex", case == "refuse", "b-next");
        let before = trial.app.prefs.clone();
        review(&mut trial);
        match case {
            "busy" => driver.active.store(true, SeqCst),
            "changed" => fs::write(trial.target.join("identity.mock"), "c-target").unwrap(),
            "cancel" => command(&mut trial.app, "account-cancel"),
            _ => {}
        }
        command(&mut trial.app, "account-login-confirm");
        pump(&mut trial.app);
        assert!(
            driver
                .journal
                .lock()
                .unwrap()
                .iter()
                .all(|s| !matches!(*s, "login" | "switch"))
        );
        assert_eq!(trial.app.prefs, before);
        assert_eq!(
            fs::read_to_string(trial.current.join("identity.mock")).unwrap(),
            "a-current"
        );
        assert!(trial.app.stop());
    }
}

#[test]
fn wrong_workspace_stays_paused_cancelled_signin_reopens_only_verified_original() {
    for identity in ["c-other", ""] {
        let (mut trial, driver) = setup("codex", true, false, identity);
        review(&mut trial);
        confirm(&mut trial);
        assert_eq!(driver.running.load(SeqCst), identity.is_empty());
        assert_eq!(trial.app.prefs.allows_limits("codex"), identity.is_empty());
        if !identity.is_empty() {
            assert!(
                trial.app.services["codex"]
                    .provider
                    .limits
                    .windows
                    .is_empty()
            );
            assert!(trial.app.render().status.contains("Sign-in needs review"));
        }
        assert!(trial.app.stop());
    }
}

#[test]
fn add_account_creates_a_private_profile_without_asking_for_a_path() {
    for id in ["claude", "codex"] {
        let (mut trial, driver) = setup(id, true, false, "c-extra");
        let app = &mut trial.app;
        let default = app.prefs.monitors[id].selected.clone();
        let parent = app
            .paths
            .root
            .parent()
            .unwrap()
            .canonicalize()
            .unwrap()
            .join("CodeRim Profiles");
        command(app, "account-new");
        assert!(app.render().request.is_none());
        assert!(app.accounts.job.busy());
        command(app, "account-new"); // Ignore a second click in flight.
        pump(app);
        assert_eq!(*driver.journal.lock().unwrap(), ["login"]);
        assert_eq!(app.prefs.monitors[id].selected, default);
        let keys = &app.prefs.monitors[id].accounts;
        assert_eq!(keys.len(), 2);
        let saved =
            coderim_runtime::accounts::Account::load(app.vault.as_ref(), id, &keys[1]).unwrap();
        assert_eq!(saved.folder.parent(), Some(parent.as_path()));
        assert!(
            saved
                .folder
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(&format!("{id}-"))
        );
        assert!(!saved.folder.starts_with(&app.paths.root));
        assert_eq!(
            fs::read_to_string(saved.folder.join("identity.mock")).unwrap(),
            "c-extra"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&parent, &saved.folder] {
                assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
            }
        }
        assert_eq!(
            fs::read_to_string(trial.current.join("identity.mock")).unwrap(),
            "a-current"
        );
        assert_eq!(
            fs::read_to_string(trial.target.join("identity.mock")).unwrap(),
            "b-next"
        );
        let key = keys[1].clone();
        app.forget_profile(id, &key).unwrap();
        assert!(saved.folder.join("identity.mock").is_file());
        assert!(app.stop());
    }
}

#[test]
fn cancelled_new_login_only_removes_its_own_empty_folder() {
    let (mut trial, driver) = setup("codex", true, false, "");
    let app = &mut trial.app;
    let before = app.prefs.clone();
    command(app, "account-new");
    pump(app);
    let parent = app.paths.root.parent().unwrap().join("CodeRim Profiles");
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    assert_eq!(*driver.journal.lock().unwrap(), ["login"]);
    assert_eq!(app.prefs, before);
    assert!(app.stop());
}

#[cfg(unix)]
#[test]
fn adding_an_account_will_not_follow_a_redirected_profile_directory() {
    let (mut trial, driver) = setup("codex", false, false, "c-extra");
    let app = &mut trial.app;
    let parent = app.paths.root.parent().unwrap().join("CodeRim Profiles");
    std::os::unix::fs::symlink(&trial.current, &parent).unwrap();
    let before = app.prefs.clone();
    command(app, "account-new");
    pump(app);
    assert!(driver.journal.lock().unwrap().is_empty());
    assert_eq!(app.prefs, before);
    assert_eq!(
        fs::read_to_string(trial.current.join("identity.mock")).unwrap(),
        "a-current"
    );
    assert!(app.stop());
}

fn with_history(app: &mut App) {
    let m = app.prefs.monitor("codex").unwrap();
    m.account_history = true;
    m.fields
        .extend(["profile_token".into(), "profile_account".into()]);
    m.profile_binding = Some("a".repeat(64));
    app.prefs.save(&app.paths.root).unwrap();
    app.services
        .get_mut("codex")
        .unwrap()
        .set_account_consent(true);
}

#[test]
fn cancellation_before_quit_prevents_request_and_after_quit_allows_recovery_only() {
    for after_request in [false, true] {
        let (mut trial, driver) = setup("codex", true, false, "b-next");
        with_history(&mut trial.app);
        let before = trial.app.prefs.clone();
        let (entered, waiting) = channel();
        let (resume, release) = channel();
        *driver.pause.lock().unwrap() = Some(QuitPause {
            after_request,
            entered,
            resume: release,
        });
        review(&mut trial);
        command(&mut trial.app, "account-login-confirm");
        let deadline = Instant::now() + Duration::from_secs(5);
        while waiting.try_recv().is_err() {
            assert!(Instant::now() < deadline, "Did not reach the quit check");
            if let Ok(event) = trial.app.results.recv_timeout(Duration::from_millis(20)) {
                trial.app.complete(event).unwrap();
            }
        }
        assert!(!trial.app.prefs.allows_limits("codex"));
        command(&mut trial.app, "account-cancel");
        resume.send(()).unwrap();
        pump(&mut trial.app);
        let expected = if after_request {
            vec!["close", "reopen"]
        } else {
            vec![]
        };
        assert_eq!(*driver.journal.lock().unwrap(), expected);
        assert!(driver.running.load(SeqCst));
        assert_eq!(trial.app.prefs, before);
        assert!(trial.app.services["codex"].account_consent);
        assert!(trial.app.stop());
    }
}

fn wait_for_login(trial: &mut Trial, driver: &Fake) {
    review(trial);
    command(&mut trial.app, "account-login-confirm");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !driver
        .journal
        .lock()
        .unwrap()
        .iter()
        .any(|s| matches!(*s, "login" | "switch"))
    {
        assert!(Instant::now() < deadline, "Sign-in never started");
        if let Ok(event) = trial.app.results.recv_timeout(Duration::from_millis(20)) {
            trial.app.complete(event).unwrap();
        }
    }
}

#[test]
fn login_window_cancel_rechecks_original_even_after_dismissal() {
    for action in ["account-cancel", "account-close"] {
        let (mut trial, driver) = setup("codex", true, false, "wait");
        with_history(&mut trial.app);
        let before = trial.app.prefs.clone();
        wait_for_login(&mut trial, &driver);
        assert!(!trial.app.prefs.allows_limits("codex"));
        assert!(!trial.app.prefs.monitors["codex"].account_history);
        command(&mut trial.app, action);
        pump(&mut trial.app);
        assert_eq!(
            *driver.journal.lock().unwrap(),
            vec!["close", "switch", "reopen"]
        );
        assert_eq!(trial.app.prefs, before);
        assert!(trial.app.services["codex"].account_consent);
        assert_eq!(
            fs::read_to_string(trial.current.join("identity.mock")).unwrap(),
            "a-current"
        );
        assert!(trial.app.stop());
    }
}

#[test]
fn default_signin_and_cleanup_keep_remote_checks_paused_across_windows() {
    for id in ["codex", "claude"] {
        let (mut trial, driver) = setup(id, id == "codex", false, "wait");
        if id == "codex" {
            with_history(&mut trial.app);
        }
        let before = trial.app.prefs.clone();
        let limits = format!("local-limits/{id}");
        let collection = Action::Command(format!("pause/{id}"));
        let has = |app: &App, action: &Action| {
            app.render()
                .rows
                .iter()
                .any(|row| row.action.as_ref() == Some(action))
        };
        assert!(has(&trial.app, &Action::Command(limits.clone())));
        wait_for_login(&mut trial, &driver);
        let app = &mut trial.app;
        assert!(can(app, "account-cancel"));
        assert!(app.login_cleanup.pauses(id));
        assert!(
            !app.login_cleanup
                .pauses(if id == "codex" { "claude" } else { "codex" })
        );
        for closing in [false, true] {
            if closing {
                command(app, "account-close");
                app.dispatch(Action::OpenAccounts(id.into())).unwrap();
                let panel = app.render().accounts.unwrap();
                assert!(panel.busy && panel.rows.iter().all(|row| row.action.is_none()));
                assert!(
                    panel
                        .rows
                        .iter()
                        .any(|row| row.title.contains("Checking sign-in"))
                );
            }
            assert!(has(app, &collection));
            assert!(!has(app, &Action::Command(limits.clone())));
            command(app, &limits); // A click already queued before the panel changed.
            if id == "codex" {
                assert!(!has(app, &Action::Command("history-consent".into())));
                command(app, "history-consent");
                command(app, "history-refresh");
                assert!(!app.prefs.monitors[id].account_history);
                assert!(!app.services[id].account_consent && !app.services[id].account_job.busy());
            }
            assert!(!app.prefs.allows_limits(id));
            assert!(!app.services[id].busy());
        }
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        command(app, "usage/limits");
        let page = app.render().usage.unwrap();
        assert!(page.contains(&collection));
        assert!(!page.contains(&Action::Command(limits.clone())));
        app.refresh(id, Reason::User);
        assert!(!app.services[id].busy());
        pump(app);
        assert_eq!(app.prefs, before);
        // Restoring a history binding clears the prior account's usage view.
        command(app, "usage/limits");
        assert!(
            app.render()
                .usage
                .unwrap()
                .contains(&Action::Command(limits))
        );
        app.dispatch(Action::OpenAccounts(id.into())).unwrap();
        assert!(can(app, "account-new"));
        assert!(app.stop());
    }
}

#[test]
fn verified_default_switch_never_reuses_previous_history_inputs() {
    let (mut trial, _) = setup("codex", true, false, "b-next");
    with_history(&mut trial.app);
    review(&mut trial);
    confirm(&mut trial);
    let m = &trial.app.prefs.monitors["codex"];
    assert!(
        !m.account_history
            && !m.fields.contains("profile_token")
            && !m.fields.contains("profile_account")
    );
    command(&mut trial.app, "history-consent");
    assert!(trial.app.prefs.monitors["codex"].account_history);
    assert!(!trial.app.services["codex"].account_job.busy());
    assert!(trial.app.profile_retry.is_none());
    assert!(trial.app.stop());
}

#[test]
fn primary_switch_can_return_to_an_auto_saved_login_even_while_a_cli_session_is_listed() {
    for pinned in [false, true] {
        let (mut trial, driver) = setup("codex", true, false, "b-next");
        if pinned {
            command(&mut trial.app, "account-save");
            pump(&mut trial.app);
            assert_eq!(trial.app.prefs.monitors["codex"].accounts.len(), 2);
        }
        let target_key = trial.app.prefs.monitors["codex"].accounts[0].clone();
        let mut prefs = trial.app.prefs.clone();
        prefs.monitor("codex").unwrap().selected = Some(target_key.clone());
        trial.app.commit_connection("codex", prefs, None).unwrap();
        status(&trial.current, "codex", "busy");
        driver.active.store(true, SeqCst);
        assert!(can(&trial.app, &format!("account-switch/{target_key}")));
        assert!(!can(&trial.app, &format!("account-monitor/{target_key}")));
        review(&mut trial);
        assert!(!rendered(&trial.app).contains("through your browser"));
        confirm(&mut trial);
        let monitor = &trial.app.prefs.monitors["codex"];
        assert!(monitor.selected.is_none());
        assert_eq!(monitor.accounts.len(), 2);
        let back_key = monitor.accounts[1].clone();
        let backup = Account::load(trial.app.vault.as_ref(), "codex", &back_key).unwrap();
        assert_ne!(backup.folder, trial.current);
        assert_eq!(
            fs::read_to_string(backup.folder.join("identity.mock")).unwrap(),
            "a-current"
        );
        assert_eq!(
            fs::read_to_string(trial.current.join("identity.mock")).unwrap(),
            "b-next"
        );
        trial.switch = format!("account-switch/{back_key}");
        review(&mut trial);
        confirm(&mut trial);
        assert_eq!(
            fs::read_to_string(trial.current.join("identity.mock")).unwrap(),
            "a-current"
        );
        assert_eq!(
            fs::read_to_string(trial.target.join("identity.mock")).unwrap(),
            "b-next"
        );
        let new_b = Account::load(trial.app.vault.as_ref(), "codex", &target_key).unwrap();
        assert_ne!(new_b.folder, trial.target);
        assert_eq!(trial.app.prefs.monitors["codex"].accounts.len(), 2);
        assert_eq!(
            *driver.journal.lock().unwrap(),
            ["close", "switch", "reopen", "close", "switch", "reopen"]
        );
        assert!(trial.app.stop());
    }
}

#[test]
fn signed_out_default_does_not_create_a_return_account() {
    let (mut trial, driver) = setup("codex", false, false, "b-next");
    fs::remove_file(trial.current.join("identity.mock")).unwrap();
    review(&mut trial);
    assert!(rendered(&trial.app).contains("Signed out"));
    confirm(&mut trial);
    assert_eq!(trial.app.prefs.monitors["codex"].accounts.len(), 1);
    assert_eq!(
        fs::read_to_string(trial.current.join("identity.mock")).unwrap(),
        "b-next"
    );
    assert_eq!(*driver.journal.lock().unwrap(), ["switch"]);
    assert!(trial.app.stop());
}
