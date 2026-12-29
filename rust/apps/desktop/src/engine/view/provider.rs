//! Only saved field names are needed here. Loading credentials belongs to
//! the worker after a successful registration, never to a sheet redraw.
use super::*;
use coderim_presentation::provider::{Choice, Status};

#[derive(Clone, Copy)]
pub(super) struct MonitoringMode {
    pub short: &'static str,
    pub full: &'static str,
}

#[derive(Default)]
pub(in crate::engine) struct CatalogState {
    pub(in crate::engine) parent: Option<Section>,
    pub(in crate::engine) focus_history: bool,
    // No file path, login, or profile lookup on the presentation path.
    pub(in crate::engine) names: BTreeMap<String, (String, String)>,
    pub(in crate::engine) reports: BTreeMap<String, (String, Timestamp)>,
}

fn required_partner(id: &str) -> Option<&'static str> {
    match id {
        "devin" => Some("organization_id"),
        "qwencloud" => Some("sec_token"),
        "fireworks" => Some("account_id"),
        "kiro" => Some("profile_arn"),
        "vertexai" => Some("project_id"),
        "zed" => Some("user_id"),
        "stepfun" => Some("device_id"),
        "xai" => Some("team_id"),
        "litellm" | "llmproxy" | "sub2api" => Some("endpoint"),
        _ => None,
    }
}

impl App {
    pub(in crate::engine) fn provider_list_active(&self) -> bool {
        self.paths.profile == Profile::Mac
            && self.section == Section::Providers
            && self.selected.is_none()
            && self.pending.is_none()
            && !self.transfer.showing()
    }

    pub(in crate::engine) fn new_local_source(&self, id: &str) -> bool {
        self.paths.profile == Profile::Mac
            && local_source(id).is_some()
            && !self.prefs.monitors.contains_key(id)
    }

    pub(in crate::engine) fn offer_device_only(&self, id: &str) -> bool {
        self.new_local_source(id) && self.prefs.collects(id) && self.prefs.allows_limits(id)
    }

    pub(in crate::engine) fn can_register(&self, id: &str) -> bool {
        if contract::provider(id).is_none_or(|p| p.paid)
            || self.services.contains_key(id)
            || self.prefs.ordered.iter().any(|s| s == id)
            || self.prefs.monitors.get(id).is_some_and(|m| m.paused)
        {
            return false;
        }
        if local_source(id).is_some() || matches!(id, "ollama-local" | "wayfinder") {
            return true;
        }
        let Some(m) = self.prefs.monitors.get(id) else {
            return false;
        };
        let has = |field: &str| m.fields.contains(field);
        has("quota_file")
            || has("cost_file")
            || (["token", "credential", "api_key", "admin_key"]
                .into_iter()
                .any(has)
                && required_partner(id).is_none_or(has)
                && (id != "glm" || has("organization_id") == has("project_id")))
    }

    pub(in crate::engine) fn provider_retry(&self, id: &str) -> Option<String> {
        let service = self.services.get(id)?;
        if service.busy()
            || service.local_job.busy()
            || service.failure.is_none()
            || !self.prefs.allows_limits(id)
            || self.prefs.monitors.get(id).is_none_or(|m| m.paused)
            || contract::provider(id)?.paid
            || self.login_cleanup.pauses(id)
        {
            return None;
        }
        Some(format!("picker-retry/{id}/{}", self.notch_scope(id)?))
    }

    pub(super) fn matches_provider(&self, d: &contract::Descriptor, needle: &str) -> bool {
        if self.paths.profile == Profile::Mac {
            return coderim_presentation::provider::search_rank(
                needle,
                &d.id,
                d.display_name(),
                [&d.guide, &d.guide_ko],
            )
            .is_some();
        }
        let guide = if self.prefs.ko { &d.guide_ko } else { &d.guide };
        needle.is_empty()
            || d.id.contains(needle)
            || d.display_name().to_lowercase().contains(needle)
            || (d.id == "gemini" && "antigravity gemini".contains(needle))
            || guide.to_lowercase().contains(needle)
    }

    // Account-wide history is a separate opt-in. A disabled limit check
    // alone cannot tell us that only local data is being collected.
    pub(super) fn history_enabled(&self, id: &str) -> bool {
        id == "codex"
            && self.paths.profile == Profile::Mac
            && self.services.get(id).is_some_and(|s| s.account_consent)
    }

    pub(in crate::engine) fn focus_history_settings(&self, id: &str) -> bool {
        if id != "codex"
            || self.paths.profile != Profile::Mac
            || !self.services.contains_key(id)
            || self.prefs.monitors.get(id).is_none_or(|m| m.paused)
            || self.login_cleanup.pauses(id)
        {
            return false;
        }
        if self.history_enabled(id) && !self.prefs.collects(id) && !self.prefs.allows_limits(id) {
            return true;
        }
        self.section == Section::General && {
            let query = self.search.to_lowercase();
            ["이력", "history", "chatgpt"]
                .iter()
                .any(|key| query.contains(key))
        }
    }

    pub(super) fn monitoring_mode(&self, id: &str) -> Option<MonitoringMode> {
        if self.prefs.monitors.get(id).is_some_and(|m| m.paused) {
            let paused = self.text("일시 정지", "Paused");
            return Some(MonitoringMode {
                short: paused,
                full: paused,
            });
        }
        if local_source(id).is_none() || self.prefs.allows_limits(id) {
            return None;
        }
        let device = self.prefs.collects(id);
        let history = self.history_enabled(id);
        Some(if history && !self.history_configured() {
            MonitoringMode {
                short: self.text("ChatGPT 이력 설정 필요", "Finish ChatGPT history setup"),
                full: if device {
                    self.text(
                        "기기 사용량 · ChatGPT 이력 설정 필요 · 한도 꺼짐",
                        "Device usage · Finish ChatGPT history setup · Limits off",
                    )
                } else {
                    self.text(
                        "ChatGPT 이력 설정 필요 · 기기 기록과 한도 꺼짐",
                        "Finish ChatGPT history setup · Device usage and limits off",
                    )
                },
            }
        } else if history && device {
            MonitoringMode {
                short: self.text(
                    "기기 사용량 및 ChatGPT 이력",
                    "Device usage and ChatGPT history",
                ),
                full: self.text(
                    "기기 사용량 및 ChatGPT 이력 · 계정 한도 조회 꺼짐",
                    "Device usage and ChatGPT history · Account limits off",
                ),
            }
        } else if history {
            MonitoringMode {
                short: self.text("ChatGPT 이력만 표시", "ChatGPT history only"),
                full: self.text(
                    "ChatGPT 이력만 표시 · 기기 기록과 한도 꺼짐",
                    "ChatGPT history only · Device usage and limits off",
                ),
            }
        } else if device {
            MonitoringMode {
                short: self.text("기기 사용량만 표시", "Device usage only"),
                full: self.text(
                    "기기 사용량만 표시 · 계정 한도 조회 꺼짐",
                    "Device usage only · Account limits off",
                ),
            }
        } else {
            MonitoringMode {
                short: self.text("수집 꺼짐", "Collection off"),
                full: self.text(
                    "기기 사용량 수집 및 계정 한도 조회 꺼짐",
                    "Device usage and account limits off",
                ),
            }
        })
    }

    pub(super) fn provider_list_reading(
        &self,
        id: &str,
        state: State,
        headline: Option<&Window>,
    ) -> String {
        let mut detail = if let Some(mode) = self.monitoring_mode(id) {
            mode.full.to_owned()
        } else if state.readable()
            && let Some(head) = headline.filter(|w| self.visible_limit(w, Some(w)))
        {
            let mut value = format!("{} · {}", self.reading(head, true), self.limit_title(head));
            if state != State::Ready {
                value.push_str(" · ");
                value.push_str(self.status(state));
            }
            value
        } else {
            self.status(state).to_owned()
        };
        if local_source(id).is_some()
            && let Some(monitor) = self.prefs.monitors.get(id)
            && !monitor.paused
            && (self.prefs.collects(id) || self.prefs.allows_limits(id))
        {
            if monitor.selected.is_some() {
                detail.push('\n');
                detail.push_str(&self.monitored_label(id));
            } else if self.local_sign_in_detected(id) {
                detail.push('\n');
                detail.push_str(self.text("이 Mac · ", "This Mac · "));
                detail.push_str(&self.monitored_label(id));
            }
        }
        detail
    }

    /// A drag moves one visible item to another visible slot. Hidden slots
    /// stay fixed, even if a stale action arrives after the filter changed.
    pub(in crate::engine) fn reorder_filtered(&mut self, id: &str, to: &str) -> bool {
        let needle = self.search.trim().to_lowercase();
        let slots: Vec<_> = self
            .prefs
            .ordered
            .iter()
            .enumerate()
            .filter_map(|(i, key)| {
                self.matches_provider(contract::provider(key)?, &needle)
                    .then_some(i)
            })
            .collect();
        let pos = |key: &str| slots.iter().position(|i| self.prefs.ordered[*i] == key);
        let (Some(from), Some(to)) = (pos(id), pos(to)) else {
            return false;
        };
        if from == to {
            return false;
        }
        if from < to {
            for i in from..to {
                self.prefs.ordered.swap(slots[i], slots[i + 1]);
            }
        } else {
            for i in (to..from).rev() {
                self.prefs.ordered.swap(slots[i], slots[i + 1]);
            }
        }
        true
    }

    // Pairing can survive a temporarily unavailable relay. Describe the
    // change in sharing scope without promising that a reading was sent.
    pub(super) fn connection_detail(&self, mut detail: String) -> String {
        if self.paths.profile == Profile::Mac && self.prefs.mobile_paired {
            detail.push_str(self.text(
                "\niPhone 공유 대상에 추가됩니다.",
                "\nAdds this service to iPhone sharing.",
            ));
        }
        detail
    }

    pub(super) fn local_connection_detail(&self, id: &str, limits: bool) -> &'static str {
        match (self.paths.profile, self.prefs.collects(id), limits) {
            (Profile::Mac, true, false) => self.text(
                "이 Mac의 사용 기록만 수집합니다.",
                "Collect device usage only.",
            ),
            (Profile::Mac, false, true) => {
                self.text("계정 한도만 조회합니다.", "Check account limits only.")
            }
            (Profile::Mac, false, false) => self.text(
                "기기 기록 수집과 계정 한도 조회는 꺼진 상태로 유지됩니다.",
                "Device usage and account limits stay off.",
            ),
            _ => self.text(
                "이 기기의 로그와 계정 한도를 확인합니다.",
                "Read local usage logs and account limits.",
            ),
        }
    }

    pub(super) fn codex_cli_rows(&self, r: &mut Rows, connected: bool) {
        let saved = self
            .prefs
            .monitors
            .get("codex")
            .is_some_and(|m| m.fields.contains("codex_path"));
        // Connected tools already have a Manage connection disclosure.
        if connected {
            r.group("Codex CLI", "Codex CLI");
        } else if !self.disclosure(
            r,
            "connection",
            "Codex CLI",
            "Codex CLI",
            if saved {
                self.text("저장한 경로 사용", "Using a saved path")
            } else {
                self.text(
                    "CLI를 찾지 못할 때만 경로를 지정하세요.",
                    "Set a path only if CodeRim can’t find the CLI.",
                )
            },
        ) {
            return;
        }
        r.row(
            self.field_name("codex", "codex_path"),
            if saved {
                self.text("저장한 경로 사용", "Using a saved path")
            } else {
                self.text("선택 사항", "Optional")
            },
            Some(Action::Command("set/codex_path".into())),
        );
        r.cmd(
            "절대 경로 직접 입력",
            "Enter an absolute path",
            "",
            "edit-connection",
        );
        if saved {
            r.cmd(
                "저장한 경로 지우기",
                "Remove saved path",
                self.text(
                    "CLI를 자동으로 찾습니다.",
                    "Return to automatic CLI lookup.",
                ),
                "erase/codex_path",
            );
        }
    }

    pub(super) fn claude_status_line_rows(&self, r: &mut Rows, connected: bool) {
        let mac = self.paths.profile == Profile::Mac;
        // Keep the direct recovery path from Usage → Limits when a status
        // line is needed. Otherwise show these controls only on request.
        let needed = connected && self.prefs.allows_limits("claude");
        if mac
            && !needed
            && !self.disclosure(
                r,
                "statusline",
                "Claude 상태 줄",
                "Claude status line",
                self.text(
                    "계정 한도 조회에 필요합니다.",
                    "Required for account limits.",
                ),
            )
        {
            return;
        }
        r.group("Claude Code 연동", "Claude Code integration");
        if mac {
            r.info("Claude Desktop", "Claude Desktop", self.text(
                "Claude Code와 별도로 로그인합니다. 현재 두 계정이 같은지 확인할 수 없습니다.",
                "Claude Desktop signs in separately. We cannot verify whether the accounts match."
            ));
        }
        r.cmd(
            "Claude 상태 줄 연결",
            "Connect status line",
            self.text(
                "기존 상태 줄이 있으면 먼저 확인합니다.",
                "Keeps existing edits.",
            ),
            "claude-hook",
        );
        if mac
            && !self.disclosure(
                r,
                "statusline-management",
                "기존 상태 줄 관리",
                "Manage existing status line",
                self.text("교체 또는 연결 해제", "Replace or disconnect"),
            )
        {
            return;
        }
        r.cmd(
            "기존 상태 줄 교체",
            "Replace existing status line",
            self.text("확인 후 변경", "Requires confirmation"),
            "claude-replace",
        );
        r.cmd(
            "상태 줄 연결 해제",
            "Disconnect status line",
            self.text(
                "상태 줄만 해제합니다. 모니터링과 기존 기록은 유지됩니다.",
                "Disconnect only the status line. Keep monitoring and history.",
            ),
            "claude-remove",
        );
    }

    pub(super) fn provider_choices(&self) -> Vec<Choice> {
        if !self.provider_list_active() {
            return Vec::new();
        }
        contract::catalog()
            .iter()
            .map(|d| {
                let id = &d.id;
                let guide = if self.prefs.ko { &d.guide_ko } else { &d.guide };
                let added = |detail: &str| format!("{} · {detail}", self.text("추가됨", "Added"));
                let (status, detail) = if let Some(s) = self.services.get(id) {
                    let updated = s.provider.limits.updated_at;
                    if d.paid {
                        (
                            Status::Registered,
                            added(self.text(
                                "상세에서 유료 조회 승인",
                                "Approve a billable check in settings",
                            )),
                        )
                    } else if let Some(mode) = self.monitoring_mode(id) {
                        (Status::Registered, added(mode.full))
                    } else if s.busy() || s.local_job.busy() {
                        (Status::Checking, added(self.text("확인 중…", "Checking…")))
                    } else if let Some(error) = s.failure {
                        (Status::Failed, added(self.failure(error)))
                    } else if updated.is_some() && self.prefs.show_time {
                        (
                            Status::Registered,
                            added(&format!(
                                "{} {}",
                                self.text("마지막 성공", "Last success"),
                                self.time(updated)
                            )),
                        )
                    } else {
                        (
                            Status::Registered,
                            added(self.status(s.provider.limits.state)),
                        )
                    }
                } else if d.paid {
                    (
                        Status::Setup,
                        self.text(
                            "비용 발생 가능 · 유료 확인 1회",
                            "Check once · May incur charges",
                        )
                        .into(),
                    )
                } else if !self.can_register(id) {
                    (Status::Setup, self.setup_requirement(d))
                } else {
                    let mode = local_source(id).map(|_| {
                        let limits = !self.new_local_source(id) && self.prefs.allows_limits(id);
                        self.local_connection_detail(id, limits)
                    });
                    if self.usage.failed_add.as_deref() == Some(id) {
                        let failed = self.text(
                            "등록 저장 실패 · 다시 추가하세요",
                            "Could not save · Add again",
                        );
                        (
                            Status::SaveFailed,
                            mode.map_or_else(|| failed.into(), |mode| format!("{failed}\n{mode}")),
                        )
                    } else if let Some(mode) = mode {
                        let cue = if self.local_sign_in_detected(id) {
                            let found = self
                                .text("이 Mac에서 로그인 확인됨", "Sign-in detected on this Mac");
                            format!("{found}\n{mode}")
                        } else {
                            mode.into()
                        };
                        (Status::Ready, cue)
                    } else if self
                        .prefs
                        .monitors
                        .get(id)
                        .is_some_and(|m| !m.fields.is_empty())
                    {
                        (
                            Status::Ready,
                            self.text("저장된 연결 정보 사용", "Use saved connection settings")
                                .into(),
                        )
                    } else {
                        (Status::Ready, guide.clone())
                    }
                };
                Choice {
                    id: id.clone(),
                    status,
                    detail: if matches!(status, Status::Ready | Status::SaveFailed) {
                        self.connection_detail(detail)
                    } else {
                        detail
                    },
                    retry: self.provider_retry(id),
                }
            })
            .collect()
    }
}

impl App {
    pub(super) fn card_limit(
        &self,
        service: &Provider,
        w: &Window,
        head: Option<&Window>,
        surface: &str,
    ) -> bool {
        self.visible_limit(w, head)
            || (w.unit.as_deref() != Some("resets")
                && self.notch_scope(&service.id).is_some_and(|scope| {
                    self.usage
                        .expanded_limits
                        .contains(&format!("{surface}/{}/{scope}", service.id))
                }))
    }

    pub(super) fn extra_limits(
        &self,
        service: &Provider,
        surface: &str,
    ) -> Option<(String, Action)> {
        if self.paths.profile != Profile::Mac || self.prefs.show_extra {
            return None;
        }
        let head = service.headline(Profile::Mac);
        let count = service
            .limits
            .windows
            .iter()
            .filter(|w| Some(*w) != head && w.unit.as_deref() != Some("resets"))
            .count();
        if count == 0 {
            return None;
        }
        let key = format!(
            "{surface}/{}/{}",
            service.id,
            self.notch_scope(&service.id)?
        );
        let title = match (self.usage.expanded_limits.contains(&key), self.prefs.ko) {
            (true, true) => format!("추가 한도 {count}개 접기"),
            (true, false) => format!("Hide {count} additional limits"),
            (false, true) => format!("여기서만 한도 {count}개 더 보기"),
            (false, false) => format!("Show {count} more here"),
        };
        Some((title, Action::Command(format!("expand-limits/{key}"))))
    }

    pub(in crate::engine) fn toggle_extra_limits(&mut self, arg: &str) {
        let Some((surface, rest)) = arg.split_once('/') else {
            return;
        };
        let Some((id, _)) = rest.split_once('/') else {
            return;
        };
        let allowed = match surface {
            "notch" => self.prefs.visible,
            "usage" => {
                self.section == Section::Usage
                    && self.usage_tab() == usage::Tab::Limits
                    && self.source.as_str() == id
            }
            "detail" => self.section == Section::Providers && self.selected.as_deref() == Some(id),
            _ => false,
        };
        if allowed
            && let Some(service) = self.services.get(id)
            && self
                .extra_limits(&service.provider, surface)
                .is_some_and(|(_, action)| {
                    action == Action::Command(format!("expand-limits/{arg}"))
                })
            && !self.usage.expanded_limits.remove(arg)
        {
            self.usage.expanded_limits.insert(arg.into());
        }
    }
}

impl App {
    fn local_sign_in_detected(&self, id: &str) -> bool {
        self.local_profiles.enabled()
            && self
                .prefs
                .monitors
                .get(id)
                .is_none_or(|m| m.selected.is_none() && !m.paused)
            && (self.local_profiles.identity(id).is_some()
                || self.local_profiles.method(id).is_some())
    }

    /// Short, visible requirements for the sheet. The service's full guide
    /// remains in its help text and on the connection screen.
    fn setup_requirement(&self, d: &contract::Descriptor) -> String {
        let has = |field: &str| d.fields.iter().any(|s| s == field);
        match d.id.as_str() {
            "claude" => if self.local_sign_in_detected(&d.id) {
                self.text(
                    "이 Mac에서 로그인 확인됨 · 한도 조회 시 상태 줄 연결",
                    "Sign-in detected · Connect the status line for limits",
                )
            } else {
                self.text(
                    "기기 사용 기록 · 한도 조회 시 상태 줄 연결",
                    "Device history · Connect the status line for limits",
                )
            }
            .into(),
            "copilot" => self
                .text(
                    "토큰 또는 등록한 GitHub OAuth 앱",
                    "Token or registered GitHub OAuth app",
                )
                .into(),
            "gemini" | "gemini-cli" => self
                .text(
                    "토큰, Google 로그인 또는 한도 JSON",
                    "Token, Google sign-in or quota JSON",
                )
                .into(),
            "openai" => self
                .text("관리자 키 또는 API 키", "Admin key or API key")
                .into(),
            "jetbrains" => self
                .text("IDE의 AI 한도 XML 파일", "Your IDE’s AI quota XML file")
                .into(),
            "ollama" => self
                .text("API 키 또는 OLLAMA_API_KEY", "API key or OLLAMA_API_KEY")
                .into(),
            "windsurf" => self
                .text(
                    "계정 JSON 또는 로컬 요금제 파일",
                    "Account JSON or local plan file",
                )
                .into(),
            id => {
                let mut fields = Vec::new();
                if let Some(key) = required_partner(id) {
                    fields.push(self.field_name(id, key));
                }
                if let Some(key) = ["api_key", "token", "credential"]
                    .into_iter()
                    .find(|key| has(key))
                {
                    fields.push(self.field_name(id, key));
                }
                let mut hint = fields.join(" + ");
                if has("quota_file") {
                    hint.push_str(self.text(" 또는 사용량 JSON", " or usage JSON"));
                }
                hint
            }
        }
    }

    pub(in crate::engine) fn field_role(
        &self,
        d: &contract::Descriptor,
        key: &str,
    ) -> &'static str {
        let id = d.id.as_str();
        let accepts_file = d.fields.iter().any(|s| s == "quota_file");
        let required = required_partner(id) == Some(key)
            || matches!(
                key,
                "token" | "credential" | "api_key" | "access_key_id" | "deployment"
            )
            || (id == "azureopenai" && key == "endpoint");
        if (key == "quota_file" && id != "jetbrains")
            || key == "cost_file"
            || (id == "openai" && matches!(key, "admin_key" | "api_key"))
            || (required && accepts_file)
            || matches!(
                (id, key),
                ("ollama" | "copilot", "api_key" | "token")
                    | ("glm", "organization_id" | "project_id")
            )
        {
            self.text("연결 방식에 따라", "Depends on connection method")
        } else if key == "oauth_client_id" {
            self.text("브라우저 로그인 시 필요", "Required for browser sign-in")
        } else if key == "oauth_client_secret" {
            self.text(
                "로그인 앱에서 요구할 때만",
                "Only if required by your sign-in app",
            )
        } else if id == "jetbrains" && key == "quota_file" {
            self.text(
                "선택 사항 · 비우면 IDE 설정에서 찾기",
                "Optional · Look in IDE settings if blank",
            )
        } else if required {
            self.text("필수", "Required")
        } else {
            self.text("선택 사항", "Optional")
        }
    }

    pub(super) fn report_hint(&self, r: &mut Rows, d: &contract::Descriptor) {
        if self.paths.profile != Profile::Mac || !d.fields.iter().any(|s| s == "quota_file") {
            return;
        }
        let source = match d.id.as_str() {
            "jetbrains" => self.text(
                "IDE 옵션의 AIAssistantQuotaManager2.xml",
                "IDE options · AIAssistantQuotaManager2.xml",
            ),
            "windsurf" => self.text(
                "cachedPlanInfo JSON 또는 Windsurf/User/globalStorage/state.vscdb",
                "cachedPlanInfo JSON or Windsurf/User/globalStorage/state.vscdb",
            ),
            "deepseek" => self.text(
                "DeepSeek 사용량·비용 보고서 JSON",
                "DeepSeek usage and cost report JSON",
            ),
            "amp" => self.text(
                "Amp CLI의 잔여량 출력 JSON (displayText)",
                "Amp CLI credit output JSON (displayText)",
            ),
            "kiro" => self.text(
                "Kiro 사용량 내역 또는 Kiro CLI 출력 JSON",
                "Kiro usage breakdown or Kiro CLI JSON",
            ),
            "augment" => self.text(
                "Auggie 사용량 또는 Augment 크레딧 JSON",
                "Auggie usage or Augment credit JSON",
            ),
            "gemini" | "gemini-cli" => self.text(
                "Google Code Assist의 모델별 한도 JSON",
                "Google Code Assist model quota JSON",
            ),
            "groq" => self.text(
                "Groq 콘솔의 일별 활동 JSON",
                "Daily activity JSON from Groq Console",
            ),
            "mimo" => self.text("MiMo의 크레딧 사용 내역 JSON", "MiMo credit usage JSON"),
            "cursor" => self.text("Cursor 대시보드 사용량 JSON", "Cursor dashboard usage JSON"),
            "grok" => self.text("Grok 사용 한도 JSON", "Grok usage limit JSON"),
            "glm" => self.text("GLM 코딩 플랜 사용 한도 JSON", "GLM coding plan quota JSON"),
            "alibabatokenplan" => self.text(
                "Alibaba Token Plan의 사용량 JSON",
                "Alibaba Token Plan usage JSON",
            ),
            "minimax" => self.text("MiniMax 모델별 사용량 JSON", "MiniMax model usage JSON"),
            "kimi" => self.text("Kimi 코딩 플랜 사용량 JSON", "Kimi coding plan usage JSON"),
            _ => self.text(
                "서비스 또는 CLI에서 내보낸 사용량 요약 JSON",
                "Usage summary JSON exported by the service or CLI",
            ),
        };
        r.info("지원하는 보고 파일", "Supported report", source);
        if self
            .prefs
            .monitors
            .get(&d.id)
            .is_some_and(|m| m.fields.contains("quota_file") || m.fields.contains("cost_file"))
        {
            let at = self
                .catalog
                .reports
                .get(&d.id)
                .filter(|(scope, _)| self.services.get(&d.id).is_some_and(|s| s.scope() == scope))
                .map(|(_, at)| *at);
            let value = if self.prefs.show_time && at.is_some() {
                self.time(at)
            } else if at.is_some() {
                self.text("읽음", "Read").into()
            } else {
                self.text("아직 읽지 않음", "Not read yet").into()
            };
            r.info(
                "최근 보고서 읽기 · 이번 실행",
                "Last report read this session",
                value,
            );
        }
    }
}

impl App {
    pub(in crate::engine) fn monitored_label(&self, id: &str) -> String {
        if self.history_enabled(id)
            && !self.prefs.collects(id)
            && let Some(mode) = self.monitoring_mode(id)
        {
            return mode.short.into();
        }
        if self.local_profiles.enabled()
            && self.prefs.monitors.contains_key(id)
            && !self.prefs.collects(id)
            && !self.prefs.allows_limits(id)
        {
            return self
                .text(
                    "기기 기록과 한도 조회 꺼짐",
                    "Device usage and account limits off",
                )
                .into();
        }
        if self.local_profiles.enabled()
            && self
                .prefs
                .monitors
                .get(id)
                .is_none_or(|m| m.selected.is_none())
        {
            if self.prefs.monitors.get(id).is_some_and(|m| m.paused) {
                return self.text("일시 정지", "Paused").into();
            }
            if let Some(account) = self.local_profiles.identity(id) {
                return if account.workspace.is_empty() || account.workspace == account.label {
                    account.label.clone()
                } else {
                    format!("{} · {}", account.label, account.workspace)
                };
            }
            if let Some(method) = self.method_label(id) {
                return method.into();
            }
            return if self.checking_login(id) {
                self.text("이 Mac의 로그인 확인 중…", "Checking local sign-in…")
                    .into()
            } else if self.prefs.collects(id) && !self.prefs.allows_limits(id) {
                self.text("이 Mac의 사용 기록", "Usage on this Mac").into()
            } else if self.prefs.collects(id) {
                self.text(
                    "기기 기록 · 로그인 미확인",
                    "Device history · Sign-in not verified",
                )
                .into()
            } else {
                self.text("로그인 미확인", "Sign-in not verified").into()
            };
        }
        let label = self
            .prefs
            .monitors
            .get(id)
            .and_then(|m| m.selected.as_ref())
            .map_or_else(
                || self.text("기본 로그인", "Default login"),
                |key| {
                    self.catalog
                        .names
                        .get(id)
                        .filter(|(saved, _)| saved == key)
                        .map_or_else(
                            || self.text("저장한 프로필", "Saved profile"),
                            |(_, label)| label.as_str(),
                        )
                },
            );
        format!("{} · {label}", self.text("감시 중", "Monitoring"))
    }
}
