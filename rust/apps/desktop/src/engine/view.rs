use super::*;
mod analysis;
mod dashboard;
mod limits;
mod notch;
mod provider;
use analytics::Range;
use coderim_contracts::{Period, Window};
use coderim_domain::limits::pace;
use coderim_presentation::{Controls, Edge, Ring, RingStyle, Row, Size, count};
use coderim_storage::Dimension;
pub(super) use provider::CatalogState;

pub(super) struct Rows {
    ko: bool,
    list: Vec<Row>,
    form: coderim_presentation::Form,
}
impl Rows {
    fn text<'a>(&self, ko: &'a str, en: &'a str) -> &'a str {
        if self.ko { ko } else { en }
    }
    pub(super) fn row(
        &mut self,
        title: impl Into<String>,
        detail: impl Into<String>,
        action: Option<Action>,
    ) {
        self.list.push(Row {
            title: title.into(),
            detail: detail.into(),
            action,
        });
    }
    pub(super) fn info(&mut self, ko: &str, en: &str, detail: impl Into<String>) {
        self.row(self.text(ko, en), detail, None);
    }
    pub(super) fn cmd(
        &mut self,
        ko: &str,
        en: &str,
        detail: impl Into<String>,
        cmd: impl Into<String>,
    ) {
        self.row(self.text(ko, en), detail, Some(Action::Command(cmd.into())));
    }
    pub(super) fn toggle(&mut self, ko: &str, en: &str, enabled: bool, key: &str) {
        self.form.switches.insert(self.list.len(), enabled);
        self.cmd(ko, en, self.on(enabled), key);
    }
    pub(super) fn group(&mut self, ko: &str, en: &str) {
        self.form
            .groups
            .insert(self.list.len(), self.text(ko, en).to_owned());
    }
    fn on(&self, enabled: bool) -> &'static str {
        if enabled {
            self.text("켬", "On")
        } else {
            self.text("끔", "Off")
        }
    }
}

type FieldName = BTreeMap<String, String>;

/// Counted units are adapter constants. Keep unknown free text out of
/// screen-sharing mode, just like the service's formatted display value.
fn quantity(n: i64, unit: Option<&str>, prefs: &Settings, summary: bool) -> String {
    let value = count(n, summary && prefs.compact);
    let Some(unit) = unit.filter(|s| !s.is_empty()) else {
        return value;
    };
    let (prefix, suffix) = match unit {
        "requests" => ("요청 ", "회"),
        "credits" => ("", " 크레딧"),
        "tokens" => ("", " 토큰"),
        "models" => ("모델 ", "개"),
        "resets" => ("초기화 ", "회"),
        "flows" => ("플로 ", "개"),
        "predictions" => ("예측 ", "회"),
        "points" => ("", " 포인트"),
        "hours" => ("", "시간"),
        "requests/min" => ("분당 요청 ", "회"),
        "hits/min" => ("분당 접근 ", "회"),
        "tokens/min" => ("분당 ", " 토큰"),
        "quota" => ("한도 ", "개"),
        "USD" | "EUR" | "CNY" | "kWh" | "MB" | "ms" | "DIEM" | "AFP" | "Bobcoins" => {
            return format!("{value} {unit}");
        }
        _ if prefs.privacy => return value,
        _ => return format!("{value} {unit}"),
    };
    if prefs.ko {
        format!("{prefix}{value}{suffix}")
    } else {
        let label = if n == 1 {
            unit.trim_end_matches('s')
        } else {
            unit
        };
        format!("{value} {label}")
    }
}

impl App {
    pub(super) fn field_name(&self, id: &str, key: &str) -> String {
        static LABELS: std::sync::LazyLock<BTreeMap<String, FieldName>> =
            std::sync::LazyLock::new(|| {
                serde_json::from_str(contract::CONNECTION_FIELDS).expect("verified field labels")
            });
        let label = match (id, key) {
            ("codex", "profile_account") => "account_id",
            ("codex", "profile_token") => {
                return self
                    .text("승인된 계정 API 토큰", "Authorized account API token")
                    .into();
            }
            _ => contract::connection_label_key(id, key),
        };
        LABELS
            .get(label)
            .and_then(|name| name.get(if self.prefs.ko { "ko" } else { "en" }))
            .cloned()
            .unwrap_or_else(|| key.replace('_', " "))
    }

    pub(super) fn snapshot(&self, now: Timestamp) -> Snapshot {
        let p = &self.prefs;
        Snapshot {
            generated_at: self.published.unwrap_or(now),
            providers: p
                .ordered
                .iter()
                .filter_map(|id| self.services.get(id).map(|s| s.provider.clone()))
                .collect(),
        }
        .evaluated(self.paths.profile, now, &self.zone)
    }
    pub(super) fn render(&self) -> DesktopState {
        let p = &self.prefs;
        let now = Timestamp::now();
        let snapshot = self.snapshot(now);
        let rings = snapshot
            .providers
            .iter()
            .map(|s| self.ring(s, now))
            .collect();
        let mut rows = Rows {
            ko: p.ko,
            list: Vec::new(),
            form: Default::default(),
        };
        let account_id = self.accounts.owner.as_deref().filter(|_| {
            self.paths.profile == Profile::Mac
                && self.accounts.visible
                && !p.privacy
                && !self.transfer.showing()
        });
        let account_prompt = account_id.is_some()
            && matches!(
                self.pending,
                Some(Pending::OpenTool(_) | Pending::RemoveAccount(..))
            );
        if self.transfer.showing() {
            self.migration_rows(&mut rows);
        } else if let Some(pending) = &self.pending {
            if let Pending::SignIn(id) = pending {
                if id == "copilot" {
                    rows.info(
                        "GitHub 프로필 읽기",
                        "Read your GitHub profile",
                        "read:user",
                    );
                } else {
                    rows.info(
                        "Google Cloud 권한",
                        "Google Cloud permissions",
                        "cloud-platform",
                    );
                    rows.info("권한 범위 확인","Review the scope",self.text("이메일을 확인하고 IAM 설정에 따라 클라우드 데이터를 조회·수정·삭제할 수 있습니다.","This scope can read email and view, change or delete Cloud data within your IAM permissions."));
                    rows.info(
                        "권한이 제한된 계정 사용",
                        "Use a restricted account",
                        self.text(
                            "이 앱은 사용량을 조회합니다. 요청 범위가 넓으면 취소하세요.",
                            "CodeRim checks usage. Cancel if these permissions are too broad.",
                        ),
                    );
                }
            }
            if let Pending::OpenTool(launch) = pending
                && account_prompt
            {
                self.launch_rows(&mut rows, launch);
            }
            let detail=match pending{
                Pending::SignIn(_)=>self.text("기본 브라우저에서 권한을 확인하세요. 승인하면 이 서비스의 액세스 토큰을 OS 보관소에 저장하고 기존 토큰을 대체합니다.","Review access in your browser. Approval replaces this provider’s access token in your OS credential store."),
                Pending::OpenTool(_)=>self.text("프로필을 다시 확인한 뒤 새 터미널에서 CLI를 실행합니다. 감시 프로필, 기존 세션과 기본 로그인은 그대로입니다.","Recheck the profile and open a new terminal. Monitoring, existing sessions and the default login stay unchanged."),
                Pending::DiscardKept(_)=>self.text("선택한 보관본의 모든 서비스 기록을 영구 삭제합니다. 현재 기록, 다른 보관본과 원본은 유지합니다.","Permanently delete all providers in this retained history. Keep active records, other copies and originals."),
                Pending::PurgeCopies=>self.text("비활성 사본을 영구 삭제합니다. 원본과 활성 기록은 유지됩니다.","Permanently delete inactive copies. Active records and originals are preserved."),
                Pending::Rollback=>self.text("이전 후 변경된 기록이 없을 때만 복사본을 비활성화하고 모니터링을 중지합니다. 원본은 유지됩니다.","Deactivate unchanged copies and stop monitoring. Original data stays intact."),
                Pending::Pair(_)=>self.text("확인하면 QR 코드를 요청합니다. iPhone 승인 뒤에만 공유를 시작합니다.","Confirm to request a QR code. Sharing starts only after you approve on iPhone."),
                Pending::Clear(_)=>self.text("현재 기록과 모든 보관본에서 이 서비스의 집계를 지웁니다. 임시 복구 사본은 폐기하며 원본 로그는 유지합니다.","Clear this provider in active and retained histories, discard temporary recovery copies and exclude past events from reimport. Original logs stay intact."),
                Pending::RemoveSetting(id,key) if providers::connection::destination(id,key)=>self.text("보관소에서 이 설정을 삭제합니다. 연결 대상이 바뀌면 이 서비스의 기존 키도 삭제됩니다.","Remove this setting from the credential store. Changing the destination also removes this service’s saved keys."),
                Pending::RemoveSetting(_,_)=>self.text("OS 보관소에서 이 설정을 삭제합니다.","Remove this setting from the OS credential store."),
                Pending::AllowPaid(_)=>self.text("이번 확인에 한해 비용이 발생할 수 있는 요청을 허용합니다.","Allow this check once. The provider may charge for it."),
                Pending::ReplaceHook=>self.text("현재 상태 줄을 백업한 뒤 CodeRim 상태 줄로 바꿉니다.","Back up and replace the existing status line."),
                Pending::RemoveAccount(_,_)=>self.text("저장한 프로필 참조만 제거합니다. 원래 도구의 로그인은 유지됩니다.","Forget the saved profile. The original tool stays signed in."),
                Pending::RemoveHook=>self.text("이 앱이 추가한 상태 줄과 세션 등록을 해제합니다.","Remove this app’s status line and session registration."),
            };
            let detail = if let Pending::Clear(id) = pending {
                let provider =
                    contract::provider(id).map_or(id.as_str(), |provider| provider.display_name());
                format!(
                    "{provider} · {} · {} {} · {} {}. {detail}",
                    self.text("현재 기록", "Active history"),
                    self.text("보관본", "Retained histories"),
                    self.transfer.kept.len(),
                    self.text("임시 복구 사본", "Temporary copies"),
                    self.transfer.copies.len()
                )
            } else {
                detail.to_owned()
            };
            let expired = matches!(pending, Pending::Pair(consent) if !consent.current(self));
            if expired {
                rows.info(
                    "공유 범위 변경",
                    "Sharing changed",
                    self.text("취소하고 다시 확인하세요.", "Cancel and review again."),
                );
                rows.cmd("취소", "Cancel", "", "cancel");
            } else if matches!(pending, Pending::Pair(_)) {
                self.phone_preview(&mut rows, false, Some(&detail));
            } else {
                rows.cmd("확인", "Confirm", detail, "confirm");
                rows.cmd("취소", "Cancel", "", "cancel");
            }
        }
        let accounts = account_id.map(|id| {
            let mut panel = Rows {
                ko: p.ko,
                list: Vec::new(),
                form: Default::default(),
            };
            if account_prompt {
                panel.list = std::mem::take(&mut rows.list);
            } else {
                self.account_rows(&mut panel, id);
            }
            coderim_presentation::AccountPanel {
                provider: id.into(),
                rows: panel.list,
                busy: self.accounts.job.busy() || self.login_cleanup.busy(),
                reviewing: account_prompt
                    || self.accounts.login.is_some()
                    || self.accounts.review.is_some()
                    || self.accounts.viewed.is_some(),
            }
        });
        if !self.transfer.showing() && (self.pending.is_none() || account_prompt) {
            match self.section {
                Section::General => self.general(&mut rows),
                Section::Usage => self.usage(&mut rows, &snapshot),
                Section::Providers => self.providers(&mut rows, &snapshot, now),
                Section::Notch => self.notch(&mut rows),
                Section::Diagnostics => self.diagnostics(&mut rows, &snapshot),
                Section::Information => self.information(&mut rows),
            }
            self.focus_rows(&mut rows);
        }
        let chart = if self.pending.is_none()
            && let Some(chart) = self.conversation_chart()
        {
            Some(chart)
        } else if self.section == Section::Usage && self.pending.is_none() {
            self.analysis
                .as_ref()
                .filter(|a| a.stats.unavailable == 0 || a.stats.events > 0)
                .map(|a| {
                    let label = contract::provider(self.source.as_str())
                        .map(|d| d.display_name())
                        .unwrap_or("");
                    let mut title = format!(
                        "{} · {}",
                        label,
                        self.text("이 기기의 토큰", "Device tokens")
                    );
                    if !p.privacy
                        && let Some(model) = &a.selection.model
                    {
                        title.push_str(" · ");
                        title.push_str(model);
                    }
                    a.chart(&title, p.ko, self.source == Source::Codex && p.show_cost)
                })
        } else {
            None
        };
        let status = if !self.banner.is_empty() {
            self.banner.clone()
        } else if self
            .services
            .values()
            .any(|s| s.busy() || s.local_job.busy())
        {
            self.text("사용량 갱신 중…", "Refreshing usage…").to_owned()
        } else if self.services.is_empty() {
            self.text(
                "서비스를 선택해 시작하세요.",
                "Choose a provider to get started.",
            )
            .to_owned()
        } else {
            format!("CodeRim Preview · {}", self.cadence())
        };
        if self.paths.profile == Profile::Mac {
            for (index, row) in rows.list.iter().enumerate() {
                match row.action.as_ref() {
                    Some(Action::Command(key)) => {
                        if let Some(options) = self.options(key) {
                            rows.form.menus.insert(index, options);
                        }
                    }
                    Some(Action::ToggleVisible) => {
                        rows.form.switches.insert(index, p.visible);
                    }
                    Some(Action::ToggleHover) => {
                        rows.form.switches.insert(index, p.hover);
                    }
                    Some(Action::ToggleAlerts) => {
                        rows.form.switches.insert(index, p.thresholds);
                    }
                    Some(Action::SetPrivacy(value)) => {
                        rows.form.switches.insert(index, !value);
                    }
                    _ => {}
                }
            }
        }
        let mut usage = self.usage_page(&snapshot, now);
        if let Some(page) = usage.as_mut() {
            self.focus_section(page);
        }
        DesktopState {
            accounts,
            form: rows.form,
            widget_revision: self.widget_revision,
            rings,
            chart,
            usage,
            request: self.effect.as_ref().map(|r| r.0.clone()),
            controls: p.controls,
            ring_style: p.style,
            accent: p.accent,
            gradient: p.gradient,
            animate_gradient: p.animate_gradient && !p.reduce_motion,
            folded_arcs: p.folded_arcs,
            expand_serial: self.activity.expand,
            task_revision: self.activity.revision,
            activity: self.activity_rows(now),
            edge: p.edge,
            size: p.size,
            offset: p.offset,
            macos_offset_points: p.macos_offset_points,
            windows_position: p.windows_position,
            hover: p.hover,
            visible: p.visible,
            alerts: p.thresholds,
            task_banners: p.completion
                && (self.paths.profile == Profile::Windows || p.completion_banners),
            privacy: p.privacy,
            ko: p.ko,
            reduce_motion: p.reduce_motion,
            remaining: p.remaining,
            selected_provider: self.selected.clone(),
            provider_choices: self.provider_choices(),
            added_providers: (self.paths.profile == Profile::Mac
                && self.section == Section::Providers
                && self.selected.is_none()
                && self.pending.is_none()
                && !self.transfer.showing())
            .then(|| p.ordered.clone()),
            limits_disabled: p.limits_disabled.clone(),
            collection_disabled: p.collection_disabled.clone(),
            section: self.section,
            reviewing: (self.pending.is_some() && !account_prompt) || self.transfer.showing(),
            usage_details: p.show_detail,
            rows: rows.list,
            search: self.search.clone(),
            status,
            notification: self.notice.clone(),
        }
    }

    fn cadence(&self) -> String {
        match self.prefs.cadence {
            Cadence::Automatic => self.text("자동", "Automatic").into(),
            Cadence::Manual => self.text("수동", "Manual").into(),
            mode => match mode.seconds() {
                Some(30) => self.text("30초", "30 seconds").into(),
                _ => format!(
                    "{} {}",
                    mode.seconds().unwrap_or(60) / 60,
                    self.text("분", "min")
                ),
            },
        }
    }
    pub(super) fn time(&self, value: Option<Timestamp>) -> String {
        value
            .map(|t| {
                t.to_zoned(self.zone.clone())
                    .strftime("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|| "—".to_owned())
    }
    fn status(&self, state: State) -> &'static str {
        match state {
            State::Ready => self.text("확인됨", "Ready"),
            State::Partial => self.text("일부 기록", "Partial"),
            State::Stale => self.text("오래됨", "Stale"),
            State::Loading => self.text("응답 대기", "Waiting"),
            State::NeedsAuth => self.text("로그인 필요", "Sign in"),
            State::Disabled => self.text("꺼짐", "Off"),
            State::AccessDenied => self.text("접근 거절", "Access denied"),
            State::Unsupported => self.text("미지원", "Unsupported"),
            State::Error => self.text("오류", "Error"),
            State::Unavailable => self.text("미확인", "Unavailable"),
        }
    }
    fn failure(&self, error: Failure) -> &'static str {
        match error {
            Failure::NeedsAuth => self.text(
                "로그인 또는 연결 설정이 필요합니다.",
                "Sign in or update connection settings.",
            ),
            Failure::AccessDenied => self.text(
                "권한과 조직 선택을 확인하세요.",
                "Check permissions and organization.",
            ),
            Failure::Unsupported => self.text(
                "이 환경에서 지원되지 않습니다.",
                "Unavailable on this system.",
            ),
            Failure::RateLimited => self.text(
                "요청이 제한됐습니다. 잠시 뒤 다시 시도하세요.",
                "Rate limited. Retry later.",
            ),
            Failure::PaidConsent => self.text(
                "요청 비용을 확인하고 동의하세요.",
                "Review request charges before allowing validation.",
            ),
            Failure::Waiting => self.text(
                "새 Claude Code 세션에서 첫 응답을 받으세요.",
                "Get a first response in a new Claude Code session.",
            ),
            Failure::Invalid => self.text(
                "응답 형식을 확인할 수 없습니다. 연결을 다시 확인하세요.",
                "Unexpected response. Check this connection.",
            ),
            Failure::Unavailable => self.text(
                "연결을 확인한 뒤 다시 시도하세요.",
                "Check connectivity and retry.",
            ),
            Failure::Cancelled => self.text("취소됨", "Cancelled"),
        }
    }

    fn limit_kind(
        &self,
        provider: &str,
        w: &Window,
        headline: Option<&Window>,
    ) -> coderim_presentation::notch::LimitKind {
        use coderim_presentation::notch::LimitKind::*;
        if w.unit.as_deref() == Some("resets") {
            ResetCredit
        } else if headline == Some(w) {
            Headline
        } else if matches!(
            (provider, w.id.as_str()),
            ("deepinfra", "month")
                | ("litellm", "key")
                | ("openrouter", "lifetime")
                | ("zoommate", "today" | "history")
                | ("poe", "today" | "week" | "history")
        ) || (provider == "poe" && w.id.starts_with("recent-"))
            || matches!(
                w.id.as_str(),
                "spend"
                    | "monthly-spend"
                    | "cost"
                    | "charges"
                    | "overage"
                    | "owed"
                    | "billable"
                    | "actual"
                    | "account-usage"
                    | "ledger"
            )
        {
            Spend
        } else if matches!(
            (provider, w.id.as_str()),
            ("amp", "workspace") | ("factory", "extra") | ("minimax", "points") | ("manus", "free")
        ) || matches!(
            w.id.as_str(),
            "balance"
                | "cash"
                | "gift"
                | "credits"
                | "account-credits"
                | "bonus"
                | "purchased"
                | "key-left"
                | "payg-balance"
                | "remaining"
                | "USD"
                | "CNY"
                | "usd"
        ) || (w.remaining_count.is_some() && w.used_percent.is_none())
        {
            Balance
        } else {
            Additional
        }
    }

    fn limit_visibility(
        &self,
        w: &Window,
        stale: bool,
    ) -> coderim_presentation::notch::LimitVisibility {
        use coderim_presentation::notch::LimitVisibility::*;
        if w.used_count.is_none() && w.remaining_count.is_none() && w.used_percent.is_none() {
            if w.display_value.as_ref().is_none_or(|s| s.trim().is_empty()) {
                return Unreported;
            }
            if self.prefs.privacy {
                return Hidden;
            }
        }
        if stale { Stale } else { Reported }
    }

    fn reading(&self, w: &Window, summary: bool) -> String {
        let p = &self.prefs;
        let display = w
            .display_value
            .as_deref()
            .filter(|s| !p.privacy && !s.trim().is_empty());
        let has_count = w.used_count.is_some() || w.remaining_count.is_some();
        if self.paths.profile == Profile::Mac
            && !summary
            && !has_count
            && let Some(used) = w.used_percent
        {
            let pair = coderim_presentation::notch::percent_pair(used, p.ko);
            if let Some(more) = display {
                let text = if let Some((_, cap)) = more.split_once("% used · allowance ") {
                    format!("{} {cap}", self.text("한도", "Allowance"))
                } else {
                    self.display_amount(more)
                };
                return format!("{pair} · {text}");
            }
            return pair;
        }
        if !has_count && let Some(value) = display {
            return self.display_amount(value);
        }
        let mut parts = Vec::new();
        let percent = w.used_percent.map(|used| {
            if self.paths.profile == Profile::Mac {
                coderim_presentation::notch::percent(used, p.remaining)
            } else if p.remaining {
                format!("{:.0}%", (100. - used).max(0.))
            } else {
                format!("{:.0}%", used.min(1000.))
            }
        });
        // A percentage and an absolute balance describe different things.
        // A compact ring shows the preferred counter (or the only reported
        // one). Details and accessibility descriptions preserve every digit.
        let mut counts = [
            (w.remaining_count, self.text("남음", "left")),
            (w.used_count, self.text("사용", "used")),
        ];
        if !p.remaining {
            counts.reverse();
        }
        let [(preferred, label), (other, other_label)] = counts;
        let number = |n| quantity(n, w.unit.as_deref(), p, summary);
        match (preferred, percent) {
            (Some(n), Some(pct)) if summary => parts.push(format!("{pct} {label} · {}", number(n))),
            (Some(n), Some(pct)) => parts.push(format!("{} {label} ({pct})", number(n))),
            (Some(n), None) => parts.push(format!("{} {label}", number(n))),
            (None, Some(pct)) => parts.push(format!("{pct} {label}")),
            (None, None) => {}
        }
        if self.paths.profile == Profile::Mac
            && !summary
            && let Some(used) = w.used_percent
        {
            let opposite = coderim_presentation::notch::percent(used, !p.remaining);
            parts.push(match other {
                Some(n) => format!("{} {other_label} ({opposite})", number(n)),
                None => format!("{opposite} {other_label}"),
            });
        } else if (!summary || preferred.is_none())
            && let Some(n) = other
        {
            parts.push(format!("{} {other_label}", number(n)));
        }
        if let Some(value) = display {
            if value.split(" · ").any(|s| s == "Unlimited") {
                parts.push(self.text("무제한", "Unlimited").into());
            } else if !summary && let Some((_, cap)) = value.split_once(" / ") {
                // Some adapters supply an explicit cap only in the original
                // ratio caption. Never compute a cap from rounded percentages
                // or by adding a possibly exhausted balance to overage.
                let cap = cap.trim_end_matches(" remaining");
                let text = cap.split_once(' ').and_then(|(number, unit)| {
                    let n = number.parse::<i64>().ok()?;
                    (n >= 0 && w.unit.as_deref() == Some(unit))
                        .then(|| quantity(n, Some(unit), p, false))
                });
                parts.push(format!(
                    "{} {}",
                    self.text("한도", "Limit"),
                    text.as_deref().unwrap_or(cap)
                ));
            }
        }
        if parts.is_empty() {
            if self.paths.profile == Profile::Mac {
                return if self.limit_visibility(w, false)
                    == coderim_presentation::notch::LimitVisibility::Hidden
                {
                    self.text("화면 공유 중 숨김", "Hidden during screen sharing")
                } else {
                    self.text("미보고", "Not reported")
                }
                .into();
            }
            return "—".into();
        }
        parts.join(" · ")
    }
    fn reset(&self, w: &Window, now: Timestamp) -> Option<String> {
        let at = w.resets_at?;
        let secs = at.as_second() - now.as_second();
        if self.paths.profile == Profile::Mac && self.prefs.automatic_resets {
            return Some(self.automatic_reset(at, now));
        }
        if self.prefs.relative_resets && secs > 0 {
            Some(if secs >= 86_400 {
                format!("{}d {}h", secs / 86400, secs % 86400 / 3600)
            } else if secs >= 3600 {
                format!("{}h {}m", secs / 3600, secs % 3600 / 60)
            } else {
                format!("{}m", (secs + 59) / 60)
            })
        } else {
            Some(self.time(Some(at)))
        }
    }
    fn ring(&self, s: &Provider, now: Timestamp) -> Ring {
        let head = s
            .headline(self.paths.profile)
            .filter(|w| self.visible_limit(w, Some(w)));
        let used = head.and_then(|w| w.used_percent);
        let service = &self.services[&s.id];
        let detail = head.map(|w| self.reading(w, true)).unwrap_or_else(|| {
            if service.busy() {
                self.text("조회 중", "Checking").into()
            } else if let Some(code) = service.failure {
                self.failure(code).into()
            } else {
                self.status(s.limits.state).into()
            }
        });
        let color = if self.paths.profile == Profile::Windows
            && (!s.limits.state.readable() || s.limits.state == State::Stale)
        {
            [133, 143, 155]
        } else if self.prefs.style == RingStyle::Gradient {
            self.prefs.gradient.stops()[0]
        } else {
            self.prefs.accent.rgb()
        };
        let mut details = Rows {
            ko: self.prefs.ko,
            list: Vec::new(),
            form: Default::default(),
        };
        self.limits(&mut details, s, now);
        Ring {
            card: self.notch_card(s, head, now),
            activity: self.ring_activity(&s.id),
            details: details
                .list
                .into_iter()
                .map(|r| format!("{} · {}", r.title, r.detail))
                .collect(),
            id: s.id.clone(),
            label: contract::provider(&s.id)
                .map(|d| d.display_name().to_owned())
                .unwrap_or_else(|| s.name.clone()),
            used_percent: used,
            detail,
            reset: head.and_then(|w| self.reset(w, now)),
            state: self.status(s.limits.state).into(),
            color,
        }
    }

    fn general(&self, r: &mut Rows) {
        let p = &self.prefs;
        let mac = self.paths.profile == Profile::Mac;
        if mac && self.services.is_empty() {
            r.group("시작하기", "Get started");
            self.migration_rows(r);
            r.row(
                self.text("Codex 설정", "Set up Codex"),
                self.text(
                    "기기 기록과 한도 조회 옵션을 확인합니다.",
                    "Review device usage and account limits.",
                ),
                Some(Action::SelectProvider("codex".into())),
            );
            r.row(
                self.text("제공업체 둘러보기", "Browse providers"),
                self.text(
                    "목록에서 연결할 서비스를 선택합니다.",
                    "Choose which service to connect.",
                ),
                Some(Action::OpenSection(Section::Providers)),
            );
        }
        r.group("앱", "Application");
        r.toggle(
            "로그인 시 실행",
            "Open at login",
            p.launch_at_login,
            "login",
        );
        if mac && self.login_pending {
            r.cmd(
                "승인 대기 중",
                "Approval pending",
                self.text(
                    "시스템 설정의 로그인 항목에서 CodeRim을 허용하세요.",
                    "Allow CodeRim in System Settings → Login Items.",
                ),
                "login-settings",
            );
        }
        r.cmd("새로고침", "Refresh interval", self.cadence(), "cadence");
        r.cmd(
            "언어",
            "Language",
            self.text("한국어", "English"),
            "language",
        );
        if p.cadence == Cadence::Manual {
            r.info(
                "수동 조회",
                "Manual refresh",
                if mac {
                    self.text(
                        "직접 새로고침할 때만 한도를 조회합니다. 작업 감시와 iPhone 공유는 별도 설정을 따릅니다.",
                        "Refresh to check limits. Task monitoring and iPhone sharing keep their own settings.",
                    )
                } else {
                    self.text("백그라운드에서 서비스 요청을 보내지 않습니다.", "No background service requests.")
                },
            );
        }
        if mac {
            if let Some(automatic) = self.automatic_updates {
                r.toggle(
                    "업데이트 자동 확인",
                    "Check for updates automatically",
                    automatic,
                    "automatic-updates",
                );
            }
            r.row(
                self.text("업데이트 확인", "Check for updates"),
                self.update_channel(),
                Some(Action::CheckUpdates),
            );
            r.row(
                self.text("알림 설정", "Notification settings"),
                format!(
                    "{} {} · {} {} · {} {} · {} {}",
                    self.text("작업", "Tasks"),
                    r.on(p.completion),
                    self.text("배너", "Banners"),
                    r.on(p.completion && p.completion_banners),
                    self.text("소리", "Sound"),
                    r.on(p.play_sound),
                    self.text("한도", "Limits"),
                    r.on(p.thresholds)
                ),
                Some(Action::OpenSection(Section::Notch)),
            );
            if !self.services.is_empty() {
                self.migration_rows(r);
            }
        }
        r.group("iPhone", "iPhone");
        self.phone_rows(r);
        r.group("사용량과 표시 형식", "Usage and display");
        r.cmd(
            "한 주 시작",
            "Start of week",
            if p.week == WeekStart::Monday {
                self.text("월요일", "Monday")
            } else {
                self.text("일요일", "Sunday")
            },
            "week",
        );
        r.toggle("큰 숫자 축약", "Compact counts", p.compact, "compact");
        r.toggle("캐시 입력 표시", "Show cached input", p.cached, "cached");
        r.toggle(
            "측정 시각 표시",
            "Show measurement times",
            p.show_time,
            "time",
        );
        r.group("접근성과 개인정보 보호", "Accessibility and privacy");
        r.toggle("동작 줄이기", "Reduce motion", p.reduce_motion, "motion");
        r.row(
            self.text("화면 공유 모드", "Screen sharing mode"),
            r.on(p.privacy),
            Some(Action::SetPrivacy(!p.privacy)),
        );
        r.info("가려지는 정보","What is hidden",self.text("계정·프로젝트명과 대화 제목을 숨깁니다. 이미 전달된 알림과 모바일 공유는 별도로 관리합니다.","Hides account names, projects and chat titles. Prior notifications and mobile sharing are separate."));
    }

    fn notch(&self, r: &mut Rows) {
        let p = &self.prefs;
        r.group("표시 방식", "Visibility");
        r.row(
            self.text("노치 표시", "Show notch"),
            r.on(p.visible),
            Some(Action::ToggleVisible),
        );
        r.row(
            self.text("호버 시 펼치기", "Expand on hover"),
            r.on(p.hover),
            Some(Action::ToggleHover),
        );
        r.group("작업 알림", "Task alerts");
        r.toggle(
            "작업 완료·입력 대기 알림",
            "Completion and input alerts",
            p.completion,
            "completion",
        );
        r.toggle(
            "작업 알림 때 노치 펼치기",
            "Expand on task alerts",
            p.peek_on_completion,
            "completion-peek",
        );
        if self.paths.profile == Profile::Mac {
            r.toggle(
                "작업 알림 배너",
                "Task notification banners",
                p.completion_banners,
                "completion-banners",
            );
        }
        r.toggle("알림 소리", "Sound", p.play_sound, "sound");
        if self.paths.profile == Profile::Mac && p.play_sound && !p.privacy {
            r.cmd(
                "작업 완료음",
                "Completion sound",
                &p.finished_chime,
                "finished-chime",
            );
            r.cmd(
                "입력 대기음",
                "Needs input sound",
                &p.waiting_chime,
                "waiting-chime",
            );
        }
        r.toggle(
            "하위 에이전트 소리",
            "Subagent sounds",
            p.child_sound,
            "child-sound",
        );
        if self.paths.profile == Profile::Mac {
            if !p.completion {
                r.info("작업 알림 꺼짐", "Task alerts are off", self.text(
                    "작업 완료·입력 대기 알림을 켜면 위의 펼침·배너·소리 설정이 적용됩니다.",
                    "Turn on completion and input alerts to use the expansion, banner and sound settings above."
                ));
            }
            if !p.visible {
                r.info(
                    "노치 숨김",
                    "Notch hidden",
                    self.text(
                        "노치만 숨깁니다. 알림과 iPhone 공유 설정은 유지됩니다.",
                        "Notifications and iPhone sharing keep their current settings.",
                    ),
                );
            }
            self.authorization_row(r);
            r.group("한도 알림", "Limit alerts");
        }
        r.row(
            self.text("한도 알림", "Limit alerts"),
            r.on(p.thresholds),
            Some(Action::ToggleAlerts),
        );
        if self.paths.profile == Profile::Mac {
            r.row(
                self.text(
                    "서비스별 음소거와 회복 알림",
                    "Mute and recovery by provider",
                ),
                self.text(
                    "제공업체에서 서비스를 선택하세요. 회복 알림은 원하는 한도에 신청합니다.",
                    "Select a provider to mute alerts or request recovery for a specific limit.",
                ),
                Some(Action::OpenSection(Section::Providers)),
            );
        }
        if self.paths.profile == Profile::Windows {
            for (edge, ko, en) in [
                (Edge::Left, "왼쪽", "Left"),
                (Edge::Right, "오른쪽", "Right"),
                (Edge::Top, "위", "Top"),
                (Edge::Bottom, "아래", "Bottom"),
            ] {
                r.row(
                    self.text(ko, en),
                    if p.edge == edge { "✓" } else { "" },
                    Some(Action::SetEdge(edge)),
                );
            }
            for (size, ko, en) in [
                (Size::Small, "작게", "Small"),
                (Size::Medium, "중간", "Medium"),
                (Size::Large, "크게", "Large"),
            ] {
                r.row(
                    self.text(ko, en),
                    if p.size == size { "✓" } else { "" },
                    Some(Action::SetSize(size)),
                );
            }
            r.row(
                self.text("가운데로 이동", "Center on edge"),
                self.text("Alt 키를 누르고 끌어 이동", "Alt-drag to move"),
                Some(Action::SetOffset(0.)),
            );
        }
        r.cmd(
            "컨트롤 배치",
            "Controls",
            match p.controls {
                Controls::Automatic => self.text("자동", "Automatic"),
                Controls::Leading => self.text("위·왼쪽", "Top or left"),
                Controls::Trailing => self.text("아래·오른쪽", "Bottom or right"),
            },
            "placement",
        );
        r.group("링과 한도", "Rings and limits");
        r.cmd(
            "링 색상",
            "Ring colors",
            match p.style {
                RingStyle::Usage => self.text("사용량", "Usage"),
                RingStyle::Fixed => self.text("단색", "Fixed"),
                RingStyle::Gradient => self.text("그라데이션", "Gradient"),
            },
            "style",
        );
        if p.style == RingStyle::Gradient {
            r.cmd(
                "그라데이션 종류",
                "Gradient preset",
                p.gradient.title(p.ko),
                "palette",
            );
            r.toggle(
                "그라데이션 움직임",
                "Animate gradient",
                p.animate_gradient,
                "gradient",
            );
        } else {
            r.cmd("기본 색상", "Ring accent", p.accent.title(p.ko), "accent");
            if p.style == RingStyle::Usage {
                r.info(
                    "사용량별 색상",
                    "Usage colors",
                    self.text(
                        "50%부터 노랑, 70%부터 주황",
                        "Yellow from 50%, orange from 70%",
                    ),
                );
            }
        }
        r.toggle("잔여율로 표시", "Show remaining", p.remaining, "remaining");
        r.toggle("사용 속도 비교", "Compare usage pace", p.pace, "pace");
        if self.paths.profile == Profile::Mac {
            r.cmd(
                "초기화 시각",
                "Reset times",
                if p.automatic_resets {
                    self.text("자동", "Automatic")
                } else if p.relative_resets {
                    self.text("남은 시간", "Time remaining")
                } else {
                    self.text("날짜와 시각", "Date and time")
                },
                "resets",
            );
            r.toggle(
                "접힌 노치에 원호 표시",
                "Show arcs when folded",
                p.folded_arcs,
                "folded-arcs",
            );
            r.row(
                "Ollama Cloud",
                self.text("제공업체 설정에서 연결", "Connect in provider settings"),
                Some(Action::SelectProvider("ollama".into())),
            );
        } else {
            r.toggle(
                "초기화까지 남은 시간",
                "Relative reset times",
                p.relative_resets,
                "resets",
            );
        }
        r.group("작업 목록", "Sessions");
        r.toggle(
            "상태 미상 작업 표시",
            "Show unknown activity",
            p.show_unknown,
            "unknown",
        );
        r.toggle(
            "대화 토큰 표시",
            "Show chat tokens",
            p.show_activity_tokens,
            "activity-tokens",
        );
        r.toggle(
            "작업 시간 표시",
            "Show elapsed time",
            p.show_duration,
            "duration",
        );
    }

    fn providers(&self, r: &mut Rows, snapshot: &Snapshot, now: Timestamp) {
        let Some(desc) = self.selected.as_deref().and_then(contract::provider) else {
            let needle = self.search.trim().to_lowercase();
            let connected = &self.prefs.ordered;
            if needle.is_empty() && (self.paths.profile == Profile::Mac || connected.is_empty()) {
                self.migration_rows(r);
            }
            for d in connected
                .iter()
                .filter_map(|id| contract::provider(id))
                .chain(
                    contract::catalog()
                        .iter()
                        .filter(|d| !connected.contains(&d.id)),
                )
            {
                if !self.matches_provider(d, &needle) {
                    continue;
                }
                if self.paths.profile == Profile::Mac
                    && let Some(row) = snapshot.providers.iter().find(|p| p.id == d.id)
                {
                    if self.prefs.monitors.get(&d.id).is_some_and(|m| m.muted) {
                        r.form.muted_providers.insert(d.id.clone());
                    }
                    let state = row.limits.state;
                    let mut detail = self.status(state).to_owned();
                    if state.readable()
                        && let Some(head) = row.headline(Profile::Mac)
                        && self.visible_limit(head, Some(head))
                    {
                        let index = row
                            .limits
                            .windows
                            .iter()
                            .position(|w| w == head)
                            .unwrap_or(0);
                        detail = format!(
                            "{} · {}",
                            self.reading(head, true),
                            self.limit_title(index, head)
                        );
                        if state != State::Ready {
                            detail.push_str(" · ");
                            detail.push_str(self.status(state));
                        }
                    }
                    r.row(
                        d.display_name(),
                        detail,
                        Some(Action::SelectProvider(d.id.clone())),
                    );
                    continue;
                }
                let detail = if let Some(s) = self.services.get(&d.id) {
                    self.status(s.provider.limits.state)
                } else if d.paid {
                    self.text("비용 발생 가능", "May incur charges")
                } else {
                    self.text("연결 설정", "Set up")
                };
                r.row(
                    d.display_name(),
                    detail,
                    Some(Action::SelectProvider(d.id.clone())),
                );
            }
            return;
        };
        let id = &desc.id;
        let prefs = self.prefs.monitors.get(id);
        if self.catalog.from_notch_settings && id == "ollama" {
            r.row(
                self.text("노치 설정", "Notch settings"),
                "Ollama Cloud",
                Some(Action::OpenSection(Section::Notch)),
            );
        } else {
            r.row(
                self.text("모든 서비스", "All providers"),
                format!(
                    "{} {}",
                    contract::catalog().len(),
                    self.text("개", "providers")
                ),
                Some(Action::OpenSection(Section::Providers)),
            );
        }
        r.row(
            desc.display_name(),
            if self.paths.profile == Profile::Mac
                && let Some(s) = snapshot.providers.iter().find(|s| s.id == *id)
                && s.limits.state == State::Ready
            {
                self.text(
                    "이 기기에서 확인한 계정 한도와 연결 설정입니다.",
                    "Account limits and connection settings on this Mac.",
                )
            } else if self.prefs.ko {
                &desc.guide_ko
            } else {
                &desc.guide
            },
            None,
        );
        if self.sign_in_rows(r, id) {
            return;
        }
        if let Some(service) = self.services.get(id) {
            let local = local_source(id).is_some();
            if self.paths.profile == Profile::Mac && local {
                r.group("계정", "Account");
                if !self.prefs.privacy {
                    r.row(
                        self.text("계정 관리", "Manage accounts"),
                        self.monitored_label(id),
                        Some(Action::OpenAccounts(id.clone())),
                    );
                }
                if prefs.is_some_and(|m| !m.paused) {
                    r.toggle(
                        "이 기기에서 사용량 수집",
                        "Collect device usage",
                        self.prefs.collects(id),
                        &format!("pause/{id}"),
                    );
                    r.group("한도", "Limits");
                    if self.login_cleanup.pauses(id) {
                        r.info(
                            "기본 로그인 확인 중",
                            "Verifying default sign-in",
                            self.login_pause_notice(),
                        );
                    } else {
                        r.toggle(
                            "계정 한도 조회",
                            "Check account limits",
                            self.prefs.allows_limits(id),
                            &format!("local-limits/{id}"),
                        );
                    }
                    self.limit_preferences(r);
                    if !self.prefs.allows_limits(id) && !self.login_cleanup.pauses(id) {
                        r.info("한도 조회 꺼짐","Account limits off",self.text(
                            "예약 조회와 한도 알림을 중지하고 공유된 한도를 지웠습니다. 기기 기록은 유지합니다.",
                            "Scheduled checks and alerts are off. Shared limits have been cleared. Device history is kept."));
                    }
                    r.toggle(
                        "한도 알림 음소거",
                        "Mute limit alerts",
                        prefs.is_some_and(|m| m.muted),
                        "mute",
                    );
                }
                r.group("사용량 분석 · 전체 공통", "Usage analytics · all services");
                self.analytics_only(r);
            }
            r.group("최근 측정", "Latest readings");
            if let Some(row) = snapshot.providers.iter().find(|s| s.id == *id) {
                self.limits(r, row, now);
                if self.paths.profile == Profile::Mac {
                    self.limit_schedule(r, id, service, now);
                }
                self.recovery_controls(r, service, row, now);
            }
            if let Some(code) = service.failure {
                let tip = if id == "fireworks" && code == Failure::NeedsAuth {
                    self.text("결제 계정이 변경되었거나 삭제되었을 수 있습니다. 연결 편집에서 활성 계정 ID와 API 키를 다시 입력하세요.",
                        "The billing account may have changed or been removed. Edit the connection and re-enter the active account ID and API key.")
                } else {
                    self.failure(code)
                };
                r.info("다음 단계", "Next step", tip);
            }
            if prefs.is_some_and(|m| m.paused) {
                r.cmd(
                    "조회 재개",
                    "Resume monitoring",
                    self.text(
                        "서비스 조회와 새 기록 수집을 허용합니다.",
                        "Allow service refresh and new local collection.",
                    ),
                    "resume",
                );
            } else if service.busy() || service.local_job.busy() {
                r.cmd("조회 취소", "Cancel refresh", "", "halt");
            } else if desc.paid {
                r.cmd(
                    "유료 확인 1회",
                    "Check once",
                    self.text("비용 발생 가능", "May incur charges"),
                    "paid",
                );
            } else {
                r.cmd("지금 새로고침", "Refresh now", "", "retry");
            }
            if self.paths.profile == Profile::Windows {
                self.provider_order(r, id);
            }
        } else {
            let detail = if local_source(id).is_some() {
                self.text(
                    "이 기기의 로그와 계정 한도를 확인합니다.",
                    "Read local usage logs and account limits.",
                )
            } else if desc.paid {
                self.text(
                    "유료 확인은 별도 동의 후 1회만 실행합니다.",
                    "Each billable check requires confirmation.",
                )
            } else {
                self.text("읽기 전용 조회", "Read-only monitoring")
            };
            r.row(
                self.text("연결", "Connect"),
                detail,
                Some(Action::Connect(id.clone())),
            );
        }
        if id == "codex"
            && self.services.contains_key(id)
            && prefs.is_some_and(|m| !m.paused)
            && !self.login_cleanup.pauses(id)
        {
            r.group("계정 이력 · 선택 사항", "Account history · optional");
            let enabled = self.services[id].account_consent;
            r.toggle(
                "ChatGPT 계정 이력 조회",
                "Read ChatGPT account history",
                enabled,
                "history-consent",
            );
            if enabled && self.paths.profile == Profile::Mac {
                r.cmd(
                    "계정 이력 확인 주기",
                    "Account history interval",
                    self.text(
                        "수동 모드에서는 자동 확인하지 않습니다.",
                        "Automatic checks pause in Manual mode.",
                    ),
                    "history-interval",
                );
                let ready = prefs.is_some_and(|m| {
                    m.fields.contains("profile_token") && m.fields.contains("profile_account")
                });
                let busy = self.services[id].account_job.busy();
                let limited = self
                    .history_limited_until
                    .is_some_and(|t| Instant::now() < t);
                let detail = if self.prefs.privacy {
                    self.text(
                        "화면 공유 모드를 해제하면 직접 확인할 수 있습니다.",
                        "Turn off screen sharing mode to refresh manually.",
                    )
                } else if limited {
                    self.text(
                        "요청 제한 · 잠시 후 다시 시도하세요.",
                        "Rate limited · try again later.",
                    )
                } else if busy {
                    self.text("확인 중…", "Checking…")
                } else if !ready {
                    self.text(
                        "아래 두 설정을 먼저 저장하세요.",
                        "Save both settings below first.",
                    )
                } else {
                    self.text(
                        "기기 기록과 한도는 바뀌지 않습니다.",
                        "Leaves device history and limits unchanged.",
                    )
                };
                if ready && !busy && !limited && !self.prefs.privacy {
                    r.cmd(
                        "지금 계정 이력 확인",
                        "Refresh account history",
                        detail,
                        "history-refresh",
                    );
                } else {
                    r.info("계정 이력 확인", "Account history refresh", detail);
                }
            }
            if enabled
                || prefs.is_some_and(|m| {
                    m.fields.contains("profile_token") || m.fields.contains("profile_account")
                })
            {
                r.info(
                    "기기 기록과 별도의 선택 항목",
                    "Separate from local usage",
                    self.text(
                        "승인한 계정의 서버 통계만 메모리에 표시합니다. 해제 시 지웁니다.",
                        "Server statistics remain in memory only. Turning this off clears them.",
                    ),
                );
                for (field, ko, en) in [
                    (
                        "profile_token",
                        "승인된 계정 API 토큰",
                        "Authorized account API token",
                    ),
                    ("profile_account", "계정 ID", "Account ID"),
                ] {
                    let saved = prefs.is_some_and(|m| m.fields.contains(field));
                    r.cmd(
                        ko,
                        en,
                        if saved {
                            self.text("보관소에 저장됨", "Saved in credential store")
                        } else {
                            self.text("미설정", "Not configured")
                        },
                        format!("set/{field}"),
                    );
                    if saved {
                        r.cmd(
                            "설정 지우기",
                            "Remove setting",
                            if self.prefs.ko { ko } else { en },
                            format!("erase/{field}"),
                        );
                    }
                }
            }
        }
        if self.paths.profile != Profile::Mac || self.prefs.privacy {
            self.account_rows(r, id);
        }
        if id == "claude" {
            r.group("Claude Code 연동", "Claude Code integration");
            if self.paths.profile == Profile::Mac {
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
        if local_source(id).is_some() && self.services.contains_key(id) {
            if self.paths.profile != Profile::Mac {
                r.group("분석 표시 · 전체 공통", "Analytics display · all services");
                self.analysis_preferences(r);
            }
            r.group("기기 기록 · 이 서비스", "Device history · this service");
            if self.paths.profile == Profile::Mac {
                r.row(
                    self.text("기기 기록 진단", "Device diagnostics"),
                    self.stats
                        .get(id)
                        .map(|stats| self.device_summary(stats))
                        .unwrap_or_else(|| self.text("수집 확인 전", "No scan yet").into()),
                    Some(Action::OpenSection(Section::Diagnostics)),
                );
            }
            self.rebuild_row(r, id, false);
            if !self.clear_pending(id) {
                r.cmd(
                    "기기 기록 지우기",
                    "Clear device history",
                    desc.display_name(),
                    format!("clear/{id}"),
                );
            }
        }
        if !desc.fields.is_empty() {
            r.group("연결 설정", "Connection");
            self.report_hint(r, desc);
            if self.paths.profile == Profile::Mac && !self.prefs.privacy {
                let saved = desc
                    .fields
                    .iter()
                    .filter(|key| prefs.is_some_and(|m| m.fields.contains(*key)))
                    .count();
                r.cmd(
                    "연결 정보 편집",
                    "Edit connection",
                    format!(
                        "{saved} / {} {}",
                        desc.fields.len(),
                        self.text("개 설정됨", "configured")
                    ),
                    "edit-connection",
                );
            }
        }
        let mut fields = desc.fields.iter().collect::<Vec<_>>();
        fields.sort_by_key(|key| !providers::connection::destination(id, key));
        for key in fields {
            let saved = prefs.is_some_and(|m| m.fields.contains(key));
            let name = self.field_name(id, key);
            let hidden_picker = self.paths.profile == Profile::Mac
                && self.prefs.privacy
                && matches!(key.as_str(), "codex_path" | "quota_file" | "cost_file");
            r.row(
                &name,
                match (hidden_picker, saved) {
                    (true, true) => self.text(
                        "저장됨 · 다른 파일을 선택하려면 화면 공유 모드를 해제하세요.",
                        "Saved. Turn off screen sharing mode to choose another file.",
                    ),
                    (true, false) => self.text(
                        "파일을 선택하려면 화면 공유 모드를 해제하세요.",
                        "Turn off screen sharing mode to choose a file.",
                    ),
                    (false, true) => self.text("보관소에 저장됨", "Saved in credential store"),
                    (false, false) if self.paths.profile == Profile::Mac => {
                        self.field_role(desc, key)
                    }
                    (false, false) => self.text("설정", "Configure"),
                },
                (!hidden_picker).then(|| Action::Command(format!("set/{key}"))),
            );
            if saved {
                r.cmd(
                    "설정 지우기",
                    "Remove setting",
                    name,
                    format!("erase/{key}"),
                );
            }
        }
        if self.services.contains_key(id) {
            if self.paths.profile == Profile::Mac {
                r.group("모니터링", "Monitoring");
                self.provider_order(r, id);
            }
            r.row(
                self.text("모니터링 해제", "Disconnect monitoring"),
                self.text(
                    "기존 로그인과 로컬 기록을 유지합니다.",
                    "Retains login and local history.",
                ),
                Some(Action::Disconnect(id.clone())),
            );
        }
    }
    fn provider_order(&self, r: &mut Rows, id: &str) {
        let prefs = self.prefs.monitors.get(id);
        if self.paths.profile == Profile::Windows || local_source(id).is_none() {
            r.toggle(
                "한도 알림 음소거",
                "Mute limit alerts",
                prefs.is_some_and(|m| m.muted),
                "mute",
            );
        }
        if self.prefs.ordered.first().is_some_and(|s| s != id) {
            r.cmd("순서 올리기", "Move up", "", "up");
        }
        if self.prefs.ordered.last().is_some_and(|s| s != id) {
            r.cmd("순서 내리기", "Move down", "", "down");
        }
    }

    fn limit_title(&self, i: usize, w: &Window) -> String {
        if self.prefs.privacy {
            format!("{} {}", self.text("한도", "Limit"), i + 1)
        } else if let Some(group) = &w.group {
            format!("{group} · {}", self.limit_name(&w.name))
        } else {
            self.limit_name(&w.name).to_owned()
        }
    }

    pub(super) fn recovery_message(&self, id: &str) -> String {
        let service = &self.services[id];
        let recovered = service.recovered_windows();
        if let [index] = recovered
            && let Some(window) = service.provider.limits.windows.get(*index)
        {
            let name = self.limit_title(*index, window);
            return format!(
                "{name} · {}",
                self.text("잔여량이 회복되었습니다.", "Quota is available again.")
            );
        }
        let count = recovered.len();
        if self.prefs.ko {
            format!("선택한 한도 {count}개의 잔여량이 회복되었습니다.")
        } else {
            format!("Quota is available again for {count} selected limits.")
        }
    }

    // A reset credit is an independent, read-only balance. Its visibility
    // does not depend on whether secondary quota bars are shown.
    fn visible_limit(&self, w: &Window, headline: Option<&Window>) -> bool {
        if w.unit.as_deref() == Some("resets") {
            self.prefs.show_credits
        } else {
            self.prefs.show_extra || headline == Some(w)
        }
    }

    fn recovery_controls(&self, r: &mut Rows, service: &Service, row: &Provider, now: Timestamp) {
        let choices = self.alerts.choices(service, row, now);
        let head = row.headline(self.paths.profile);
        let mut visible = 0;
        let mut unidentified = false;
        for (i, w) in row.limits.windows.iter().enumerate() {
            if !self.visible_limit(w, head) {
                continue;
            }
            unidentified |= w.used_percent.is_some_and(|n| n >= 100.) && !service.can_recover(w);
            if let Some(Some(choice)) = choices.get(i) {
                let name = self.limit_title(i, w);
                r.toggle(
                    &format!("회복 시 한 번 알림 · {name}"),
                    &format!("Notify once when available · {name}"),
                    choice.armed,
                    &format!("recover/{}", choice.action),
                );
                visible += usize::from(choice.armed);
            }
        }
        if let Some((count, action)) = self.alerts.cancel_action(service)
            && (count > visible || count > 1)
        {
            r.cmd(
                "회복 알림 모두 취소",
                "Cancel all recovery alerts",
                count.to_string(),
                format!("recover/{action}"),
            );
        }
        if unidentified && row.limits.state == State::Ready {
            r.info(
                "회복 알림",
                "Recovery alerts",
                self.text(
                    "계정 또는 한도를 확인할 수 없는 항목은 신청할 수 없습니다.",
                    "Recovery alerts require a verified account and an identifiable limit.",
                ),
            );
        }
    }

    fn limit_schedule(&self, r: &mut Rows, id: &str, service: &Service, now: Timestamp) {
        if self.prefs.show_time {
            r.info(
                "마지막 성공 · 마지막 시도",
                "Last success · last attempt",
                format!(
                    "{} · {}",
                    self.time(service.last_success),
                    self.time(service.last_attempt)
                ),
            );
        }
        let next = if self.prefs.monitors[id].paused || self.login_cleanup.pauses(id) {
            self.text("조회 일시 중지", "Monitoring paused")
        } else if !self.prefs.allows_limits(id) {
            self.text("한도 조회 꺼짐", "Limit checks off")
        } else if contract::provider(id).is_some_and(|item| item.paid) {
            self.text("직접 승인할 때만 조회", "Only after one-time approval")
        } else if service.busy() {
            self.text("조회 중", "Checking now")
        } else if self.prefs.cadence == Cadence::Manual {
            self.text("수동 새로고침", "Manual refresh")
        } else if let Some(at) = self.next_limit_check(id, now) {
            if self.prefs.show_time {
                r.info(
                    "다음 한도 확인 예정",
                    "Next scheduled limit check",
                    self.time(Some(at)),
                );
                return;
            }
            self.text("예약됨", "Scheduled")
        } else {
            self.text("예약 없음", "Not scheduled")
        };
        r.info("다음 한도 확인", "Next limit check", next);
    }

    fn limits(&self, r: &mut Rows, s: &Provider, now: Timestamp) {
        self.limit_rows(
            r,
            s,
            now,
            self.prefs.show_time || s.limits.state == State::Stale,
            self.section == Section::Providers && self.selected.as_ref() == Some(&s.id),
        );
    }

    pub(super) fn preview_limits(&self, r: &mut Rows, s: &Provider, now: Timestamp) {
        // A one-off preview belongs to a different account and must identify
        // when that account was measured even if routine timestamps are hidden.
        self.limit_rows(r, s, now, true, false);
    }

    fn limit_rows(
        &self,
        r: &mut Rows,
        s: &Provider,
        now: Timestamp,
        show_measurement: bool,
        detail_card: bool,
    ) {
        let p = &self.prefs;
        let mut info = self.status(s.limits.state).to_owned();
        if let Some(plan) = &s.plan
            && !p.privacy
        {
            info.push_str(" · ");
            info.push_str(plan);
        }
        if show_measurement {
            info.push_str(" · ");
            info.push_str(&self.time(s.limits.updated_at));
            r.info("계정 한도 · 측정 시각", "Account limits · measured", info);
        } else {
            r.info("계정 한도", "Account limits", info);
        }
        let head = s.headline(self.paths.profile);
        for (i, w) in s.limits.windows.iter().enumerate() {
            if !self.visible_limit(w, head)
                && !(detail_card && self.card_limit(s, w, head, "detail"))
            {
                continue;
            }
            let title = self.limit_title(i, w);
            let mut detail = self.reading(w, false);
            if let Some(reset) = self.reset(w, now) {
                detail.push_str(&format!(" · {} {reset}", self.text("초기화", "Reset")));
            }
            r.row(title, detail, None);
            if let Some(pace) = self.limit_pace(s, w, now) {
                r.info("사용 속도", "Usage pace", pace);
            }
        }
        if detail_card && let Some((title, action)) = self.extra_limits(s, "detail") {
            r.row(
                title,
                self.text(
                    "전체 표시 설정은 유지됩니다.",
                    "Global settings stay unchanged.",
                ),
                Some(action),
            );
        }
    }

    fn usage(&self, r: &mut Rows, snapshot: &Snapshot) {
        r.list.extend(self.chat_rows());
        let p = &self.prefs;
        if snapshot.providers.is_empty() {
            r.row(
                self.text("첫 서비스 연결", "Connect a provider"),
                self.text(
                    "Codex와 Claude의 로컬 기록을 분석하거나 다른 서비스의 한도를 확인하세요.",
                    "Analyze local Codex or Claude history or check your service limits.",
                ),
                Some(Action::OpenSection(Section::Providers)),
            );
            return;
        }
        for s in &snapshot.providers {
            let value = self.ring(s, Timestamp::now());
            r.row(
                &value.label,
                format!("{} · {}", value.detail, value.state),
                Some(Action::SelectProvider(s.id.clone())),
            );
            if local_source(&s.id).is_some() {
                r.cmd(
                    "이 기기의 기록",
                    "On this device",
                    format!(
                        "{} {}",
                        s.name,
                        if self.source.as_str() == s.id {
                            "✓"
                        } else {
                            ""
                        }
                    ),
                    format!("source/{}", s.id),
                );
            }
        }
        if let Some(service) = snapshot
            .providers
            .iter()
            .find(|s| s.id == self.source.as_str())
        {
            if let Some(history) = self
                .services
                .get(&service.id)
                .and_then(|s| s.account.as_ref())
            {
                r.info(
                    "ChatGPT 계정 이력 · 기준일",
                    "ChatGPT account · as of",
                    history.as_of.to_string(),
                );
                r.info(
                    "계정 · 주 / 월 / 누적",
                    "Account · week / month / lifetime",
                    format!(
                        "{} / {} / {}",
                        count(history.week, p.compact),
                        count(history.month, p.compact),
                        count(history.all, p.compact)
                    ),
                );
            }
            if let Some(local) = &service.local_usage {
                r.row(&service.name, self.status(local.state), None);
                if p.show_time {
                    let event = self
                        .stats
                        .get(&service.id)
                        .and_then(|s| s.latest_ms)
                        .and_then(|ms| Timestamp::from_millisecond(ms).ok());
                    r.info("최근 이벤트", "Latest event", self.time(event));
                    if self.paths.profile == Profile::Mac {
                        r.info("수집 확인", "Source checked", self.time(local.updated_at));
                    }
                    r.info(
                        "기간 집계 기준",
                        "Periods as of",
                        self.time(Some(local.periods_as_of)),
                    );
                }
                for (period, ko, en, span) in [
                    (Period::Today, "오늘", "Today", "today"),
                    (Period::Week, "이번 주", "This week", "week"),
                    (Period::Month, "이번 달", "This month", "month"),
                    (Period::AllTime, "전체 기간", "All time", "lifetime"),
                ] {
                    if let Some(n) = local.totals.get(&period) {
                        let value = if local.state == State::Unavailable {
                            "—".into()
                        } else {
                            count(n.total(), p.compact)
                        };
                        if p.show_detail {
                            r.cmd(ko, en, value, format!("range/{span}"));
                        } else {
                            r.info(ko, en, value);
                        }
                    }
                }
            } else {
                r.info(
                    "로컬 기록",
                    "Local history",
                    self.text(
                        "기록을 확인하려면 새로고침하세요.",
                        "Refresh to check local data.",
                    ),
                );
            }
            if p.show_detail {
                let selected = self.selection.range;
                for (key, ko, en, span) in [
                    ("7", "7일", "7 days", Range::Seven),
                    ("30", "30일", "30 days", Range::Thirty),
                    ("all", "전체", "All", Range::All),
                ] {
                    r.cmd(
                        ko,
                        en,
                        if selected == span { "✓" } else { "" },
                        format!("range/{key}"),
                    );
                }
                self.conversation_rows(r);
                for (dim, key, ko, en) in [
                    (Dimension::Model, "model", "모델별", "Models"),
                    (Dimension::Project, "project", "프로젝트별", "Projects"),
                    (Dimension::Session, "session", "세션별", "Sessions"),
                    (
                        Dimension::Role,
                        "role",
                        "상위·하위 에이전트",
                        "Conversation roles",
                    ),
                    (Dimension::Day, "day", "날짜별", "Daily"),
                ] {
                    if matches!(dim, Dimension::Project) && !p.show_projects
                        || matches!(dim, Dimension::Session) && !p.show_sessions
                        || matches!(dim, Dimension::Role) && !p.show_agents
                    {
                        continue;
                    }
                    r.cmd(
                        ko,
                        en,
                        if self.selection.dimension == dim {
                            "✓"
                        } else {
                            ""
                        },
                        format!("dimension/{key}"),
                    );
                }
                if self.selection != Selection::default() {
                    r.cmd(
                        "필터 지우기",
                        "Reset filters",
                        self.selection.bucket.as_deref().unwrap_or(""),
                        "reset-filter",
                    );
                }
                if let Some(report) = &self.analysis {
                    self.report(r, report);
                }
            }
        }
    }

    fn device_summary(&self, stats: &Statistics) -> String {
        format!(
            "{} {} · {} {} · {:.1} MiB",
            if stats.scanned {
                count(stats.files as i64, false)
            } else {
                "—".into()
            },
            match (stats.scanned, stats.files) {
                (false, _) => self.text("파일 미확인", "files not scanned"),
                (true, 1) => self.text("파일 · 최근 검사", "file at last scan"),
                _ => self.text("파일 · 최근 검사", "files at last scan"),
            },
            stats.events,
            self.text("이벤트", "events"),
            stats.size_bytes as f64 / 1048576.
        )
    }

    fn diagnostics(&self, r: &mut Rows, snapshot: &Snapshot) {
        let p = &self.prefs;
        r.group("로그와 내보내기", "Logs and export");
        if !p.privacy {
            r.cmd(
                "로그 폴더 열기",
                "Open log folder",
                "Diagnostics",
                "open-log",
            );
        } else {
            r.info(
                "경로 숨김",
                "Paths hidden",
                self.text(
                    "화면 공유 모드를 끄면 진단 폴더를 열 수 있습니다.",
                    "Turn off screen sharing mode to open the diagnostics folder.",
                ),
            );
        }
        if self.paths.profile == Profile::Mac {
            let name = self.paths.home.join(".local/bin/coderim-preview");
            let linked = fs::read_link(name)
                .is_ok_and(|target| target == self.paths.helper("coderim-preview"));
            let path = if p.privacy {
                "coderim-preview"
            } else {
                "~/.local/bin/coderim-preview"
            };
            if linked {
                r.cmd("CLI 링크 해제", "Unlink CLI", path, "cli");
            } else {
                r.cmd("CLI 설치", "Install CLI", path, "cli");
            }
            r.info(
                "위젯 추가",
                "Add a widget",
                self.text(
                    "데스크탑을 보조 클릭하고 위젯 편집에서 CodeRim을 검색하세요.",
                    "Control-click the desktop, choose Edit Widgets and search for CodeRim.",
                ),
            );
        } else {
            r.info(
                "설치 프로그램에서 PATH에 추가",
                "Add to PATH in the installer",
                "coderim-preview doctor",
            );
        }
        self.diagnostic_rows(r);
        r.info(
            "CLI 내보내기 시각",
            "CLI snapshot exported",
            self.time(self.published),
        );
        if !p.privacy {
            r.info(
                "이 기기의 데이터 위치",
                "Local data location",
                self.paths.root.display().to_string(),
            );
        }
        r.group("서비스별 기기 기록", "Device history by provider");
        for id in &p.ordered {
            let Some(source) = local_source(id) else {
                continue;
            };
            if self.paths.profile == Profile::Mac {
                let expanded = !self.inspection.collapsed.contains(id) || self.clear_pending(id);
                let cmd = if expanded {
                    "records-collapse"
                } else {
                    "records-expand"
                };
                r.cmd(
                    id,
                    id,
                    self.stats
                        .get(id)
                        .map(|s| self.device_summary(s))
                        .unwrap_or_else(|| self.text("수집 확인 전", "No scan yet").into()),
                    format!("{cmd}/{id}"),
                );
                if !expanded {
                    self.rebuild_row(r, id, true);
                    continue;
                }
            }
            if let Some(stats) = self.stats.get(id) {
                if self.paths.profile != Profile::Mac {
                    r.row(id, self.device_summary(stats), None);
                }
                if stats.unavailable > 0 {
                    r.info(
                        "읽지 못한 항목",
                        "Unreadable sources",
                        format!(
                            "{} · {}",
                            stats.unavailable,
                            self.text(
                                "기록 접근 권한을 확인한 뒤 새로고침하세요.",
                                "Check access to logs and refresh."
                            )
                        ),
                    );
                }
                let time = |ms: Option<i64>| {
                    self.time(ms.and_then(|v| Timestamp::from_millisecond(v).ok()))
                };
                r.info(
                    "첫 기록 · 마지막 기록",
                    "First · latest",
                    format!("{} · {}", time(stats.first_ms), time(stats.latest_ms)),
                );
                if self.paths.profile == Profile::Mac {
                    let local = snapshot
                        .providers
                        .iter()
                        .find(|s| s.id == *id)
                        .and_then(|s| s.local_usage.as_ref());
                    let checked = local.and_then(|u| u.updated_at);
                    let freshness = local.map_or(self.text("확인 전", "Not checked"), |u| {
                        self.status(u.state)
                    });
                    r.info(
                        "수집 확인",
                        "Source checked",
                        format!("{} · {freshness}", self.time(checked)),
                    );
                    if stats.scanned && stats.files == 0 && stats.unavailable == 0 {
                        r.info(
                            "원본 파일 없음",
                            "No source files",
                            self.text(
                                "저장된 기록은 유지됩니다. 원본 위치를 확인하세요.",
                                "Saved history retained. Check the log location.",
                            ),
                        );
                    }
                }
            }
            if !p.privacy {
                for path in self
                    .observed_paths(source)
                    .into_iter()
                    .flat_map(|p| p.folders(source))
                {
                    r.info("원본 위치", "Log source", path.display().to_string());
                }
            }
            if self.clearing.contains(id) {
                r.info("로컬 기록 삭제 중", "Clearing local history", id);
                continue;
            }
            if self.incomplete_clear.contains(id) {
                r.cmd(
                    "중단된 기록 삭제 재시도",
                    "Retry interrupted deletion",
                    id,
                    format!("clear/{id}"),
                );
                continue;
            }
            self.rebuild_row(r, id, true);
            r.cmd(
                "로컬 기록 지우기",
                "Clear local history",
                id,
                format!("clear/{id}"),
            );
        }
        r.group("이전과 복구", "Migration and recovery");
        self.migration_rows(r);
        r.group("분석 표시 · 전체 공통", "Analytics display · all services");
        self.analysis_preferences(r);
    }

    fn analysis_preferences(&self, r: &mut Rows) {
        self.analytics_only(r);
        self.limit_preferences(r);
    }
    fn login_pause_notice(&self) -> &'static str {
        self.text(
            "기본 로그인을 확인하는 동안 계정 조회를 일시 중지합니다. 기기 기록은 유지됩니다.",
            "Account checks are paused while the default sign-in is verified. Device history is kept.",
        )
    }

    fn limit_preferences(&self, r: &mut Rows) {
        r.toggle(
            "추가 한도 · 전체 서비스",
            "Additional limits · all services",
            self.prefs.show_extra,
            "extra",
        );
        r.toggle(
            "초기화 크레딧",
            "Reset credits",
            self.prefs.show_credits,
            "credits",
        );
    }
    fn analytics_only(&self, r: &mut Rows) {
        let p = &self.prefs;
        for (ko, en, enabled, key) in [
            ("상세 분석", "Analytics", p.show_detail, "detail"),
            ("API 환산 비용", "Estimated cost", p.show_cost, "cost"),
            ("프로젝트", "Projects", p.show_projects, "projects"),
            ("세션", "Sessions", p.show_sessions, "sessions"),
            ("에이전트", "Agents", p.show_agents, "agents"),
            ("이미지 개수", "Image counts", p.show_images, "images"),
        ] {
            r.toggle(ko, en, enabled, key);
        }
    }
    fn authorization_row(&self, r: &mut Rows) {
        use coderim_presentation::focus::Authorization;
        if self.inspection.notifications == Authorization::Ask
            && (self.prefs.thresholds || self.prefs.completion && self.prefs.completion_banners)
        {
            r.cmd(
                "macOS 알림 승인",
                "macOS notification permission",
                self.text(
                    "지금 macOS에 배너와 소리 권한을 요청합니다.",
                    "Ask macOS to allow banners and sounds now.",
                ),
                "notification-request",
            );
        }
        let detail = match self.inspection.notifications {
            Authorization::Unknown => self.text(
                "시스템 설정에서 배너 권한을 확인하세요.",
                "Check banner permissions in System Settings.",
            ),
            Authorization::Ask => self.text(
                "첫 배너를 보낼 때 macOS에서 승인을 요청합니다.",
                "macOS will ask for permission on the first banner.",
            ),
            Authorization::Allowed => {
                self.text("macOS에서 배너를 허용했습니다.", "macOS allows banners.")
            }
            Authorization::NoBanners => self.text(
                "macOS에서 배너가 꺼져 있습니다. 알림 스타일을 확인하세요.",
                "Banners are off in macOS. Check the alert style.",
            ),
            Authorization::Denied => self.text(
                "macOS가 알림을 차단했습니다. 배너를 받으려면 시스템 설정에서 허용하세요.",
                "macOS blocked notifications. Allow them in System Settings to receive banners.",
            ),
        };
        r.cmd(
            "macOS 알림",
            "macOS notifications",
            detail,
            "notification-settings",
        );
    }

    fn update_channel(&self) -> &'static str {
        if self.automatic_updates.is_some() {
            self.text("서명된 시험판 업데이트 채널", "Signed Preview feed")
        } else {
            self.text(
                "수동 확인 · 릴리스 페이지에서 확인하세요.",
                "Manual checks · view the Releases page.",
            )
        }
    }

    fn information(&self, r: &mut Rows) {
        r.group("앱", "Application");
        r.info(
            "CodeRim 시험판",
            "CodeRim Preview",
            format!("{} · {}", env!("CARGO_PKG_VERSION"), std::env::consts::ARCH),
        );
        if self.paths.profile == Profile::Mac {
            r.info("빌드 번호", "Build number", diagnostics::apple_build());
            r.info("채널", "Channel", self.update_channel());
        }
        r.row(
            self.text("업데이트 확인", "Check for updates"),
            "",
            Some(Action::CheckUpdates),
        );
        r.cmd("프로젝트", "Project", "GitHub · dlfkdLR/CodeRim", "project");
        r.group("프로젝트", "Project");
        r.cmd("버전 기록", "Releases", "", "releases");
        r.cmd("라이선스", "License", "MIT", "licenses");
        r.info(
            "단가 기준",
            "Pricing catalog",
            coderim_domain::pricing::VERSION,
        );
        if self.paths.profile == Profile::Mac {
            r.info(
                "제작에 참고한 프로젝트",
                "Acknowledgements",
                self.text(
                    "Codenotch의 코드와 디자인 일부를 반영했습니다. © 2026 Vinz · MIT License",
                    "Includes code and design adapted from Codenotch. © 2026 Vinz · MIT License",
                ),
            );
            r.info("독립 프로젝트","Independent project", self.text(
                "CodeRim은 OpenAI 및 Anthropic과 제휴 관계가 없는 독립 도구입니다.",
                "CodeRim is independent and is not affiliated with or endorsed by OpenAI or Anthropic."));
        }
    }
}
