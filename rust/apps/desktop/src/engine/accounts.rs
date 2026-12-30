pub(super) mod browser;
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
    browser: Option<Box<browser::Browser>>,
    pub names: BTreeMap<String, String>,
    pub(super) saved_scopes: BTreeMap<String, String>,
    expanded: Option<String>,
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
    // The save button must still refer to the identity shown when clicked.
    // Picking an arbitrary signed-in folder has no displayed identity.
    Save(Option<String>),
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

    pub(super) fn method_label(&self, id: &str) -> Option<&'static str> {
        use providers::CodexSignIn::*;
        Some(match self.local_profiles.method(id)? {
            ChatGpt => self.text("ChatGPT 로그인", "ChatGPT sign-in"),
            ApiKey => self.text("API 키 연결", "API key connection"),
            AmazonBedrock => "Amazon Bedrock",
            Gcp => "Google Cloud",
        })
    }

    pub(super) fn login_problem(&self, id: &str) -> Option<&'static str> {
        match self.local_profiles.issue(id)? {
            Failure::AccessDenied if id == "codex" => Some(self.text(
                "공식 Codex 앱 또는 CLI와 실행 파일 경로를 확인하세요.",
                "Check the official Codex app or CLI and its executable path.",
            )),
            Failure::AccessDenied
            | Failure::Unavailable
            | Failure::Invalid
            | Failure::Unsupported => Some(if id == "codex" {
                self.text(
                    "Codex 앱 또는 CLI를 확인한 뒤 다시 시도하세요.",
                    "Check the Codex app or CLI, then try again.",
                )
            } else {
                self.text(
                    "Claude Code의 로그인과 폴더 접근 권한을 확인하세요.",
                    "Check your Claude Code sign-in and folder access.",
                )
            }),
            Failure::Waiting | Failure::RateLimited => Some(self.text(
                "잠시 후 다시 확인하세요.",
                "Wait a moment, then check again.",
            )),
            _ => None,
        }
    }

    pub(super) fn local_login(&self, id: &str) -> Option<coderim_presentation::LocalLogin> {
        if !self.local_profiles.enabled()
            || self.prefs.monitors.get(id).is_none_or(|m| m.paused)
            || (!self.prefs.collects(id) && !self.prefs.allows_limits(id))
        {
            return None;
        }
        let checking = self.checking_login(id);
        let identity = self.local_profiles.identity(id);
        let (title, detail) = if let Some(account) = identity {
            let mut detail = account.workspace.clone();
            if self
                .accounts
                .saved_scopes
                .values()
                .any(|s| s == &account.scope)
            {
                detail.push_str(self.text(" · 저장됨", " · Saved"));
            }
            (account.label.clone(), detail)
        } else if let Some(method) = self.method_label(id) {
            (
                method.into(),
                self.text(
                    "Codex에서 계정 이름을 제공하지 않았습니다.",
                    "Codex didn't provide an account name.",
                )
                .into(),
            )
        } else if checking {
            (
                self.text("로그인 확인 중…", "Checking sign-in…").into(),
                String::new(),
            )
        } else {
            let hint = if let Some(problem) = self.login_problem(id) {
                problem
            } else if self.prefs.collects(id) {
                self.text(
                    "이 Mac의 사용 기록 수집이 켜져 있습니다.",
                    "Usage collection is on for this Mac.",
                )
            } else {
                self.text(
                    "공식 도구에서 로그인 후 다시 확인하세요.",
                    "Sign in with the official tool, then check again.",
                )
            };
            (
                self.text("로그인 미확인", "Sign-in not verified").into(),
                hint.into(),
            )
        };
        Some(coderim_presentation::LocalLogin {
            verified: identity.is_some(),
            profile: coderim_presentation::Row {
                title,
                detail,
                action: (!checking).then(|| Action::Command("account-detect".into())),
            },
        })
    }

    pub(super) fn account_rows(&self, r: &mut Rows, id: &str) {
        if id == "codex"
            && self.accounts.signing_in
            && let Some(browser) = &self.accounts.browser
        {
            browser.rows(self, r);
            r.cmd("로그인 취소", "Cancel sign-in", "", "account-cancel");
            return;
        }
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
        // The first-run card already explains the local login. Keep the
        // distinction from a saved account visible when it is actionable.
        let local_only = self.local_profiles.enabled()
            && !self.accounts.job.busy()
            && self.accounts.review.is_none()
            && self.accounts.viewed.is_none()
            && self
                .prefs
                .monitors
                .get(id)
                .is_some_and(|m| !m.paused && m.accounts.is_empty())
            && (self.prefs.collects(id) || self.prefs.allows_limits(id));
        if self.paths.profile == Profile::Mac && self.accounts.visible && !local_only {
            if id == "codex" {
                r.info("계정 전환","Account switching",self.text(
                    "전환하면 Codex와 새 CLI 세션에 적용됩니다. 한도만 보려면 ‘한도 보기’를 선택하세요.",
                    "Switch changes the account for Codex and new CLI sessions. Use Limits to check a profile without switching."));
            } else {
                r.info("기본 로그인", "Default sign-in", self.text(
                    "CodeRim에서 다른 계정의 사용량이나 한도를 확인해도 기본 로그인은 유지됩니다.",
                    "Viewing usage or limits for another account keeps the default sign-in unchanged."));
            }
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
            if id == "codex" && self.login_cleanup.busy() {
                r.info(
                    "Codex 계정 전환 중…",
                    "Switching Codex account…",
                    self.text(
                        "Codex가 종료되면 저장한 계정을 적용하고 로그인을 확인합니다.",
                        "After Codex quits, the saved account will be applied and verified.",
                    ),
                );
            } else if self.accounts.signing_in {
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
        } else if !self.local_profiles.enabled() || monitor.is_some_and(|m| m.paused) {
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
                let mac = self.paths.profile == Profile::Mac;
                let open = self.accounts.expanded.as_ref() == Some(key);
                if mac
                    && selected == Some(key)
                    && (m.paused || !self.accounts.names.contains_key(key))
                {
                    r.info("선택한 프로필", "Selected profile", label);
                    continue;
                }
                if mac {
                    r.cmd(
                        if open { "접기" } else { "더보기" },
                        if open { "Show less" } else { "More" },
                        label,
                        format!("account-more/{key}"),
                    );
                }
                if mac && open && !m.paused && self.accounts.names.contains_key(key) {
                    r.cmd(
                        "새 CLI 열기…",
                        "Open new CLI…",
                        label,
                        format!("account-launch/{key}"),
                    );
                    if id == "claude" {
                        r.cmd(
                            "기본 로그인 전환…",
                            "Switch default login…",
                            label,
                            format!("account-login/{key}"),
                        );
                    } else if selected != Some(key) {
                        r.cmd(
                            "모니터링만 변경…",
                            "Change monitoring only…",
                            label,
                            format!("account-monitor/{key}"),
                        );
                    }
                }
                if mac && id == "codex" && !m.paused && self.accounts.names.contains_key(key) {
                    let current = self.local_profiles.identity(id).is_some_and(|local| {
                        self.accounts.saved_scopes.get(key) == Some(&local.scope)
                    });
                    if selected != Some(key) && self.prefs.allows_limits(id) {
                        r.cmd(
                            "한도만 보기",
                            "View limits only",
                            label,
                            format!("account-view/{key}"),
                        );
                    }
                    if !current {
                        r.cmd(
                            "Codex 계정 전환…",
                            "Switch Codex account…",
                            label,
                            format!("account-switch/{key}"),
                        );
                    }
                } else if selected == Some(key) {
                    if !mac {
                        r.info("감시 프로필", "Monitored profile", label);
                    }
                } else if !(mac && id == "codex") {
                    r.cmd(
                        "전환 미리보기",
                        "Review switch",
                        label,
                        format!("account-switch/{key}"),
                    );
                }
                if selected != Some(key) && (!mac || open) {
                    r.cmd(
                        "저장 계정 제거",
                        "Forget profile",
                        label,
                        format!("account-remove/{key}"),
                    );
                }
            }
        }
        if monitor.is_none_or(|m| m.accounts.len() < 12) {
            if self.paths.profile == Profile::Mac && monitor.is_some_and(|m| !m.paused) {
                r.cmd(
                    "공식 도구로 로그인",
                    "Sign in with the official tool",
                    self.text(
                        "별도 프로필을 자동으로 만듭니다. 기본 로그인은 그대로 유지됩니다.",
                        "Create a separate profile and keep the current default sign-in.",
                    ),
                    "account-new",
                );
            }
            let save = if self.local_profiles.enabled() {
                self.local_profiles
                    .pinnable(id)
                    .filter(|(profile, _)| {
                        !self.checking_login(id)
                            && !self
                                .accounts
                                .saved_scopes
                                .values()
                                .any(|s| s == &profile.scope)
                    })
                    .map(|(_, generation)| format!("account-save/{generation}"))
            } else {
                Some("account-save".into())
            };
            if let Some(action) = save {
                r.cmd(
                    "현재 기본 계정 저장",
                    "Save default account",
                    self.text("본인 확인 후 보관", "Verify before saving"),
                    action,
                );
            }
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
        let monitor = next.monitor(id)?;
        match account.save(self.vault.as_ref(), id, monitor) {
            Ok(key) => {
                if let Err(error) = next.save_after(&self.paths.root, &self.prefs) {
                    let _ = self.vault.remove(id, &key);
                    return Err(error.into());
                }
                self.prefs = next;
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
        self.accounts.saved_scopes.clear();
        let Some(m) = self.prefs.monitors.get(id) else {
            return;
        };
        for key in &m.accounts {
            if let Ok(profile) = Account::load(self.vault.as_ref(), id, key) {
                self.accounts
                    .saved_scopes
                    .insert(key.clone(), profile.scope);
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
        if let Some(source) = local_source(id) {
            self.discover_profile(source, Duration::from_secs(3));
        }
    }

    pub(super) fn account_action(&mut self, cmd: &str, arg: &str) -> Result<()> {
        if cmd == "account-close" {
            self.close_browser();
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
        if !self.accounts.visible {
            return Ok(());
        }
        if (self.accounts.job.busy() || self.login_cleanup.busy()) && cmd != "account-cancel" {
            if self.accounts.signing_in
                && let Ok(key) = arg.parse()
            {
                let intent = match cmd {
                    "account-browser" => browser::Intent::Open,
                    "account-copy" => browser::Intent::Copy,
                    "account-return" => browser::Intent::Return,
                    _ => return Ok(()),
                };
                self.browser_action(intent, key);
            }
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
        let default = id == "claude" && self.paths.default_claude_folder(&folder);
        match cmd {
            "account-detect" if !monitor.paused => {
                if let Some(source) = local_source(&id) {
                    self.discover_profile(source, Duration::ZERO);
                }
            }
            "account-more" if monitor.accounts.iter().any(|key| key == arg) => {
                self.accounts.expanded =
                    (self.accounts.expanded.as_deref() != Some(arg)).then(|| arg.to_owned());
            }
            "account-new"
                if self.paths.profile == Profile::Mac
                    && !monitor.paused
                    && monitor.accounts.len() < 12 =>
            {
                self.new_profile(id)?;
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
            "account-save" if !monitor.paused && monitor.accounts.len() < 12 => {
                let expected = if self.local_profiles.enabled() {
                    let Some((account, generation)) = self.local_profiles.pinnable(&id) else {
                        return Ok(());
                    };
                    if self.checking_login(&id) || arg.parse::<u64>().ok() != Some(generation) {
                        self.message(
                            "로그인 정보가 바뀌었습니다. 저장할 계정을 다시 확인하세요.",
                            "Sign-in changed. Check the account before saving.",
                        );
                        return Ok(());
                    }
                    Some(account.scope.clone())
                } else {
                    None
                };
                self.probe_account(id, folder, default, Work::Save(expected))?;
            }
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
            "account-switch" if id == "codex" && self.paths.profile == Profile::Mac => {
                self.review_login(id, arg.into())?;
            }
            "account-switch" | "account-monitor"
                if (cmd == "account-switch"
                    || (id == "codex" && self.paths.profile == Profile::Mac))
                    && monitor.selected.as_deref() != Some(arg)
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
                self.close_browser();
                if self.accounts.signing_in && !self.login_cleanup.busy() {
                    self.message(
                        "계정 추가를 취소했습니다. 기본 계정은 그대로입니다.",
                        "Account addition cancelled. Your default account is unchanged.",
                    );
                } else if self.accounts.signing_in && id == "codex" {
                    self.message(
                        "전환 취소 요청을 확인하고 있습니다.",
                        "Checking the cancellation request.",
                    );
                } else if self.accounts.signing_in {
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
                if matches!(work, Work::Save(_)) {
                    return identify(folder, default_folder, false);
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
                            paths.default_claude_folder(&paths.claude),
                        ),
                    }
                };
                // A signed-out default profile must not prevent switching to a
                // valid one. Never substitute the target's name for an unknown
                // current identity or infer one from the path.
                let current =
                    identify(root.clone(), default, needs_id(monitor.selected.as_deref())).ok();
                let target = match &work {
                    Work::Prepare(key) => key.as_deref(),
                    Work::Verify(review) => review.target.as_deref(),
                    Work::Save(_) => None,
                };
                let account = identify(folder, default_folder, needs_id(target))?;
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
        if let Work::Save(Some(expected)) = &work
            && (account.as_ref().map(|a| &a.scope).ok() != Some(expected)
                || self.local_profiles.identity(&id).map(|a| &a.scope) != Some(expected))
        {
            if let Some(source) = local_source(&id) {
                self.discover_profile(source, Duration::ZERO);
            }
            self.message(
                "현재 로그인을 다시 확인하세요. 계정은 저장하지 않았습니다.",
                "Check the current sign-in again. No account was saved.",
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
            Work::Save(_) => self.save_profile(&id, account)?,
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
