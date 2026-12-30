//! The single owner of worker results, settings, alerts and all projections.
use coderim_contracts::{
    self as contract, Profile, Provider, Snapshot, State, read_bounded, write_atomic,
};
use coderim_domain::{
    limits::{Alert, Cadence},
    periods::{Bounds, WeekStart},
};
use coderim_ingest::Source;
use coderim_presentation::{
    DesktopAction as Action, DesktopState, Effect, Notification, NotificationSound, Reply, Request,
    Section,
};
use coderim_providers::{self as providers, Failure};
use coderim_runtime::{
    analytics::{self, Report, Selection},
    history::{self, History},
    refresh::{Alerts, Evaluation, Job, Outcome, Reason, Service, Ticket},
    settings::{Settings, opaque_id},
    vault::{SystemVault, Vault},
    workers::{Pool, Watches},
};
use coderim_storage::{Statistics, Store};
use jiff::{Timestamp, tz::TimeZone};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

mod accounts;
mod actions;
mod activity;
mod conversation;
mod credentials;
mod diagnostics;
mod discovery;
mod exports;
pub(super) mod flow;
mod jobs;
mod limit_alerts;
mod mobile;
mod options;
mod remote;
mod signin;
#[cfg(test)]
mod tests;
pub(crate) mod tools;
mod transfer;
mod usage;
mod view;
mod widget;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Fetch = fn(&providers::Request) -> std::result::Result<Provider, Failure>;
fn local_source(id: &str) -> Option<Source> {
    match id {
        "codex" => Some(Source::Codex),
        "claude" => Some(Source::Claude),
        _ => None,
    }
}

#[derive(Clone)]
struct Paths {
    root: PathBuf,
    snapshot: PathBuf,
    home: PathBuf,
    codex: PathBuf,
    claude: PathBuf,
    claude_override: bool,
    helpers: PathBuf,
    profile: Profile,
}
impl Paths {
    fn native() -> Result<Self> {
        let profile = Profile::native();
        let root = history::data_root(profile)?;
        let absolute = |var: &str| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let home = absolute(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .ok_or("No home directory")?;
        let codex = absolute("CODEX_HOME").unwrap_or_else(|| home.join(".codex"));
        let configured = absolute("CLAUDE_CONFIG_DIR");
        let claude_override = configured.is_some();
        let claude = configured.unwrap_or_else(|| home.join(".claude"));
        let exe = std::env::current_exe()?;
        let bin = exe.parent().ok_or("Missing application folder")?;
        let helpers = if profile == Profile::Mac && bin.ends_with("Contents/MacOS") {
            bin.parent().ok_or("Missing bundle")?.join("Helpers")
        } else {
            bin.to_owned()
        };
        Ok(Self {
            root,
            snapshot: contract::default_snapshot_path(profile)?,
            home,
            codex,
            claude,
            claude_override,
            helpers,
            profile,
        })
    }
    /// Claude stores metadata beside its standard directory, but inside
    /// an explicitly selected directory (even one named ~/.claude).
    fn default_claude_folder(&self, folder: &std::path::Path) -> bool {
        !self.claude_override && folder == self.home.join(".claude")
    }
    fn folders(&self, source: Source) -> Vec<PathBuf> {
        match source {
            Source::Codex => vec![
                self.codex.join("sessions"),
                self.codex.join("archived_sessions"),
            ],
            Source::Claude => vec![self.claude.join("projects")],
        }
    }
    fn helper(&self, basename: &str) -> PathBuf {
        self.helpers
            .join(format!("{basename}{}", std::env::consts::EXE_SUFFIX))
    }
    fn db(&self, source: Source) -> PathBuf {
        self.root
            .join(coderim_migration::ACTIVE)
            .join(coderim_migration::filename(source))
    }
}

#[derive(Clone)]
struct Post {
    results: Sender<Completed>,
    wake: Sender<Action>,
}
impl Post {
    fn send(&self, event: Completed) {
        if self.results.send(event).is_ok() {
            let _ = self.wake.send(Action::Background);
        }
    }
}

enum Completed {
    Detected(discovery::Found),
    FirstUse(Ticket, Vec<Source>),
    SignIn(signin::Update),
    Transfer(Ticket, Box<transfer::Outcome>),
    Purged(bool),
    Cleared(String, bool),
    OpenedTool(Ticket, String, String, bool),
    Phone(Box<coderim_mobile::Completion>, Option<u64>),
    Limit(
        String,
        Ticket,
        Box<std::result::Result<Provider, Failure>>,
        Option<providers::Identity>,
    ),
    Local(
        String,
        Ticket,
        jobs::Operation,
        Option<Box<jobs::LocalResult>>,
    ),
    CheckFailed(String, Timestamp),
    Analysis(String, Ticket, Option<Box<conversation::Analysis>>),
    Account(Box<accounts::Probed>),
    Viewed(Box<accounts::Viewed>),
    Official(Box<accounts::official::Update>),
    BrowserReady(Box<accounts::browser::Browser>),
    BrowserRetry(Ticket),
    History(
        Ticket,
        std::result::Result<(coderim_runtime::refresh::AccountHistory, String), Failure>,
    ),
    Hook(bool, bool),
    File,
    ActivityFile,
    Activity(Ticket, coderim_runtime::activity::Snapshot),
}
#[derive(Clone, PartialEq)]
enum Pending {
    SignIn(String),
    Rollback,
    PurgeCopies,
    DiscardKept(String),
    OpenTool(Box<tools::Launch>),
    Pair(Box<mobile::Consent>),
    Clear(String),
    RemoveSetting(String, String),
    AllowPaid(String),
    ReplaceHook,
    RemoveHook,
    RemoveAccount(String, String),
}
enum Response {
    SignIn,
    Import,
    Computer,
    Relay,
    Qr,
    Native,
    Session(Box<activity::Target>),
    Login(bool),
    Folder(String),
    Browser(u64, accounts::browser::Intent),
    Setting(String, String, Option<String>),
    Connection(String, Option<String>),
}

struct App {
    paths: Paths,
    prefs: Settings,
    profile_roots: BTreeMap<String, PathBuf>,
    catalog: view::CatalogState,
    detail_page: usize,
    vault: Arc<dyn Vault>,
    fetch: Fetch,
    services: BTreeMap<String, Service>,
    probe: coderim_runtime::accounts::Probe,
    local_profiles: discovery::LocalProfiles,
    expanded_settings: BTreeSet<String>,
    accounts: accounts::List,
    // Outlives a dismissed account window long enough to verify the original
    // default after the interactive login process is cancelled.
    login_cleanup: accounts::official::Cleanup,
    official: Arc<dyn accounts::official::Driver>,
    alerts: Alerts,
    selected: Option<String>,
    provider_search: String,
    chimes: Vec<String>,
    automatic_updates: Option<coderim_presentation::focus::UpdateMode>,
    login_pending: bool,
    inspection: diagnostics::Inspection,
    source: Source,
    section: Section,
    search: String,
    selection: Selection,
    usage: usage::Navigation,
    analysis: Option<Report>,
    conversation: conversation::Conversation,
    launch_job: Job,
    query_job: Job,
    signin: signin::SignIn,
    mobile: mobile::Link,
    activity: activity::Activity,
    stats: BTreeMap<String, Statistics>,
    failed: BTreeSet<String>,
    clearing: BTreeSet<String>,
    incomplete_clear: BTreeSet<String>,
    pending: Option<Pending>,
    effect: Option<(Request, Response)>,
    serial: u64,
    notice: Option<Notification>,
    limit_links: BTreeMap<u64, limit_alerts::LimitLink>,
    banner: String,
    published: Option<Timestamp>,
    pending_writes: exports::PendingWrites,
    widget_revision: coderim_presentation::WidgetRevision,
    zone: TimeZone,
    calendar_day: jiff::civil::Date,
    post: Post,
    results: Receiver<Completed>,
    network: Pool,
    writer: Pool,
    reader: Pool,
    watch: Option<Watches>,
    changed: Option<Instant>,
    next_refresh: Option<Instant>,
    // Idle quota deadlines are per provider and account, independent of device scans.
    idle_limit_due: BTreeMap<String, (String, Instant)>,
    next_clock: Instant,
    calendar_reads: BTreeMap<String, jobs::CalendarRead>,
    hook_busy: bool,
    profile_retry: Option<Instant>,
    history_limited_until: Option<Instant>,
    lock: Arc<coderim_storage::DirectoryLock>,
    transfer: transfer::Transfer,
}

impl App {
    fn open(
        paths: Paths,
        wake: Sender<Action>,
        vault: Option<Arc<dyn Vault>>,
        fetch: Fetch,
    ) -> Result<Self> {
        let lock = history::exclusive(&paths.root)?;
        crate::recovery::resume(&lock, &paths.snapshot, paths.profile)?;

        let (mut prefs, first) = Settings::load_for(&paths.root, paths.profile)?;
        coderim_runtime::legacy::finish(
            &paths.root,
            &paths.root.join(coderim_migration::ACTIVE),
            &mut prefs,
        )?;
        let vault = match vault {
            Some(v) => v,
            None => Arc::new(SystemVault::new(&prefs.namespace)?),
        };
        let mut services = BTreeMap::new();
        for id in &prefs.ordered {
            let monitor = &prefs.monitors[id];
            let mut s =
                Service::new(id, &monitor.scope(), paths.profile).ok_or("Unknown provider")?;
            s.set_account_consent(monitor.account_history);
            services.insert(id.clone(), s);
        }
        let alerts = match read_bounded(&paths.root.join("notifications.json"), 1_048_576) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(contract::Error::Missing) => Alerts::default(),
            Err(other) => return Err(other.into()),
        };
        let (tx, results) = mpsc::channel();
        let section = if first && paths.profile == Profile::Mac && services.is_empty() {
            Section::General
        } else if services.is_empty() {
            Section::Providers
        } else {
            Section::Usage
        };
        let source = prefs
            .usage_provider
            .as_deref()
            .filter(|id| services.contains_key(*id))
            .and_then(local_source)
            .or_else(|| prefs.ordered.iter().find_map(|id| local_source(id)))
            .unwrap_or(Source::Codex);
        let zone = TimeZone::system();
        let usage = usage::Navigation::for_profile(paths.profile);
        let mut app = Self {
            mobile: mobile::Link::new(paths.profile, &prefs),
            paths,
            prefs,
            profile_roots: BTreeMap::new(),
            catalog: view::CatalogState::default(),
            detail_page: 0,
            vault,
            fetch,
            services,
            // Fixtures can use a synthetic vault without touching an installed
            // CLI. Only the desktop entry point installs the real identity probe.
            probe: |_| Err(Failure::NeedsAuth),
            local_profiles: discovery::LocalProfiles::default(),
            expanded_settings: BTreeSet::new(),
            accounts: accounts::List::default(),
            login_cleanup: accounts::official::Cleanup::default(),
            official: Arc::new(accounts::official::Native),
            alerts,
            selected: None,
            provider_search: String::new(),
            chimes: Vec::new(),
            automatic_updates: None,
            login_pending: false,
            inspection: diagnostics::Inspection::default(),
            source,
            section,
            search: String::new(),
            selection: Selection::default(),
            usage,
            analysis: None,
            conversation: conversation::Conversation::default(),
            launch_job: Job::default(),
            query_job: Job::default(),
            signin: signin::SignIn::default(),
            activity: activity::Activity::default(),
            stats: BTreeMap::new(),
            failed: BTreeSet::new(),
            clearing: BTreeSet::new(),
            incomplete_clear: BTreeSet::new(),
            pending: None,
            effect: None,
            serial: 0,
            notice: None,
            limit_links: BTreeMap::new(),
            banner: String::new(),
            published: None,
            pending_writes: Default::default(),
            widget_revision: Default::default(),
            calendar_day: Timestamp::now().to_zoned(zone.clone()).date(),
            zone,
            post: Post { results: tx, wake },
            results,
            network: Pool::new("provider", 4)?,
            writer: Pool::new("local", 1)?,
            reader: Pool::new("analytics", 1)?,
            watch: None,
            changed: None,
            next_refresh: None,
            idle_limit_due: BTreeMap::new(),
            next_clock: Instant::now() + Duration::from_secs(60),
            calendar_reads: BTreeMap::new(),
            hook_busy: false,
            profile_retry: None,
            history_limited_until: None,
            lock: Arc::new(lock),
            transfer: transfer::Transfer::default(),
        };
        app.transfer.copies = coderim_migration::recoveries(&app.lock)?;
        app.transfer.kept = coderim_migration::exchange::kept(&app.lock)?;
        app.restore_exports();
        app.prune_due();
        if first || (app.paths.profile != Profile::Mac && app.services.is_empty()) {
            app.request(Effect::ShowSettings, Response::Native);
        }
        Ok(app)
    }

    fn text(&self, ko: &'static str, en: &'static str) -> &'static str {
        if self.prefs.ko { ko } else { en }
    }
    fn message(&mut self, ko: &'static str, en: &'static str) {
        self.banner = self.text(ko, en).into();
    }
    fn report_error(&mut self, error: &(dyn std::error::Error + 'static)) {
        // Let the status derived from pending writes disappear on recovery,
        // but never let a previous failed export mask a new settings error.
        if self.pending_writes.any()
            && (error.is::<contract::Error>()
                || matches!(
                    error.downcast_ref::<history::Error>(),
                    Some(history::Error::Snapshot(_))
                ))
        {
            self.banner.clear();
        } else {
            self.message(
                "변경을 적용하지 못했습니다. 저장 위치와 권한을 확인하세요.",
                "Could not apply the change. Check storage and access.",
            );
        }
    }

    fn request(&mut self, effect: Effect, response: Response) {
        self.serial += 1;
        self.effect = Some((
            Request {
                serial: self.serial,
                effect,
            },
            response,
        ));
    }

    fn resolve_profile(&mut self, id: &str) {
        self.profile_roots.remove(id);
        self.catalog.names.remove(id);
        let Some(key) = self
            .prefs
            .monitors
            .get(id)
            .and_then(|m| m.selected.as_ref())
        else {
            return;
        };
        if let Ok(account) = coderim_runtime::accounts::Account::load(self.vault.as_ref(), id, key)
        {
            if self.paths.profile == Profile::Mac {
                self.catalog.names.insert(
                    id.into(),
                    (
                        key.clone(),
                        format!("{} · {}", account.label, account.workspace),
                    ),
                );
            }
            self.profile_roots.insert(id.into(), account.folder);
        }
    }
    // Missing saved profiles must never silently fall back to another user.
    fn observed_paths(&self, source: Source) -> Option<Paths> {
        let mut paths = self.paths.clone();
        let id = source.as_str();
        if self
            .prefs
            .monitors
            .get(id)
            .is_some_and(|m| m.selected.is_some())
        {
            let folder = self.profile_roots.get(id)?.clone();
            match source {
                Source::Codex => paths.codex = folder,
                Source::Claude => paths.claude = folder,
            }
        }
        Some(paths)
    }
    fn start(&mut self) {
        self.diagnose(diagnostics::Event::Started, None);
        for id in self.prefs.ordered.clone() {
            self.resolve_profile(&id);
        }
        self.restore_mobile();
        self.configure_watches();
        self.schedule_activity(true);
        for id in self.prefs.ordered.clone() {
            self.refresh(&id, Reason::Timer);
            let paused = self.prefs.monitors[&id].paused || !self.prefs.collects(&id);
            if self.prefs.cadence == Cadence::Manual && !paused
                || paused && local_source(&id).is_some_and(|s| self.paths.db(s).is_file())
            {
                self.local(&id, jobs::Operation::Reopen);
            }
        }
        // Reuse a scheduled default Codex measurement for sign-in.
        self.discover_local(Duration::ZERO);
        self.schedule();
    }

    fn schedule(&mut self) {
        self.next_refresh = self
            .prefs
            .cadence
            .seconds()
            .map(|seconds| Instant::now() + Duration::from_secs(u64::from(seconds)));
    }
    fn configure_watches(&mut self) {
        self.watch = None;
        self.changed = None;
        if self.prefs.cadence != Cadence::Automatic {
            return;
        }
        let mut roots = Vec::new();
        for id in &self.prefs.ordered {
            if self.prefs.monitors[id].paused || !self.prefs.collects(id) {
                continue;
            }
            if let Some(source) = local_source(id) {
                if let Some(active) = self.observed_paths(source) {
                    roots.extend(active.folders(source));
                }
                if source == Source::Claude {
                    roots.push(if self.paths.profile == Profile::Mac {
                        self.paths.root.join("Claude")
                    } else {
                        self.paths.root.clone()
                    });
                }
            }
        }
        if !roots.is_empty() {
            let post = self.post.clone();
            self.watch = Watches::watch(&roots, move || post.send(Completed::File)).ok();
        }
    }

    fn timeout(&self) -> Duration {
        if self.transfer.showing() {
            return Duration::from_secs(60);
        }
        let wait = [
            self.next_refresh,
            self.activity.next,
            self.mobile.next,
            self.changed,
            Some(self.next_clock),
        ]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(self.next_clock)
        .saturating_duration_since(Instant::now());
        if self.paths.profile == Profile::Mac {
            self.calendar_timeout(wait, Timestamp::now())
        } else {
            wait
        }
    }

    fn calendar_timeout(&self, mut wait: Duration, now: Timestamp) -> Duration {
        let until =
            |at: i64| Duration::from_millis(at.saturating_sub(now.as_millisecond()).max(0) as u64);
        if let Ok(midnight) = self
            .calendar_day
            .tomorrow()
            .and_then(|d| d.to_zoned(self.zone.clone()))
        {
            wait = wait.min(until(midnight.timestamp().as_millisecond()));
        }
        if let Some(at) = self.next_calendar_event_ms() {
            wait = wait.min(until(at).max(Duration::from_millis(jobs::CALENDAR_BATCH_MS)));
        }
        wait
    }

    fn tick(&mut self) {
        if self.transfer.showing() {
            self.next_clock = Instant::now() + Duration::from_secs(60);
            return;
        }
        self.resume_registration();
        self.scan_activity();
        self.mobile_tick();
        let now = Instant::now();
        let minute = now >= self.next_clock;
        let wall = Timestamp::now();
        let calendar = minute || self.paths.profile == Profile::Mac && self.calendar_changed(wall);
        if calendar {
            self.queue_calendar(wall, TimeZone::system());
        }
        if minute {
            self.next_clock = now + Duration::from_secs(60);
            self.prune_due();
            if self.paths.profile == Profile::Mac && self.profile_retry.is_some_and(|at| now >= at)
            {
                self.account_history(Reason::Timer);
            }
        }
        if self.next_refresh.is_some_and(|at| at <= now) {
            for id in self.prefs.ordered.clone() {
                self.refresh(&id, Reason::Timer);
            }
            self.schedule();
            if self.watch.as_ref().is_none_or(|w| w.attached == 0) {
                self.configure_watches();
            }
        }
        if minute && self.prefs.cadence != Cadence::Manual {
            self.discover_local(Duration::from_secs(300));
            self.check_first_use();
        }
        if self.changed.is_some_and(|at| at <= now) {
            self.changed = None;
            if self.watch.as_ref().is_some_and(Watches::take) {
                for id in self.prefs.ordered.clone() {
                    if local_source(&id).is_some() {
                        self.refresh(&id, Reason::FileChanged);
                    }
                }
            }
        }
        if calendar {
            self.start_calendar_reads();
        }
    }
    fn stop(&mut self) -> bool {
        self.local_profiles = discovery::LocalProfiles::default();
        self.cancel_sign_in();
        self.launch_job.cancel();
        self.transfer.cancel();
        self.watch = None;
        self.query_job.cancel();
        self.activity.job.cancel();
        self.accounts.job.cancel();
        self.login_cleanup.cancel();
        for service in self.services.values_mut() {
            service.cancel();
        }
        self.cancel_pairing();
        let closing_epoch = self.mobile.stop_queue();
        self.network.finish()
            & self.writer.finish()
            & self.reader.finish()
            & self.finish_pending(closing_epoch)
    }
}

#[cfg(any(target_os = "macos", windows))]
pub fn run(show_setup: bool) -> std::result::Result<(), String> {
    let (actions, events) = mpsc::channel();
    let (updates, frames) = mpsc::channel();
    let mut app = App::open(
        Paths::native().map_err(|e| e.to_string())?,
        actions.clone(),
        None,
        providers::fetch,
    )
    .map_err(|e| e.to_string())?;
    app.probe = providers::identity;
    if app.paths.profile == Profile::Mac
        && std::env::var_os("CODERIM_PREVIEW_DATA_DIR").is_none_or(|s| s.is_empty())
    {
        app.local_profiles.lookup = Some(providers::local_sign_in);
    }
    if show_setup {
        app.section = Section::General;
        app.request(Effect::ShowSettings, Response::Native);
    }
    let initial = app.render();
    let task = std::thread::Builder::new()
        .name("coderim-runtime".to_owned())
        .spawn(move || {
            app.start();
            loop {
                if updates.send(app.render()).is_err() {
                    break;
                }
                match events.recv_timeout(app.timeout()) {
                    Ok(Action::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Ok(action) => {
                        if let Err(error) = app.dispatch(action) {
                            app.report_error(error.as_ref());
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                app.tick();
            }
            if app.stop() {
                Ok(())
            } else {
                Err("Could not confirm all pending changes before closing. Reopen CodeRim Preview and check local history and phone sharing.".to_owned())
            }
        })
        .map_err(|e| e.to_string())?;
    let result = super::shell::run(initial, actions.clone(), frames);
    let _ = actions.send(Action::Quit);
    task.join().map_err(|_| "Desktop runtime failed")??;
    result
}
