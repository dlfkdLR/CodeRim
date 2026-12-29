//! Only saved field names are needed here. Loading credentials belongs to
//! the worker after a successful registration, never to a sheet redraw.
use super::*;
use coderim_presentation::provider::{Choice, Status};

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

    pub(super) fn provider_choices(&self) -> Vec<Choice> {
        if !self.provider_list_active() {
            return Vec::new();
        }
        contract::catalog()
            .iter()
            .map(|d| {
                let id = &d.id;
                let guide = if self.prefs.ko { &d.guide_ko } else { &d.guide };
                let (status, detail) = if let Some(s) = self.services.get(id) {
                    let updated = s.provider.limits.updated_at;
                    if d.paid {
                        (
                            Status::Registered,
                            self.text(
                                "유료 확인은 상세에서 1회 승인",
                                "Approve a billable check in Settings",
                            )
                            .into(),
                        )
                    } else if s.busy() || s.local_job.busy() {
                        (
                            Status::Checking,
                            self.text("등록됨 · 확인 중…", "Added · Checking…").into(),
                        )
                    } else if self.prefs.monitors.get(id).is_some_and(|m| m.paused) {
                        (
                            Status::Registered,
                            self.text("등록됨 · 일시 중지", "Added · Paused").into(),
                        )
                    } else if let Some(error) = s.failure {
                        (
                            Status::Failed,
                            format!("{} · {}", self.text("등록됨", "Added"), self.failure(error)),
                        )
                    } else if updated.is_some() && self.prefs.show_time {
                        (
                            Status::Registered,
                            format!(
                                "{} · {}",
                                self.text("등록됨 · 마지막 성공", "Added · Last success"),
                                self.time(updated)
                            ),
                        )
                    } else {
                        (
                            Status::Registered,
                            self.status(s.provider.limits.state).into(),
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
                } else if self.usage.failed_add.as_deref() == Some(id) {
                    (
                        Status::SaveFailed,
                        self.text(
                            "등록 저장 실패 · 다시 추가하세요",
                            "Could not save · Add again",
                        )
                        .into(),
                    )
                } else {
                    (
                        Status::Ready,
                        if self
                            .prefs
                            .monitors
                            .get(id)
                            .is_some_and(|m| !m.fields.is_empty())
                        {
                            self.text("저장된 연결 정보 사용", "Use saved connection settings")
                                .into()
                        } else {
                            guide.clone()
                        },
                    )
                };
                Choice {
                    id: id.clone(),
                    status,
                    detail,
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
    /// Short, visible requirements for the sheet. The service's full guide
    /// remains in its help text and on the connection screen.
    fn setup_requirement(&self, d: &contract::Descriptor) -> String {
        let has = |field: &str| d.fields.iter().any(|s| s == field);
        match d.id.as_str() {
            "claude" => self
                .text(
                    "Claude Code 상태 줄 연결",
                    "Connect the Claude Code status line",
                )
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
