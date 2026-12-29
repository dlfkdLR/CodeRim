pub(super) mod official;
mod viewed;
use super::activity::ToolStatus;
use super::view::Rows;
use super::*;
use coderim_runtime::accounts::{self, Account, Probe, Review};
use coderim_runtime::settings::Monitor;
pub(super) use viewed::Viewed;

#[derive(Default)]
pub(super) struct List {
    pub visible: bool,
    pub owner: Option<String>,
    pub viewed: Option<(String, Provider)>,
    pub view_lookup: Option<Ticket>,
    pub login: Option<official::Plan>,
    pub signing_in: bool,
    pub names: BTreeMap<String, String>,
    pub linked: std::collections::BTreeSet<String>,
    pub review: Option<Review>,
    pub job: Job,
    inspection: Option<Inspection>,
}

struct Inspection {
    current: Option<Account>,
    tool: ToolStatus,
}

impl Inspection {
    // The result may have sat in the event queue or waited for the vault.
    // Never authorize a change with a delayed idle result.
    fn expire_if_stale(&mut self, sampled: Instant) {
        if self.tool == ToolStatus::Idle && sampled.elapsed() >= activity::SCAN_INTERVAL {
            self.tool = ToolStatus::Stale;
        }
    }
}

impl List {
    fn dismiss_review(&mut self) {
        self.login = None;
        self.review = None;
        self.inspection = None;
    }
}

pub(super) enum Work {
    Save,
    Prepare(Option<String>),
    Verify(Box<Review>),
}
pub(super) struct Probed {
    pub ticket: Ticket,
    pub sampled: Instant,
    pub id: String,
    pub monitor: Monitor,
    pub work: Work,
    pub account: std::result::Result<Account, Failure>,
    inspection: Option<Inspection>,
}

impl App {
    fn switch_status(&self, id: &str, inspection: &Inspection) -> ToolStatus {
        if self.active_tool(id) {
            ToolStatus::Busy
        } else {
            inspection.tool
        }
    }

    fn switch_rows(&self, r: &mut Rows, review: &Review, inspection: &Inspection) {
        let id = &review.provider;
        let profile = |account: Option<&Account>, default: bool| {
            let kind = if default {
                self.text("기본 로그인", "Default login")
            } else {
                self.text("저장한 프로필", "Saved profile")
            };
            if let Some(a) = account {
                let workspace = self.text("워크스페이스", "Workspace");
                format!("{kind} · {} · {workspace} {}", a.label, a.workspace)
            } else {
                format!(
                    "{kind} · {}",
                    self.text(
                        "계정과 워크스페이스 확인 불가",
                        "Account and workspace unavailable"
                    )
                )
            }
        };
        r.info(
            "현재 선택",
            "Current profile",
            profile(
                inspection.current.as_ref(),
                review.before.selected.is_none(),
            ),
        );
        r.info(
            "전환할 계정",
            "Switch to",
            profile(Some(&review.account), review.target.is_none()),
        );
        r.info(
            "적용 범위",
            "What changes",
            self.text(
                "CodeRim 모니터링과 여기서 새로 여는 CLI에만 적용합니다. 기본 로그인과 실행 중인 앱은 그대로 둡니다.",
                "This affects CodeRim monitoring and new CLI sessions launched here. Your default login and open apps stay unchanged.",
            ),
        );
        r.info(
            "보존할 기록",
            "What stays on this device",
            self.text(
                "로컬 사용량 기록을 유지합니다. 이전 한도와 계정 통계를 비우고 대기 중인 조회를 취소합니다.",
                "Local history stays. Previous limits and account statistics are cleared. Pending requests are cancelled.",
            ),
        );
        let tool = if id == "codex" {
            "Codex"
        } else {
            "Claude Code"
        };
        let status = self.switch_status(id, inspection);
        let detail = match status {
            ToolStatus::Busy => self.text(
                "사용 중인 세션이 있습니다. 직접 작업을 마치고 세션을 닫은 뒤 다시 확인하세요.",
                "Finish the active task and close its session, then check again.",
            ),
            ToolStatus::Unavailable => self.text(
                "작업 상태를 확인할 수 없습니다. 로컬 기록 접근을 확인하고 다시 시도하세요.",
                "Could not check activity. Check access to local records and try again.",
            ),
            ToolStatus::Stale => self.text(
                "검사 결과가 늦게 도착했습니다. 작업 상태를 다시 확인하세요.",
                "The result arrived late. Check sessions again before switching.",
            ),
            ToolStatus::Idle => self.text(
                "종료할 작업이 감지되지 않았습니다. 전환 직전에 다시 확인합니다.",
                "No active sessions detected. CodeRim will check again before switching.",
            ),
        };
        r.info(
            "종료할 작업",
            "Sessions to close",
            format!("{tool} · {detail}"),
        );
        if self.accounts.job.busy() {
            r.cmd(
                "계정과 작업 확인 중 · 취소",
                "Checking profiles and sessions · cancel",
                "",
                "account-cancel",
            );
            return;
        }
        if status == ToolStatus::Idle {
            r.cmd(
                "신원 확인 후 전환",
                "Verify and switch",
                "",
                "account-confirm",
            );
        } else {
            r.cmd(
                "작업 상태 다시 확인",
                "Check sessions again",
                "",
                "account-recheck",
            );
        }
        r.cmd("취소", "Cancel", "", "account-cancel");
    }

    pub(super) fn account_rows(&self, r: &mut Rows, id: &str) {
        if !matches!(id, "codex" | "claude") {
            return;
        }

        if self.login_cleanup.busy() && !self.accounts.job.busy() {
            r.info(
                "로그인 상태 확인 중…",
                "Checking sign-in status…",
                self.text(
                    "이전 로그인 확인이 끝나면 계정을 다시 관리할 수 있습니다.",
                    "Account controls will return after the previous sign-in is checked.",
                ),
            );
            return;
        }
        if let Some(plan) = &self.accounts.login {
            self.login_rows(r, plan, id);
            return;
        }
        if self.paths.profile == Profile::Mac && self.accounts.visible {
            r.info("기본 로그인", "Default sign-in", self.text(
                "공식 도구의 로그인입니다. 감시 대상 변경과 한도 미리보기는 이 로그인을 바꾸지 않습니다.",
                "The official tool controls sign-in. Monitoring and limit previews keep this login unchanged."));
            r.info("현재 감시", "Monitoring now", self.monitored_label(id));
        }
        if let Some((key, reading)) = &self.accounts.viewed
            && self.prefs.allows_limits(id)
            && let Some(label) = self.accounts.names.get(key)
        {
            r.info("한도만 보기", "Viewing limits only", label);
            self.preview_limits(r, reading, Timestamp::now());
            r.cmd("계정 목록으로", "Back to accounts", "", "account-cancel");
            return;
        }
        if let (Some(review), Some(inspection)) = (&self.accounts.review, &self.accounts.inspection)
            && review.provider == id
        {
            self.switch_rows(r, review, inspection);
            return;
        }
        if self.accounts.job.busy() {
            if self.accounts.signing_in {
                r.info(
                    "로그인 대기 중",
                    "Waiting for sign-in",
                    self.text(
                        "공식 로그인 창에서 계속하세요.",
                        "Continue in the official login window.",
                    ),
                );
            }
            r.cmd(
                "신원 확인 중 · 취소",
                "Checking identity · cancel",
                "",
                "account-cancel",
            );
            return;
        }
        if !self.accounts.visible {
            r.cmd(
                "계정 관리",
                "Manage accounts",
                self.text("수동 전환만 지원", "Manual switching only"),
                "accounts",
            );
            return;
        }
        let monitor = self.prefs.monitors.get(id);
        let selected = monitor.and_then(|m| m.selected.as_ref());
        if selected.is_some() {
            if self.paths.profile == Profile::Windows
                && !self.active_tool(id)
                && monitor.is_some_and(|m| !m.paused)
            {
                r.cmd(
                    "선택한 계정으로 CLI 열기",
                    "Launch CLI with this profile",
                    self.text(
                        "별도 터미널에서 새 세션 시작",
                        "New session in a separate terminal",
                    ),
                    "account-launch",
                );
            }
            r.cmd(
                "기본 로그인으로 돌아가기",
                "Use default login",
                "",
                "account-default",
            );
        } else {
            r.info(
                "현재 선택",
                "Active profile",
                self.text("기본 로그인", "Default login"),
            );
        }
        if let Some(m) = monitor {
            for key in &m.accounts {
                let label = self
                    .accounts
                    .names
                    .get(key)
                    .map(String::as_str)
                    .unwrap_or_else(|| self.text("연결 다시 확인", "Reconnect"));
                if self.paths.profile == Profile::Mac
                    && !m.paused
                    && self.accounts.names.contains_key(key)
                {
                    if self.accounts.linked.contains(key) {
                        r.info("기존 키체인 계정", "Linked Keychain account", label);
                        if id == "codex" {
                            r.info("계정 확인", "Account verification",self.text(
                                "한도 조회에는 같은 계정으로 로그인된 공식 프로필이 필요합니다. 로그인 폴더를 추가하면 연결됩니다.",
                                "Limits require a matching official sign-in. Add that profile directory to link it."));
                        }
                    } else {
                        r.cmd(
                            "새 CLI 열기…",
                            "Open new CLI…",
                            label,
                            format!("account-launch/{key}"),
                        );
                    }
                    r.cmd(
                        "기본 로그인 전환…",
                        "Switch default login…",
                        label,
                        format!("account-login/{key}"),
                    );
                }
                if selected == Some(key) {
                    r.info("감시 프로필", "Monitored profile", label);
                } else {
                    if id == "codex"
                        && self.paths.profile == Profile::Mac
                        && self.accounts.names.contains_key(key)
                        && self.prefs.allows_limits(id)
                        && !m.paused
                    {
                        r.cmd(
                            "한도만 보기",
                            "View limits only",
                            label,
                            format!("account-view/{key}"),
                        );
                    }
                    r.cmd(
                        "전환 미리보기",
                        "Review switch",
                        label,
                        format!("account-switch/{key}"),
                    );
                    r.cmd(
                        "저장 계정 제거",
                        "Forget profile",
                        label,
                        format!("account-remove/{key}"),
                    );
                }
            }
        }
        if monitor.is_none_or(|m| m.accounts.len() < 12) || !self.accounts.linked.is_empty() {
            self.previous_button(r, id);
            if self.paths.profile == Profile::Mac && monitor.is_some_and(|m| !m.paused) {
                r.cmd(
                    "공식 도구로 로그인",
                    "Sign in with the official tool",
                    self.text(
                        "새 폴더에서 별도 프로필로 추가합니다.",
                        "Add a separate profile in a new directory.",
                    ),
                    "account-new",
                );
            }
            r.cmd(
                "현재 기본 계정 저장",
                "Save default account",
                self.text("본인 확인 후 보관", "Verify before saving"),
                "account-save",
            );
            r.cmd(
                "로그인 폴더 추가",
                "Add signed-in profile",
                if id == "codex" {
                    "CODEX_HOME"
                } else {
                    "CLAUDE_CONFIG_DIR"
                },
                "account-add",
            );
        }
    }
    pub(super) fn save_profile(&mut self, id: &str, account: Account) -> Result<()> {
        let mut next = self.prefs.clone();
        // A verified official profile can replace a link to the same
        // principal even in a full list. Never match by the displayed email.
        let monitor = next.monitor(id)?;
        let link = monitor
            .accounts
            .iter()
            .enumerate()
            .find_map(|(index, key)| {
                let old = Account::load(self.vault.as_ref(), id, key).ok()?;
                (old.previous.is_some() && account.previous.is_none() && old.scope == account.scope)
                    .then(|| (index, key.clone(), old))
            });
        let revision = match &link {
            Some((_, key, _)) if monitor.selected.as_ref() == Some(key) => {
                Some(coderim_runtime::settings::opaque_id()?)
            }
            _ => None,
        };
        if let Some((index, _, _)) = &link {
            monitor.accounts.remove(*index);
        }
        match account.save(self.vault.as_ref(), id, monitor) {
            Ok(key) => {
                let mut selected = false;
                if let Some((index, old_key, old)) = &link {
                    if Account::load(self.vault.as_ref(), id, old_key).as_ref() != Ok(old) {
                        let _ = self.vault.remove(id, &key);
                        self.message(
                            "계정이 변경됐습니다. 다시 확인하세요.",
                            "The account changed. Review it again.",
                        );
                        return Ok(());
                    }
                    monitor.accounts.pop();
                    monitor.accounts.insert(*index, key.clone());
                    if let Some(revision) = revision {
                        monitor.selected = Some(key.clone());
                        monitor.revision = revision;
                        monitor.profile_binding = None;
                        monitor.account_history = false;
                        selected = true;
                    }
                }
                let saved = if selected {
                    self.commit_connection(id, next, None)
                } else {
                    next.save_after(&self.paths.root, &self.prefs)
                        .map(|()| self.prefs = next)
                        .map_err(Into::into)
                };
                if let Err(error) = saved {
                    let _ = self.vault.remove(id, &key);
                    return Err(error);
                }
                if let Some((_, old, _)) = link {
                    // Remove only our superseded metadata reference. The
                    // source Keychain entry and CLI profile are independent.
                    let _ = self.vault.remove(id, &old);
                    if selected {
                        self.resolve_profile(id);
                    }
                }
                self.load_names(id);
                self.message("확인된 프로필을 저장했습니다.", "Verified profile saved.");
            }
            Err(_) => self.message(
                "이미 저장했거나 보관소에 접근할 수 없습니다.",
                "Already saved or credential store unavailable.",
            ),
        }

        Ok(())
    }
    fn load_names(&mut self, id: &str) {
        self.accounts.names.clear();
        self.accounts.linked.clear();
        let Some(m) = self.prefs.monitors.get(id) else {
            return;
        };
        for key in &m.accounts {
            if let Ok(profile) = Account::load(self.vault.as_ref(), id, key) {
                if profile.previous.is_some() {
                    self.accounts.linked.insert(key.clone());
                }
                self.accounts.names.insert(
                    key.clone(),
                    format!("{} · {}", profile.label, profile.workspace),
                );
            }
        }
    }

    pub(super) fn open_accounts(&mut self, id: &str) {
        if !matches!(id, "codex" | "claude") || !self.services.contains_key(id) {
            return;
        }
        self.accounts = List {
            visible: true,
            owner: Some(id.into()),
            ..Default::default()
        };
        self.load_names(id);
    }

    pub(super) fn account_action(&mut self, cmd: &str, arg: &str) -> Result<()> {
        if cmd == "account-close" {
            self.accounts = List::default();
            return Ok(());
        }
        if cmd == "accounts" {
            if self.section == Section::Providers
                && let Some(id) = self.selected.clone()
            {
                self.open_accounts(&id);
            }
            return Ok(());
        }
        if !self.accounts.visible
            || ((self.accounts.job.busy() || self.login_cleanup.busy()) && cmd != "account-cancel")
        {
            return Ok(());
        }
        let Some(id) = self
            .accounts
            .owner
            .clone()
            .filter(|s| matches!(s.as_str(), "codex" | "claude"))
        else {
            return Ok(());
        };
        let monitor = self.prefs.monitor(&id)?.clone();
        let folder = if id == "codex" {
            self.paths.codex.clone()
        } else {
            self.paths.claude.clone()
        };
        let default = id == "claude" && folder == self.paths.home.join(".claude");
        match cmd {
            "account-new"
                if self.paths.profile == Profile::Mac
                    && !monitor.paused
                    && (monitor.accounts.len() < 12 || !self.accounts.linked.is_empty()) =>
            {
                let title = self
                    .text(
                        "새 프로필 폴더의 절대 경로",
                        "Full path for a new profile directory",
                    )
                    .into();
                let detail=self.text("아직 없는 폴더를 입력하세요. 공식 CLI 로그인 창을 엽니다. 프로필은 이 위치에 보관되며 목록에서 제거해도 유지됩니다.",
                    "Choose a new directory. The official CLI will open sign-in. Its profile stays there when forgotten in CodeRim.").into();
                self.request(
                    Effect::Input {
                        title,
                        detail,
                        secret: false,
                    },
                    Response::NewProfile(id),
                );
            }
            "account-login" => self.review_login(id, arg.into())?,
            "account-login-confirm" => self.confirm_login(id)?,
            "account-view"
                if id == "codex"
                    && self.paths.profile == Profile::Mac
                    && !monitor.paused
                    && self.prefs.allows_limits(&id)
                    && monitor.accounts.iter().any(|s| s == arg)
                    && self.accounts.names.contains_key(arg)
                    && monitor.selected.as_deref() != Some(arg) =>
            {
                self.view_saved_limits(monitor, arg.into())?;
            }
            "account-save" => self.probe_account(id, folder, default, Work::Save)?,
            "account-launch" => self.review_tool(&id, arg)?,
            "account-default" if monitor.selected.is_some() => {
                self.probe_account(id, folder, default, Work::Prepare(None))?
            }
            "account-add" => {
                let title = self
                    .text(
                        "기존 로그인 폴더의 절대 경로",
                        "Full path to a signed-in profile directory",
                    )
                    .into();
                let detail = self
                    .text(
                        "인증 파일은 복사하지 않습니다.",
                        "Your login files stay in their original folder.",
                    )
                    .into();
                self.request(
                    if self.paths.profile == Profile::Mac {
                        Effect::ChoosePath {
                            initial: None,
                            title: self
                                .text(
                                    "로그인된 프로필 폴더 선택",
                                    "Choose a signed-in profile folder",
                                )
                                .into(),
                            directory: true,
                        }
                    } else {
                        Effect::Input {
                            title,
                            detail,
                            secret: false,
                        }
                    },
                    Response::Folder(id),
                );
            }
            "account-switch"
                if monitor.selected.as_deref() != Some(arg)
                    && monitor.accounts.iter().any(|s| s == arg) =>
            {
                let account = Account::load(self.vault.as_ref(), &id, arg)
                    .map_err(|_| "Could not load profile")?;
                self.probe_account(
                    id,
                    account.folder,
                    account.default_folder,
                    Work::Prepare(Some(arg.into())),
                )?;
            }
            "account-confirm" | "account-recheck" => {
                let Some(review) = self.accounts.review.clone().filter(|r| r.provider == id) else {
                    return Ok(());
                };
                let Some(inspection) = &self.accounts.inspection else {
                    return Ok(());
                };
                if monitor != review.before {
                    self.accounts.dismiss_review();
                    self.message(
                        "설정이 변경되어 전환을 취소했습니다.",
                        "Settings changed. Switch cancelled.",
                    );
                    return Ok(());
                }
                let work = if cmd == "account-recheck" {
                    Work::Prepare(review.target.clone())
                } else if self.switch_status(&id, inspection) == ToolStatus::Idle {
                    if let Some(service) = self.services.get_mut(&id) {
                        // Keep the current readings while rejecting old in-flight replies.
                        service.cancel();
                    }
                    Work::Verify(Box::new(review.clone()))
                } else {
                    return Ok(());
                };
                self.probe_account(
                    id,
                    review.account.folder,
                    review.account.default_folder,
                    work,
                )?;
            }
            "account-cancel" => {
                if self.accounts.signing_in {
                    self.message(
                        "로그인을 취소했습니다. 기본 로그인과 한도 조회 설정을 확인하세요.",
                        "Sign-in cancelled. Review the default login and limit settings.",
                    );
                }
                self.accounts.signing_in = false;
                self.accounts.viewed = None;
                self.accounts.dismiss_review();
                self.accounts.job.cancel();
            }
            "account-remove" if monitor.accounts.iter().any(|s| s == arg) => {
                self.pending = Some(Pending::RemoveAccount(id, arg.into()))
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn probe_account(
        &mut self,
        id: String,
        folder: PathBuf,
        default_folder: bool,
        work: Work,
    ) -> Result<()> {
        if !self.accounts.visible || self.accounts.owner.as_ref() != Some(&id) {
            return Ok(());
        }
        self.accounts.viewed = None;
        if !matches!(work, Work::Verify(_)) {
            self.accounts.dismiss_review();
        }
        let monitor = self.prefs.monitor(&id)?.clone();
        let ticket = self.accounts.job.begin();
        let vault = self.vault.clone();
        let paths = self.paths.clone();
        let observed = self.profile_roots.get(&id).cloned();
        let imported_codex = id == "codex" && !self.accounts.linked.is_empty();
        let probe: Probe = self.probe;
        let post = self.post.clone();
        if !self.network.submit(move || {
            if !ticket.active() {
                return;
            }
            let mut inspection = None;
            let account = (|| {
                let config = vault
                    .config(&id, &monitor)
                    .map_err(|_| Failure::NeedsAuth)?;
                let needs_id = |key: Option<&str>| {
                    key.and_then(|key| Account::load(vault.as_ref(), &id, key).ok())
                        .is_some_and(|profile| profile.needs_codex_id(&id))
                };
                let identify = |path: PathBuf, default, require_id| {
                    if !ticket.active() {
                        return Err(Failure::Cancelled);
                    }
                    let mut request = providers::Request::new(&id, paths.profile, &paths.root);
                    request.cancelled = ticket.cancelled();
                    request.config = config.clone();
                    request.require_codex_account_id = require_id;
                    accounts::identify(request, path, default, probe)
                };
                if matches!(work, Work::Save) {
                    return identify(folder, default_folder, imported_codex);
                }
                let source = local_source(&id).ok_or(Failure::Unsupported)?;
                let (root, default) = if let Some(key) = &monitor.selected {
                    let saved = Account::load(vault.as_ref(), &id, key)?;
                    if observed.is_some_and(|path| path != saved.folder) {
                        return Err(Failure::Cancelled);
                    }
                    (saved.folder, saved.default_folder)
                } else {
                    match source {
                        Source::Codex => (paths.codex.clone(), false),
                        Source::Claude => (
                            paths.claude.clone(),
                            paths.claude == paths.home.join(".claude"),
                        ),
                    }
                };
                // A signed-out default profile must not prevent switching to a
                // valid one. Never substitute the target's name for an unknown
                // current identity or infer one from the path.
                let linked = |key: Option<&str>| -> std::result::Result<Option<Account>, Failure> {
                    let Some(key) = key else { return Ok(None) };
                    let saved = Account::load(vault.as_ref(), &id, key)?;
                    if saved.previous.is_none() {
                        return Ok(None);
                    }
                    coderim_runtime::legacy_vault::resolve(vault.as_ref(), &id, &saved).map(Some)
                };
                let current = linked(monitor.selected.as_deref())
                    .ok()
                    .flatten()
                    .or_else(|| {
                        identify(root.clone(), default, needs_id(monitor.selected.as_deref())).ok()
                    });
                let target = match &work {
                    Work::Prepare(key) => key.as_deref(),
                    Work::Verify(review) => review.target.as_deref(),
                    Work::Save => None,
                };
                let account = if let Some(saved) = linked(target)? {
                    if saved.folder != folder {
                        return Err(Failure::Cancelled);
                    }
                    if id == "codex" {
                        let active = identify(paths.codex.clone(), false, true)?;
                        if active.scope != saved.scope {
                            return Err(Failure::NeedsAuth);
                        }
                    }
                    saved
                } else {
                    identify(folder, default_folder, needs_id(target))?
                };
                // Probe activity last, after both potentially slow identity calls.
                // A second, independent discovery is required on confirmation.
                let tool = activity::check_switch(&paths, source, &root, &account.folder, &ticket);
                inspection = Some(Inspection { current, tool });
                Ok(account)
            })();
            if ticket.active() {
                post.send(Completed::Account(Box::new(Probed {
                    ticket,
                    sampled: Instant::now(),
                    id,
                    monitor,
                    work,
                    account,
                    inspection,
                })));
            }
        }) {
            self.accounts.job.cancel();
            self.accounts.dismiss_review();
            return Err("Could not schedule profile verification".into());
        }
        Ok(())
    }
    pub(super) fn probed(&mut self, result: Probed) -> Result<()> {
        let Probed {
            ticket,
            sampled,
            id,
            monitor,
            work,
            account,
            inspection,
        } = result;
        if !self.accounts.job.complete(&ticket) {
            return Ok(());
        }
        let previous = self.accounts.inspection.take();
        self.accounts.review = None;
        if !self.accounts.visible
            || self.accounts.owner.as_deref() != Some(&id)
            || self.prefs.monitors.get(&id) != Some(&monitor)
        {
            return Ok(());
        }
        if !self.prefs.matches_saved(&self.paths.root)? {
            self.message(
                "설정이 변경되어 요청을 취소했습니다.",
                "Settings changed. Request cancelled.",
            );
            return Ok(());
        }
        let Ok(account) = account else {
            self.message(
                "계정을 확인할 수 없어 기존 선택을 유지했습니다.",
                "Could not verify the account. Your selection is unchanged.",
            );
            return Ok(());
        };
        match work {
            Work::Save => self.save_profile(&id, account)?,
            Work::Prepare(key) => {
                if let Some(ref k) = key
                    && Account::load(self.vault.as_ref(), &id, k).as_ref() != Ok(&account)
                {
                    self.message(
                        "저장 당시와 계정이 다릅니다. 프로필을 다시 확인하세요.",
                        "This login changed. Review the saved profile.",
                    );
                    return Ok(());
                }
                let Some(mut inspection) = inspection else {
                    return Ok(());
                };
                inspection.expire_if_stale(sampled);
                self.accounts.inspection = Some(inspection);
                self.accounts.review = Some(Review {
                    provider: id,
                    target: key,
                    account,
                    before: monitor,
                });
            }
            Work::Verify(review) => {
                let (Some(previous), Some(mut inspection)) = (previous, inspection) else {
                    return Ok(());
                };
                let next = review.verified_settings(
                    &self.paths.root,
                    &self.prefs,
                    self.vault.as_ref(),
                    &account,
                );
                let Some(next) = next.ok().filter(|_| previous.current == inspection.current)
                else {
                    self.message(
                        "확인 중 계정 또는 설정이 바뀌었습니다. 이전 선택을 유지했습니다.",
                        "The profile or settings changed. Kept the previous selection.",
                    );
                    return Ok(());
                };
                inspection.expire_if_stale(sampled);
                if self.switch_status(&id, &inspection) != ToolStatus::Idle {
                    self.accounts.review = Some(*review);
                    self.accounts.inspection = Some(inspection);
                    self.message(
                        "작업 상태를 확인한 뒤 다시 시도하세요. 기존 선택을 유지했습니다.",
                        "Check active sessions and try again. Your selection is unchanged.",
                    );
                    return Ok(());
                }
                self.commit_connection(&id, next, None)?;
                self.resolve_profile(&id);
                self.configure_watches();
                self.refresh(&id, Reason::User);
                self.reset_activity();
                self.message(
                    "계정 전환을 확인했습니다. 로컬 기록은 유지됩니다.",
                    "Profile verified. Local history is preserved.",
                );
            }
        }
        Ok(())
    }
}

impl App {
    pub(super) fn history_delay(&self) -> Duration {
        Duration::from_secs(
            if self.paths.profile == Profile::Mac && self.prefs.history_five_minutes {
                300
            } else {
                900
            },
        )
    }
    pub(super) fn account_history(&mut self, reason: Reason) {
        if self
            .history_limited_until
            .is_some_and(|t| Instant::now() < t)
            || self.accounts.job.busy()
            || self.login_cleanup.pauses("codex")
        {
            return;
        }
        let Some(service) = self.services.get_mut("codex") else {
            return;
        };
        if !service.account_consent
            || self.prefs.monitors.get("codex").is_none_or(|m| m.paused)
            || service.account_job.busy()
            || (reason != Reason::User
                && (self.prefs.cadence == Cadence::Manual
                    || self.profile_retry.is_some_and(|at| at > Instant::now())))
        {
            return;
        }
        let monitor = self.prefs.monitors["codex"].clone();
        if !monitor.fields.contains("profile_token") || !monitor.fields.contains("profile_account")
        {
            return;
        }
        let ticket = service.account_job.begin();
        self.profile_retry = Some(Instant::now() + self.history_delay());
        let mut request = providers::Request::new("codex", self.paths.profile, &self.paths.root);
        request.cancelled = ticket.cancelled();
        let post = self.post.clone();
        let vault = self.vault.clone();
        let probe = self.probe;
        let week = self.prefs.week;
        let now = Timestamp::now().to_zoned(self.zone.clone());
        self.network.submit(move || {
            let result = coderim_runtime::profile::fetch(
                request,
                &monitor,
                vault.as_ref(),
                probe,
                &now,
                week,
            );
            if ticket.active() {
                post.send(Completed::History(ticket, result));
            }
        });
    }
}
