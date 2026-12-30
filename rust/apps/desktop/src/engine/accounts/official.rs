//! Review a real default-login change separately from a monitoring choice.
//! Codex uses an approved saved login on Mac. Interactive sign-in is reserved
//! for adding a new account and for Claude's own CLI.
mod codex;
mod native;
mod saved;
use super::*;
use coderim_presentation::focus::Process;
pub(in crate::engine) use native::Native;
pub(in crate::engine) use saved::{Binding, Id, SavedSwitch, SwitchError, SwitchResult};
use std::path::Path;

type Host = Option<(PathBuf, Process)>;
pub(in crate::engine) struct Run<'a> {
    pub id: &'a str,
    pub program: &'a Path,
    pub home: &'a Path,
    pub folder: &'a Path,
    post: &'a Post,
}
pub(in crate::engine) trait Driver: Send + Sync {
    fn tool(&self, req: &providers::Request, home: &Path) -> Option<PathBuf>;
    fn desktop(&self) -> Result<Host>;
    fn close(&self, bundle: &Path, pid: Process, request: &Ticket, cleanup: &Ticket) -> bool;
    fn reopen(&self, bundle: &Path) -> bool;
    fn inspect_saved(
        &self,
        request: &providers::Request,
        current: &Path,
        previous: Option<&Account>,
        target: &Account,
    ) -> SwitchResult<Binding>;
    fn switch_saved(&self, job: SavedSwitch<'_>) -> SwitchResult<()>;
    fn matches_saved(&self, current: &Path, expected: Option<Id>) -> bool;
    fn stopped(&self, id: &str) -> bool;
    fn login(&self, run: &Run<'_>, ticket: &Ticket) -> bool;
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::engine) struct Plan {
    key: String,
    previous: Option<Account>,
    binding: Option<Binding>,
    target: Account,
    before: Monitor,
    program: PathBuf,
    desktop: Host,
    idle: bool,
}

enum Step {
    Review(String),
    Confirm(Plan),
    SignIn(Plan, bool),
    New,
}
enum Outcome {
    Failed(SwitchError),
    Preview(Plan),
    Ready(Plan),
    Added(Account),
    Completed {
        error: Option<SwitchError>,
        verified: bool,
        unchanged: bool,
        resume: bool,
        reopened: bool,
        prior: Monitor,
    },
}
pub(in crate::engine) struct Update {
    ticket: Ticket,
    cleanup: Option<Ticket>,
    id: String,
    monitor: Monitor,
    result: Option<Outcome>,
    sampled: Instant,
}

// This guard outlives the account window. Only an official sign-in that
// changes the monitored default needs to pause its remote measurements.
#[derive(Default)]
pub(in crate::engine) struct Cleanup {
    job: Job,
    paused: Option<Source>,
}

impl Cleanup {
    fn begin(&mut self, id: &str, monitor: &Monitor) -> Ticket {
        self.paused = local_source(id).filter(|_| monitor.selected.is_none());
        self.job.begin()
    }
    fn complete(&mut self, ticket: &Ticket) -> bool {
        self.job.complete(ticket)
    }
    pub(in crate::engine) fn busy(&self) -> bool {
        self.job.busy()
    }
    pub(in crate::engine) fn cancel(&mut self) {
        self.job.cancel();
    }
    pub(in crate::engine) fn pauses(&self, id: &str) -> bool {
        self.busy() && self.paused.is_some_and(|source| source.as_str() == id)
    }
}

struct Check {
    id: String,
    paths: Paths,
    prefs: Settings,
    monitor: Monitor,
    vault: Arc<dyn Vault>,
    probe: Probe,
    driver: Arc<dyn Driver>,
    post: Post,
    ticket: Ticket,
    cleanup: Option<Ticket>,
}

// Tool-owned sign-ins outlive a forgotten CodeRim reference. Keep them
// outside the data directory used for exports, history rebuilds and recovery.
fn profile_parent(paths: &Paths) -> Option<PathBuf> {
    let parent = paths
        .root
        .parent()?
        .canonicalize()
        .ok()?
        .join("CodeRim Profiles");
    if [&paths.root, &paths.codex, &paths.claude].iter().any(|p| {
        parent.starts_with(p)
            || p.canonicalize()
                .is_ok_and(|actual| parent.starts_with(actual))
    }) {
        return None;
    }
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut restricted = builder;
        restricted.mode(0o700);
        restricted
    };
    match builder.create(&parent) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return None,
    }
    let metadata = fs::symlink_metadata(&parent).ok()?;
    if !metadata.is_dir() || parent.canonicalize().ok()? != parent {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return None;
        }
    }
    Some(parent)
}

fn new_profile_folder(paths: &Paths, id: &str) -> Option<PathBuf> {
    let source = local_source(id)?;
    let parent = profile_parent(paths)?;
    #[cfg(not(unix))]
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    let folder = parent.join(format!("{}-{}", source.as_str(), opaque_id().ok()?));
    // Atomic creation, with no reuse of an existing directory or profile.
    builder.create(&folder).ok()?;
    Some(folder)
}

impl Check {
    fn alive(&self) -> bool {
        self.ticket.active() && self.prefs.matches_saved(&self.paths.root).unwrap_or(false)
    }
    fn request(&self) -> Option<providers::Request> {
        self.request_for(&self.ticket)
    }
    fn request_for(&self, ticket: &Ticket) -> Option<providers::Request> {
        if !ticket.active() || !self.prefs.matches_saved(&self.paths.root).ok()? {
            return None;
        }
        let mut request = providers::Request::new(&self.id, self.paths.profile, &self.paths.root);
        request.cancelled = ticket.cancelled();
        if self.id == "codex" && self.monitor.fields.contains("codex_path") {
            request.config.insert(
                "codex_path".into(),
                self.vault.load("codex", "codex_path").ok()?,
            );
        }
        Some(request)
    }
    fn home(&self) -> Option<PathBuf> {
        let (actual, leaf) = match self.id.as_str() {
            "codex" => (&self.paths.codex, ".codex"),
            "claude" => (&self.paths.claude, ".claude"),
            _ => return None,
        };
        // A shell override does not establish which login the desktop uses.
        (actual == &self.paths.home.join(leaf)
            && (self.id != "claude" || !self.paths.claude_override))
            .then(|| actual.clone())
    }
    fn identify(&self, folder: &Path, require_id: bool) -> Option<Account> {
        let mut request = self.request()?;
        request.require_codex_account_id = require_id;
        accounts::identify(
            request,
            folder.to_owned(),
            self.id == "claude" && self.paths.default_claude_folder(folder),
            self.probe,
        )
        .ok()
    }
    fn plan(&self, key: String) -> SwitchResult<Plan> {
        use SwitchError::*;
        if !self.monitor.accounts.contains(&key) || self.monitor.paused {
            return Err(Changed);
        }
        let root = self.home().ok_or(Storage)?;
        let codex = self.id == "codex";
        if !codex && let Some(selected) = &self.monitor.selected {
            let saved =
                Account::load(self.vault.as_ref(), &self.id, selected).map_err(|_| Invalid)?;
            if saved.folder.canonicalize().map_err(|_| Invalid)?
                == root.canonicalize().map_err(|_| Invalid)?
            {
                return Err(Invalid);
            }
        }
        let target = Account::load(self.vault.as_ref(), &self.id, &key).map_err(|_| Invalid)?;
        let request = self.request().ok_or(Changed)?;
        let program = self
            .driver
            .tool(&request, &self.paths.home)
            .ok_or(Unavailable)?;
        let require_id = target.needs_codex_id(&self.id);
        let previous = self.identify(&root, require_id);
        if previous.is_none()
            && (!codex || !matches!(root.join("auth.json").try_exists(), Ok(false)))
        {
            return Err(Invalid);
        }
        let verified_target = self.identify(&target.folder, require_id).ok_or(Invalid)?;
        if verified_target != target {
            return Err(Changed);
        }
        if previous.as_ref().is_some_and(|a| a.scope == target.scope) {
            return Err(Already);
        }
        let (desktop, binding, idle) = if codex {
            let binding = self
                .driver
                .inspect_saved(&request, &root, previous.as_ref(), &target)?;
            let desktop = self.driver.desktop().map_err(|_| Unavailable)?;
            // Codex session logs can stay active after a process exits. Only
            // the live desktop and use of the actual login file matter here.
            (desktop, Some(binding), true)
        } else {
            let source = local_source(&self.id).ok_or(Invalid)?;
            let idle =
                activity::check_switch(&self.paths, source, &root, &target.folder, &self.ticket)
                    == ToolStatus::Idle
                    && self.driver.stopped(&self.id);
            (None, None, idle)
        };
        Ok(Plan {
            key,
            previous,
            target,
            program,
            desktop,
            binding,
            before: self.monitor.clone(),
            idle,
        })
    }

    fn approved(&self, plan: &Plan) -> SwitchResult<()> {
        if !plan.idle || self.plan(plan.key.clone())? != *plan || !self.alive() {
            return Err(SwitchError::Changed);
        }
        Ok(())
    }

    fn perform(&self, plan: &Plan, cleanup: &Ticket, terminated: &mut bool) -> SwitchResult<()> {
        self.approved(plan)?;
        if let Some((path, pid)) = &plan.desktop {
            if !self.driver.close(path, *pid, &self.ticket, cleanup) {
                return Err(SwitchError::Quit);
            }
            *terminated = true;
        }
        if !self.alive() {
            return Err(SwitchError::Changed);
        }
        if let Some(binding) = plan.binding {
            if *terminated {
                // Credentials can rotate during shutdown. Accept only the
                // previously reviewed identities under the current policy.
                let after = self.driver.inspect_saved(
                    &self.request().ok_or(SwitchError::Changed)?,
                    &self.paths.codex,
                    plan.previous.as_ref(),
                    &plan.target,
                )?;
                if after != binding {
                    return Err(SwitchError::Changed);
                }
            }
            return self.switch_saved(plan, binding);
        }
        if self.id != "claude" {
            return Err(SwitchError::Invalid);
        }
        let previous = plan.previous.as_ref().ok_or(SwitchError::Invalid)?;
        self.driver
            .login(
                &Run {
                    id: &self.id,
                    program: &plan.program,
                    folder: &previous.folder,
                    home: &self.paths.home,
                    post: &self.post,
                },
                &self.ticket,
            )
            .then_some(())
            .ok_or(SwitchError::Invalid)
    }

    fn run(&self, step: Step) -> Option<Outcome> {
        match step {
            Step::Review(key) => Some(
                self.plan(key)
                    .map_or_else(Outcome::Failed, Outcome::Preview),
            ),
            Step::Confirm(plan) => {
                // Pause publication before requesting a normal quit.
                Some(
                    self.approved(&plan)
                        .map_or_else(Outcome::Failed, |()| Outcome::Ready(plan)),
                )
            }
            Step::SignIn(mut plan, resume) => {
                let cleanup = self.cleanup.as_ref()?;
                let prior = std::mem::replace(&mut plan.before, self.monitor.clone());
                let mut terminated = false;
                let error = self.perform(&plan, cleanup, &mut terminated).err();
                // This recovery ticket survives closing the account window.
                // It never authorizes a new switch or an interactive login.
                let root = self.home()?;
                let actual = self.request_for(cleanup).and_then(|mut request| {
                    request.require_codex_account_id = plan.target.needs_codex_id(&self.id);
                    accounts::identify(request, root.clone(), self.id == "claude", self.probe).ok()
                });
                let unchanged = actual == plan.previous
                    && plan
                        .binding
                        .is_none_or(|b| self.driver.matches_saved(&root, b.previous));
                let verified = error.is_none()
                    && actual.as_ref().is_some_and(|a| {
                        a.scope == plan.target.scope
                            && a.label == plan.target.label
                            && a.workspace == plan.target.workspace
                    })
                    && plan
                        .binding
                        .is_none_or(|b| self.driver.matches_saved(&root, Some(b.selected)))
                    && Account::load(self.vault.as_ref(), &self.id, &plan.key).as_ref()
                        == Ok(&plan.target);
                let reopened = !terminated
                    || plan.desktop.is_none_or(|(path, _)| {
                        (verified || unchanged)
                            && cleanup.active()
                            && self.prefs.matches_saved(&self.paths.root).unwrap_or(false)
                            && self.driver.desktop().is_ok_and(|v| v.is_none())
                            && self.driver.reopen(&path)
                    });
                Some(Outcome::Completed {
                    error,
                    verified,
                    unchanged,
                    resume,
                    reopened,
                    prior,
                })
            }
            Step::New => {
                if self.monitor.accounts.len() >= 12 || self.monitor.paused {
                    return None;
                }
                let tool = self.driver.tool(&self.request()?, &self.paths.home)?;
                if !self.alive() {
                    return None;
                }
                let folder = new_profile_folder(&self.paths, &self.id)?;
                if !self.alive()
                    || !self.driver.login(
                        &Run {
                            id: &self.id,
                            program: &tool,
                            folder: &folder,
                            home: &self.paths.home,
                            post: &self.post,
                        },
                        &self.ticket,
                    )
                {
                    let _ = fs::remove_dir(&folder); // only succeeds while empty
                    return None;
                }
                self.identify(&folder, false).map(Outcome::Added)
            }
        }
    }
}

impl App {
    pub(super) fn login_rows(&self, rows: &mut Rows, plan: &Plan, id: &str) {
        let describe = |account: &Account| format!("{} · {}", account.label, account.workspace);
        rows.info(
            "현재 기본 로그인",
            "Current default login",
            plan.previous
                .as_ref()
                .map(describe)
                .unwrap_or_else(|| self.text("로그아웃 상태", "Signed out").into()),
        );
        rows.info("전환할 계정", "Switch to", describe(&plan.target));
        let detail = if id == "claude" {
            self.text(
                "공식 CLI로 직접 로그인합니다. Claude Desktop의 계정은 그대로입니다.",
                "Sign in through the official CLI. Claude Desktop uses a separate sign-in.",
            )
        } else if plan.desktop.is_some() {
            self.text("작업을 저장하세요. Codex를 종료하고 현재 로그인을 보관한 뒤 선택한 계정으로 다시 엽니다.","Save your work. Codex will quit, your current login will be saved, and Codex will reopen with the selected account.")
        } else {
            self.text("현재 로그인을 보관하고 Codex와 새 CLI 세션의 기본 계정을 변경합니다. 닫혀 있는 Codex는 열지 않습니다.","Save the current login and change the default for Codex and new CLI sessions. Codex will stay closed.")
        };
        rows.info("기본 로그인 변경", "Change default login", detail);
        if id == "codex" {
            rows.info("전환 후","After switching",self.text(
                "CodeRim도 새 기본 계정을 표시합니다. 이미 열려 있는 CLI와 편집기 세션은 직접 다시 시작하세요.",
                "CodeRim will follow the new default. Restart existing CLI and editor sessions to use it."));
        }
        if plan.before.selected.is_none() || id == "codex" {
            rows.info("감시 범위","Monitoring",self.text(
                "기기 기록은 유지합니다. 이전 한도와 서버 이력 동의는 지우고, 인증이 불확실하면 한도 조회를 중지합니다.",
                "Device history stays. Previous limits and account-history consent are cleared. Limits pause if identity is uncertain."));
        }
        if plan.idle && (id == "codex" || !self.active_tool(id)) {
            rows.cmd(
                if plan.desktop.is_some() {
                    "Codex 종료 후 전환"
                } else {
                    "기본 로그인 전환"
                },
                if plan.desktop.is_some() {
                    "Quit Codex and switch"
                } else {
                    "Switch default login"
                },
                "",
                "account-login-confirm",
            );
        } else {
            rows.cmd(
                "작업 상태 다시 확인",
                "Check sessions again",
                self.text(
                    "세션을 마치고 CLI를 종료한 후 다시 확인하세요.",
                    "Finish active sessions and close the CLI before trying again.",
                ),
                format!("account-login/{}", plan.key),
            );
        }
        rows.cmd("취소", "Cancel", "", "account-cancel");
    }

    pub(super) fn review_login(&mut self, id: String, key: String) -> Result<()> {
        if !self.prefs.monitors[&id].accounts.contains(&key) {
            return Ok(());
        }
        self.start_official(id, Step::Review(key))
    }
    pub(super) fn confirm_login(&mut self, id: String) -> Result<()> {
        if let Some(plan) = self.accounts.login.as_ref().filter(|p| {
            p.idle
                && self.prefs.monitors.get(&id) == Some(&p.before)
                && (id == "codex" || !self.active_tool(&id))
        }) {
            self.start_official(id, Step::Confirm(plan.clone()))?;
        }
        Ok(())
    }
    pub(super) fn new_profile(&mut self, id: String) -> Result<()> {
        self.start_official(id, Step::New)
    }
    fn start_official(&mut self, id: String, step: Step) -> Result<()> {
        if self.paths.profile != Profile::Mac
            || !self.accounts.visible
            || self.accounts.owner.as_ref() != Some(&id)
            || self.accounts.job.busy()
            || self.login_cleanup.busy()
            || self.prefs.monitors.get(&id).is_none_or(|m| m.paused)
        {
            return Ok(());
        }
        self.accounts.dismiss_review();
        self.accounts.viewed = None;
        self.accounts.signing_in = matches!(step, Step::New | Step::SignIn(..));
        if id == "codex" && matches!(step, Step::SignIn(..)) {
            self.message(
                "저장한 Codex 계정으로 전환 중입니다.",
                "Switching to the saved Codex account.",
            );
        } else if self.accounts.signing_in {
            self.message(
                "공식 로그인 창을 완료하세요. 5분 안에 확인합니다.",
                "Finish the official sign-in within five minutes.",
            );
        }
        let check = Check {
            id: id.clone(),
            paths: self.paths.clone(),
            prefs: self.prefs.clone(),
            monitor: self.prefs.monitors[&id].clone(),
            driver: self.official.clone(),
            post: self.post.clone(),
            vault: self.vault.clone(),
            probe: self.probe,
            ticket: self.accounts.job.begin(),
            cleanup: matches!(step, Step::SignIn(..))
                .then(|| self.login_cleanup.begin(&id, &self.prefs.monitors[&id])),
        };
        let post = self.post.clone();
        if !self.network.submit(move || {
            let result = check.run(step);
            if check.ticket.active() || check.cleanup.as_ref().is_some_and(Ticket::active) {
                post.send(Completed::Official(Box::new(Update {
                    ticket: check.ticket,
                    cleanup: check.cleanup,
                    id,
                    monitor: check.monitor,
                    result,
                    sampled: Instant::now(),
                })));
            }
        }) {
            self.accounts.job.cancel();
            self.login_cleanup.cancel();
            self.accounts.signing_in = false;
            return Err("Cannot start sign-in".into());
        }
        Ok(())
    }

    fn restore_login(&mut self, id: &str, prior: Monitor, resume: bool) -> Result<()> {
        let mut next = self.prefs.clone();
        let temporary: Vec<_> = next.monitors[id]
            .accounts
            .iter()
            .filter(|k| !prior.accounts.contains(k))
            .cloned()
            .collect();
        if resume {
            next.limits_disabled.retain(|s| s != id);
        }
        next.monitors.insert(id.to_owned(), prior);
        self.commit_connection(id, next, None)?;
        for key in temporary {
            let _ = self.vault.remove(id, &key);
        }
        if resume && self.prefs.cadence != Cadence::Manual {
            self.refresh(id, Reason::Timer);
        }
        Ok(())
    }

    fn begin_switch(&mut self, id: String, plan: Plan) -> Result<()> {
        let changes_monitor = id == "codex" || plan.before.selected.is_none();
        let resume = changes_monitor && self.prefs.allows_limits(&id);
        if changes_monitor {
            // Invalidate dependent views and account-bound history before
            // changing the default. A crash must leave measurements paused.
            let mut next = self.prefs.clone();
            let m = next.monitor(&id)?;
            m.account_history = false;
            m.fields.remove("profile_account");
            m.fields.remove("profile_token");
            m.profile_binding = None;
            m.selected = None;
            m.revision = opaque_id()?;
            let reserved = if id == "codex"
                && let Some(previous) = &plan.previous
            {
                match saved::reserve(self.vault.as_ref(), m, previous) {
                    Ok(key) => key,
                    Err(e) => {
                        e.report(self);
                        return Ok(());
                    }
                }
            } else {
                None
            };
            if resume {
                next.limits_disabled.push(id.clone());
            }
            if let Err(error) = self.commit_connection(&id, next, None) {
                if let Some(key) = reserved {
                    let _ = self.vault.remove(&id, &key);
                }
                return Err(error);
            }
            self.reset_activity();
            self.mobile.invalidate();
        }
        let prior = plan.before.clone();
        if let Err(e) = self.start_official(id.clone(), Step::SignIn(plan, resume)) {
            if changes_monitor {
                self.restore_login(&id, prior, resume)?;
            }
            return Err(e);
        }
        Ok(())
    }

    pub(in crate::engine) fn finish_official(&mut self, update: Update) -> Result<()> {
        let Update {
            ticket,
            cleanup,
            id,
            result,
            monitor,
            sampled,
        } = update;
        let active = self.accounts.job.complete(&ticket);
        let finalizing = cleanup
            .as_ref()
            .is_some_and(|t| self.login_cleanup.complete(t));
        let adding = active && self.accounts.signing_in && cleanup.is_none();
        let expired = adding && self.accounts.browser.as_ref().is_some_and(|b| b.expired());
        if active {
            self.close_browser();
            self.accounts.signing_in = false;
        }
        if (!finalizing
            && (!active || self.accounts.owner.as_ref() != Some(&id) || !self.accounts.visible))
            || self.prefs.monitors.get(&id) != Some(&monitor)
            || !self.prefs.matches_saved(&self.paths.root)?
        {
            return Ok(());
        }
        if finalizing {
            self.local_profiles.forget(&id);
        }
        match result {
            Some(Outcome::Failed(error))=>error.report(self),
            Some(Outcome::Preview(mut plan))=>{
                if id!="codex" && sampled.elapsed()>=activity::SCAN_INTERVAL{plan.idle=false;}
                self.accounts.login=Some(plan);
            }
            Some(Outcome::Ready(plan))=>{
                if id!="codex" && (sampled.elapsed()>=activity::SCAN_INTERVAL || self.active_tool(&id)){
                    self.message("작업 상태가 바뀌었습니다. 기본 로그인을 다시 확인하세요.","Session state changed. Review the default login again.");
                    return Ok(());
                }
                return self.begin_switch(id,plan);
            }
            Some(Outcome::Added(account))=>self.save_profile(&id,account)?,
            Some(Outcome::Completed{error,verified,unchanged,resume,reopened,prior})=>{
                if unchanged && (id=="codex" || prior.selected.is_none()){
                    self.restore_login(&id,prior,resume)?;
                }else if verified && resume{
                    let mut next=self.prefs.clone();
                    next.limits_disabled.retain(|s|s!=&id);
                    self.apply_preferences(next)?;
                    self.refresh(&id,Reason::User);
                }
                if self.accounts.owner.as_ref()==Some(&id){
                    self.accounts.expanded=None;
                    self.load_names(&id);
                }
                if verified && reopened && id=="codex" {
                    self.message("Codex 계정을 전환했습니다. 기존 CLI와 편집기 세션은 다시 시작하세요.","Codex switched. Restart existing CLI and editor sessions.");
                }else if verified && reopened {
                    self.message("기본 로그인과 워크스페이스를 확인했습니다.","Default sign-in and workspace verified.");
                }else if verified{
                    self.message("기본 계정을 확인했습니다. Codex를 직접 다시 여세요.","Default sign-in verified. Reopen Codex manually.");
                }else if unchanged && !reopened {
                    self.message("이전 로그인은 그대로입니다. Codex를 직접 다시 여세요.","Previous login preserved. Reopen Codex manually.");
                }else if unchanged && let Some(failure)=error {
                    failure.report(self);
                }else if unchanged{
                    self.message("전환되지 않았습니다. 이전 로그인을 확인했습니다.","The switch was not completed. Previous login verified.");
                }else{
                    self.message("계정을 확인할 수 없습니다. 공식 도구에서 다시 로그인하고 한도 조회를 확인하세요.","Sign-in needs review. Reconnect in the official tool and check limit settings.");
                }
            }
            None if expired => self.message(
                "로그인 시간이 만료됐습니다. 계정 추가를 눌러 새 링크로 다시 시도하세요.",
                "Sign-in expired. Choose Add Account to get a new link.",
            ),
            None if adding => self.message(
                "새 계정을 확인하지 못했습니다. 공식 CLI가 설치되어 있는지 확인한 뒤 다시 시도하세요.",
                "Couldn’t verify the new account. Check that the official CLI is installed and try again.",
            ),
            None=>self.message("공식 CLI, 계정 또는 작업 상태를 확인할 수 없어 중단했습니다. 공식 도구에서 로그인 상태를 확인하세요.",
                "Could not verify the CLI, profile or session state. Check sign-in in the official tool."),
        }
        if finalizing && let Some(source) = local_source(&id) {
            self.discover_profile(source, Duration::ZERO);
        }
        Ok(())
    }
}
