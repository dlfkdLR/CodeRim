//! A login reference is not a login switch. Only explicit, interactive sign-in
//! through an official tool can change its own default. Check the resulting
//! identity before refreshing or reopening a previously running desktop.
mod codex;
mod native;
use super::*;
use coderim_presentation::focus::Process;
pub(in crate::engine) use native::Native;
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
    fn stopped(&self, id: &str) -> bool;
    fn login(&self, run: &Run<'_>, ticket: &Ticket) -> bool;
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::engine) struct Plan {
    key: String,
    previous: Account,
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
    Preview(Plan),
    Ready(Plan),
    Added(Account),
    Completed {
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
fn new_profile_folder(paths: &Paths, id: &str) -> Option<PathBuf> {
    let source = local_source(id)?;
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
    fn plan(&self, key: String) -> Option<Plan> {
        if !self.monitor.accounts.contains(&key) || self.monitor.paused {
            return None;
        }
        let root = self.home()?;
        if let Some(selected) = &self.monitor.selected {
            let saved = Account::load(self.vault.as_ref(), &self.id, selected).ok()?;
            if saved.folder.canonicalize().ok()? == root.canonicalize().ok()? {
                return None;
            }
        }
        let target = Account::load(self.vault.as_ref(), &self.id, &key).ok()?;
        let program = self.driver.tool(&self.request()?, &self.paths.home)?;
        let require_id = target.needs_codex_id(&self.id);
        let previous = self.identify(&root, require_id)?;
        let verified_target = self.identify(&target.folder, require_id)?;
        if previous.scope == target.scope || verified_target != target {
            return None;
        }
        let desktop = if self.id == "codex" {
            self.driver.desktop().ok()?
        } else {
            None
        };
        let source = local_source(&self.id)?;
        let idle = activity::check_switch(&self.paths, source, &root, &target.folder, &self.ticket)
            == ToolStatus::Idle
            && (desktop.is_some() || self.driver.stopped(&self.id));
        Some(Plan {
            key,
            previous,
            target,
            program,
            desktop,
            before: self.monitor.clone(),
            idle,
        })
    }

    fn run(&self, step: Step) -> Option<Outcome> {
        match step {
            Step::Review(key) => self.plan(key).map(Outcome::Preview),
            Step::Confirm(plan) => {
                if !plan.idle || self.plan(plan.key.clone())? != plan || !self.alive() {
                    return None;
                }
                // Wait until the engine has successfully paused publication
                // before requesting a normal quit. Nothing has closed yet.
                Some(Outcome::Ready(plan))
            }
            Step::SignIn(mut plan, resume) => {
                let cleanup = self.cleanup.as_ref()?;
                let prior = std::mem::replace(&mut plan.before, self.monitor.clone());
                let approved =
                    self.plan(plan.key.clone()).is_some_and(|now| now == plan) && self.alive();
                let old_desktop = plan.desktop.take();
                // Once terminate has been requested, observe its outcome even
                // when the window closes. A cancelled login cannot continue.
                let terminated = approved
                    && old_desktop.as_ref().is_some_and(|(path, pid)| {
                        self.driver.close(path, *pid, &self.ticket, cleanup)
                    });
                let mut ready = approved;
                if old_desktop.is_some() {
                    ready = terminated;
                    if terminated {
                        let deadline = Instant::now() + Duration::from_secs(3);
                        while self.alive()
                            && Instant::now() < deadline
                            && !self.driver.stopped(&self.id)
                        {
                            std::thread::sleep(Duration::from_millis(75));
                        }
                        ready = self.alive()
                            && self.plan(plan.key.clone()).is_some_and(|now| now == plan);
                    }
                }
                let launched = ready
                    && self.alive()
                    && self.driver.login(
                        &Run {
                            id: &self.id,
                            program: &plan.program,
                            folder: &plan.previous.folder,
                            home: &self.paths.home,
                            post: &self.post,
                        },
                        &self.ticket,
                    );
                // Recovery permits one local identity check only. It cannot
                // start a new sign-in or reopen a different application.
                let actual = self.request_for(cleanup).and_then(|mut request| {
                    request.require_codex_account_id = plan.target.needs_codex_id(&self.id);
                    accounts::identify(
                        request,
                        plan.previous.folder.clone(),
                        self.id == "claude",
                        self.probe,
                    )
                    .ok()
                });
                let unchanged = actual.as_ref() == Some(&plan.previous);
                let verified = launched
                    && actual.as_ref().is_some_and(|a| {
                        a.scope == plan.target.scope
                            && a.label == plan.target.label
                            && a.workspace == plan.target.workspace
                    })
                    && Account::load(self.vault.as_ref(), &self.id, &plan.key).as_ref()
                        == Ok(&plan.target);
                let reopened = !terminated
                    || old_desktop.is_none_or(|(path, _)| {
                        (verified || unchanged)
                            && cleanup.active()
                            && self.prefs.matches_saved(&self.paths.root).unwrap_or(false)
                            && self.driver.desktop().is_ok_and(|v| v.is_none())
                            && self.driver.reopen(&path)
                    });
                Some(Outcome::Completed {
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
            describe(&plan.previous),
        );
        rows.info("전환할 계정", "Sign in as", describe(&plan.target));
        let detail = if id == "claude" {
            self.text(
                "공식 CLI로 직접 로그인합니다. Claude Desktop의 계정은 그대로입니다.",
                "Sign in through the official CLI. Claude Desktop uses a separate sign-in.",
            )
        } else if plan.desktop.is_some() {
            self.text("Codex를 정상 종료한 후 브라우저에서 직접 로그인합니다. 계정을 확인한 후에만 Codex를 다시 엽니다.","Codex will quit normally. Sign in through your browser. Codex reopens after identity verification.")
        } else {
            self.text("공식 CLI의 브라우저 로그인으로 기본 계정을 변경합니다. Codex 앱은 열지 않습니다.","Sign in through the official CLI in your browser. The closed Codex app will stay closed.")
        };
        rows.info("기본 로그인 변경", "Change default login", detail);
        if plan.before.selected.is_none() {
            rows.info("감시 범위","Monitoring",self.text(
                "기기 기록은 유지합니다. 이전 한도와 서버 이력 동의는 지우고, 인증이 불확실하면 한도 조회를 중지합니다.",
                "Device history stays. Previous limits and account-history consent are cleared. Limits pause if identity is uncertain."));
        }
        if plan.idle && !self.active_tool(id) {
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
                self.text("모든 작업을 저장한 후 진행하세요.", "Save your work first."),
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
            p.idle && self.prefs.monitors.get(&id) == Some(&p.before) && !self.active_tool(&id)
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
        if self.accounts.signing_in {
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
        match result{
            Some(Outcome::Preview(mut plan))=>{
                if sampled.elapsed()>=activity::SCAN_INTERVAL{plan.idle=false;}
                self.accounts.login=Some(plan);
            }
            Some(Outcome::Ready(plan))=>{
                if sampled.elapsed()>=activity::SCAN_INTERVAL || self.active_tool(&id){
                    self.message("작업 상태가 바뀌었습니다. 기본 로그인을 다시 확인하세요.","Session state changed. Review the default login again.");
                    return Ok(());
                }
                let resume=monitor.selected.is_none() && self.prefs.allows_limits(&id);
                if monitor.selected.is_none(){
                    // Invalidate dependent views before the official tool is
                    // allowed to change anything. A crash must fail closed.
                    let mut next=self.prefs.clone();
                    let m=next.monitor(&id)?;
                    m.account_history=false;
                    // A previous account's server history inputs are not
                    // valid for a different default. Preserve them only if
                    // the original account is verified during rollback.
                    m.fields.remove("profile_account");
                    m.fields.remove("profile_token");
                    m.profile_binding=None;
                    m.revision=opaque_id()?;
                    if resume{next.limits_disabled.push(id.clone());}
                    self.commit_connection(&id,next,None)?;
                    self.reset_activity();
                    self.mobile.invalidate();
                }
                self.start_official(id,Step::SignIn(plan,resume))?;
                return Ok(());
            }
            Some(Outcome::Added(account))=>self.save_profile(&id,account)?,
            Some(Outcome::Completed{verified,unchanged,resume,reopened,prior})=>{
                if unchanged && prior.selected.is_none(){
                    let mut next=self.prefs.clone();
                    if resume{next.limits_disabled.retain(|s|s!=&id);}
                    next.monitors.insert(id.clone(),prior);
                    self.commit_connection(&id,next,None)?;
                    if resume && self.prefs.cadence!=Cadence::Manual {self.refresh(&id,Reason::Timer);}
                }else if verified && resume{
                    let mut next=self.prefs.clone();
                    next.limits_disabled.retain(|s|s!=&id);
                    self.apply_preferences(next)?;
                    self.refresh(&id,Reason::User);
                }
                if verified && reopened {
                    self.message("기본 로그인과 워크스페이스를 확인했습니다.","Default sign-in and workspace verified.");
                }else if verified{
                    self.message("기본 계정을 확인했습니다. Codex를 직접 다시 여세요.","Default sign-in verified. Reopen Codex manually.");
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
