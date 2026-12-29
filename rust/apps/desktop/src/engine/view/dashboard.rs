//! The macOS pane is projected alongside the existing cross-platform rows.
//! Every chart, tooltip, interaction and accessibility string uses this same
//! account-checked value. Rendering never opens a database.
use super::*;
use crate::engine::usage::{Detail, Tab};
use analytics::{Grain, IntervalStyle};
use coderim_domain::periods::Period as LocalPeriod;
use coderim_presentation::usage::{
    Chart, Choice, Item, Limit, Metric, Picker, PlotStyle, Point, Rank, Section as Block, Series,
    Unit, UsagePage,
};
use coderim_storage::Group;
use jiff::civil::Date;
use std::ops::RangeInclusive;

mod charts;
mod coverage;
mod local;
mod tables;

fn cmd(value: impl Into<String>) -> Action {
    Action::Command(value.into())
}
fn link(title: &str, action: Action, symbol: &str) -> Choice {
    Choice {
        title: title.into(),
        action,
        symbol: (!symbol.is_empty()).then(|| symbol.into()),
        selected: false,
        logo: None,
    }
}
fn block(title: &str, subtitle: &str, card: bool) -> Block {
    Block {
        title: title.into(),
        subtitle: subtitle.into(),
        card,
        ..Default::default()
    }
}
fn field(title: &str, detail: impl Into<String>) -> Item {
    Item::Row(Row {
        title: title.into(),
        detail: detail.into(),
        action: None,
    })
}
fn share(total: i64, n: i64) -> Option<f64> {
    (total > 0).then(|| (n as f64 / total as f64).clamp(0., 1.))
}

impl App {
    fn device_scope(&self) -> &'static str {
        self.text("이 Mac의 모든 계정", "This Mac · all accounts")
    }

    fn report_scope(&self) -> &'static str {
        let filters = &self.selection;
        if filters.session.is_some() {
            self.text("이 Mac · 선택한 세션", "This Mac · selected session")
        } else if filters.project.is_some() || filters.model.is_some() || !filters.search.is_empty()
        {
            self.text("이 Mac · 필터 적용", "This Mac · filtered usage")
        } else {
            self.device_scope()
        }
    }

    fn api_estimate_label(&self) -> &'static str {
        self.text("API 단가 기준 추정액", "Estimated API cost")
    }

    fn period_label(&self, p: Period) -> &'static str {
        match p {
            Period::Today => self.text("오늘", "Today"),
            Period::Week => self.text("이번 주", "This Week"),
            Period::Month => self.text("이번 달", "This Month"),
            Period::AllTime => self.text("기기 기록", "Local History"),
        }
    }

    fn usage_metric(&self, title: &str, n: Option<i64>, action: Option<Action>) -> Metric {
        Metric {
            title: title.into(),
            value: n,
            compact: self.prefs.compact,
            action,
            note: String::new(),
        }
    }

    pub(in crate::engine) fn usage_tab(&self) -> Tab {
        match self.usage.current.tab {
            Tab::Analytics if !self.prefs.show_detail => Tab::Overview,
            tab => tab,
        }
    }

    pub(super) fn usage_page(&self, snapshot: &Snapshot, now: Timestamp) -> Option<UsagePage> {
        if self.paths.profile != Profile::Mac
            || self.section != Section::Usage
            || self.pending.is_some()
            || self.transfer.showing()
        {
            return None;
        }
        let p = &self.prefs;
        let screen = &self.usage.current;
        let mut page = UsagePage {
            destination: screen.destination,
            origins: self.usage.origins(),
            navigation_epoch: self.usage.epoch,
            search_enabled: false,
            search_scope: self.usage_search_scope(),
            compact: p.compact,
            can_go_back: self.usage.can_go_back() || screen.detail.is_some(),
            ..Default::default()
        };
        let id = self.source.as_str();
        let Some(provider) = snapshot.providers.iter().find(|s| s.id == id) else {
            let checking = self.login_cleanup.busy()
                || ["codex", "claude"]
                    .iter()
                    .any(|id| self.local_profiles.checking(id));
            let automatic = |id: &str| self.may_detect_new(id) && !p.mobile_paired;
            let prompt = match (automatic("codex"), automatic("claude")) {
                (true, true) => Some(self.text(
                    "이 Mac에서 Codex 또는 Claude Code를 사용한 뒤 새로고침하세요.",
                    "Use Codex or Claude Code on this Mac, then refresh.",
                )),
                (true, false) => Some(self.text(
                    "이 Mac에서 Codex를 사용한 뒤 새로고침하세요.",
                    "Use Codex on this Mac, then refresh.",
                )),
                (false, true) => Some(self.text(
                    "이 Mac에서 Claude Code를 사용한 뒤 새로고침하세요.",
                    "Use Claude Code on this Mac, then refresh.",
                )),
                (false, false) => None,
            };
            let mut ready = block(
                self.text("이 Mac의 사용량", "Usage on this Mac"),
                if checking {
                    self.text(
                        "이 Mac의 로그인 및 사용 기록을 확인하고 있습니다…",
                        "Checking this Mac for sign-ins and sessions…",
                    )
                } else if let Some(prompt) = prompt {
                    prompt
                } else if p.mobile_paired {
                    self.text(
                        "iPhone이 연결되어 있습니다. 서비스 설정에서 기기 기록 수집을 확인하세요.",
                        "An iPhone is paired. Review local collection in provider settings.",
                    )
                } else {
                    self.text(
                        "서비스 설정에서 Codex 또는 Claude Code의 기기 기록 수집을 켜세요.",
                        "Enable local collection for Codex or Claude Code in provider settings.",
                    )
                },
                false,
            );
            let mut links = Vec::new();
            if prompt.is_some() && !checking {
                links.push(link(
                    self.text("새로고침", "Refresh"),
                    cmd("detect-local"),
                    "arrow.clockwise",
                ));
            }
            links.push(link(
                self.text("서비스 설정", "Provider settings"),
                Action::OpenSection(Section::Providers),
                "gearshape",
            ));
            ready.content.push(Item::Links(links));
            page.sections.push(ready);
            if !snapshot.providers.is_empty() {
                self.summary_limits(&mut page, snapshot, now);
            }
            return Some(page);
        };
        let tab = self.usage_tab();
        page.search_enabled = p.show_detail && !matches!(screen.detail, Some(Detail::Account(_)));
        page.can_choose_scope = page.search_enabled
            && p.show_sessions
            && !matches!(screen.detail, Some(Detail::Projects | Detail::Session));
        let service = self.services.get(id)?;
        page.busy = self.query_job.busy();
        let usage_or_limits = p.collects(id) || p.allows_limits(id);
        let history = self.can_refresh_history(id);
        page.refreshing = service.busy()
            || service.local_job.busy()
            || (!usage_or_limits && history && service.account_job.busy());
        page.can_refresh =
            !p.monitors.get(id).is_some_and(|m| m.paused) && (usage_or_limits || history);
        page.providers = ["codex", "claude"]
            .into_iter()
            .filter_map(|key| {
                let s = snapshot.providers.iter().find(|s| s.id == key)?;
                let mut choice = Choice::command(&s.name, format!("source/{key}"), id == key);
                choice.logo = Some(key.into());
                Some(choice)
            })
            .collect();
        let mut account = self.monitored_label(id);
        if let Some(plan) = provider.plan.as_deref().filter(|s| {
            !s.is_empty()
                && !account
                    .split(" · ")
                    .any(|part| part.eq_ignore_ascii_case(s))
        }) {
            account.push_str(" · ");
            account.push_str(plan);
        }
        page.account = Some(link(
            &account,
            Action::OpenAccounts(id.into()),
            "person.crop.circle",
        ));
        page.tabs.push(Choice::command(
            self.text("개요", "Overview"),
            "usage/overview",
            tab == Tab::Overview,
        ));
        if p.show_detail {
            page.tabs.push(Choice::command(
                self.text("사용량 분석", "Usage analytics"),
                "usage/analytics",
                tab == Tab::Analytics,
            ));
        }
        let limits = format!(
            "{} {}",
            if id == "claude" { "Claude" } else { "Codex" },
            self.text("한도", "Limits")
        );
        page.tabs
            .push(Choice::command(limits, "usage/limits", tab == Tab::Limits));
        if let Some(detail) = screen.detail {
            page.detail = Some(
                match detail {
                    Detail::Usage => self.text("사용량", "Usage"),
                    Detail::Projects => self.text("프로젝트", "Projects"),
                    Detail::Sessions => self.text("세션", "Sessions"),
                    Detail::Session => self.text("세션 상세", "Session details"),
                    Detail::Project => self.text("프로젝트 상세", "Project details"),
                    Detail::Model => self.text("모델 상세", "Model details"),
                    Detail::Account(_) => self.text("ChatGPT 계정 이력", "ChatGPT account history"),
                }
                .into(),
            );
            match detail {
                Detail::Account(period) => self.account_period(&mut page, service, period),
                _ => self.analytics_page(&mut page, provider, Some(detail), now),
            }
        } else {
            match tab {
                Tab::Overview => self.overview(&mut page, provider, service, now),
                Tab::Analytics => self.analytics_page(&mut page, provider, None, now),
                Tab::Limits => self.usage_limits(&mut page, provider, snapshot, now),
            }
        }
        Some(page)
    }

    fn history_metrics(&self, provider: &Provider, account: bool, now: Timestamp) -> Vec<Metric> {
        let server = self
            .services
            .get(&provider.id)
            .and_then(|s| s.account.as_ref());
        [Period::Week, Period::Month, Period::AllTime]
            .into_iter()
            .map(|period| {
                let value = if account {
                    server.map(|s| match period {
                        Period::Week => s.week,
                        Period::Month => s.month,
                        _ => s.all,
                    })
                } else {
                    self.local_period(provider, period, now).map(|t| t.total())
                };
                let caption = if account && period == Period::AllTime {
                    self.text("누적", "Lifetime")
                } else {
                    self.period_label(period)
                };
                let path = if account { "account" } else { "open" };
                let key = if period == Period::AllTime {
                    "all"
                } else {
                    period.as_str()
                };
                let action = (value.is_some() && (account || self.prefs.show_detail))
                    .then(|| cmd(format!("usage/{path}/{key}")));
                let mut metric = self.usage_metric(caption, value, action);
                if !account && value.is_some() && self.partial_period(provider, period) {
                    metric.note = self.text("일부 기록", "Partial").into();
                }
                metric
            })
            .collect()
    }

    pub(super) fn can_refresh_history(&self, id: &str) -> bool {
        self.history_enabled(id)
            && self.history_configured()
            && !self.login_cleanup.pauses(id)
            && !self.accounts.job.busy()
            && !self.history_limited()
    }
    pub(super) fn history_configured(&self) -> bool {
        self.prefs.monitors.get("codex").is_some_and(|m| {
            m.fields.contains("profile_token") && m.fields.contains("profile_account")
        })
    }

    fn history_limited(&self) -> bool {
        self.history_limited_until
            .is_some_and(|t| Instant::now() < t)
    }

    fn history_status(&self, service: &Service) -> Item {
        if !service.account_consent {
            return Item::Text(
                self.text("ChatGPT 계정 이력 꺼짐", "ChatGPT history is off.")
                    .into(),
            );
        }
        if self.login_cleanup.pauses("codex") {
            return Item::Text(self.login_pause_notice().into());
        }
        if self.prefs.monitors.get("codex").is_none_or(|m| m.paused) {
            return Item::Text(
                self.text(
                    "계정 이력 확인 일시 정지",
                    "Account history checks are paused.",
                )
                .into(),
            );
        }
        if service.account_job.busy() {
            return Item::Text(
                self.text("계정 이력 확인 중…", "Checking account history…")
                    .into(),
            );
        }
        let (title, detail) = if !self.history_configured() {
            (
                self.text("ChatGPT 이력 설정 마치기", "Finish ChatGPT history setup"),
                self.text(
                    "API 토큰과 계정 ID를 저장하세요.",
                    "Save the API token and account ID.",
                ),
            )
        } else if self.history_limited() {
            return Item::Warning(
                self.text(
                    "계정 이력 요청 제한 · 잠시 후 다시 시도하세요.",
                    "Account history is rate limited. Try again later.",
                )
                .into(),
            );
        } else {
            (
                self.text("계정 이력 설정", "Account history settings"),
                self.text(
                    "집계가 없습니다. 설정을 확인하거나 새로고침하세요.",
                    "No account totals yet. Check settings or refresh.",
                ),
            )
        };
        Item::Row(Row {
            title: title.into(),
            detail: detail.into(),
            action: Some(if self.usage.current.detail.is_none() {
                cmd("overview-history/setup")
            } else {
                Action::SelectProvider("codex".into())
            }),
        })
    }

    // Reprojection changes the active week and month even in Manual mode.
    // The measurement timestamp and the server's last day stay unchanged.
    fn account_dates(
        &self,
        period: LocalPeriod,
        as_of: Date,
    ) -> std::result::Result<RangeInclusive<Date>, jiff::Error> {
        use jiff::ToSpan;
        let day = self.calendar_day;
        let (first, last) = match period {
            LocalPeriod::Week => {
                let bounds = Bounds::new(&day.to_zoned(self.zone.clone())?, self.prefs.week)?;
                let start = Timestamp::from_millisecond(bounds.week)?
                    .to_zoned(self.zone.clone())
                    .date();
                (start, start.checked_add(6.days())?)
            }
            LocalPeriod::Month => (day.first_of_month(), day.last_of_month()),
            _ => (Date::MIN, as_of),
        };
        Ok(first..=last.min(as_of))
    }

    fn account_period(&self, page: &mut UsagePage, service: &Service, period: LocalPeriod) {
        let mut card = block(
            self.text("서버 집계", "Account totals"),
            self.text(
                "이 Mac의 로컬 토큰과 별도입니다.",
                "Separate from the tokens recorded on this Mac.",
            ),
            true,
        );
        if let Some(data) = service.account.as_ref().filter(|_| service.account_consent) {
            let (value, label) = match period {
                LocalPeriod::Week => (data.week, self.period_label(Period::Week)),
                LocalPeriod::Month => (data.month, self.period_label(Period::Month)),
                _ => (data.all, self.text("누적", "Lifetime")),
            };
            card.content
                .push(Item::Metric(self.usage_metric(label, Some(value), None)));
            card.content.push(field(
                self.text("서버 기준일", "Server as of"),
                data.as_of.to_string(),
            ));
            card.content.push(field(
                self.text("측정 시각", "Measured"),
                self.time(Some(data.measured)),
            ));
            if let Ok(dates) = self.account_dates(period, data.as_of) {
                for (date, count) in data
                    .daily
                    .iter()
                    .rev()
                    .filter(|(date, _)| dates.contains(date))
                    .take(50)
                {
                    card.content.push(field(
                        &date.to_string(),
                        coderim_presentation::count(*count, false),
                    ));
                }
            }
        } else {
            card.content.push(self.history_status(service));
        }
        page.sections.push(card);
    }

    /// Round the overview to cents while distinguishing a small positive
    /// estimate from zero. Detailed views retain the exact nanodollar amount.
    fn overview_cost(&self, cost: &coderim_domain::pricing::Estimate) -> String {
        const CENT: i128 = 10_000_000;
        let Some(known) = cost.subtotal else {
            return self.text("단가 미확인", "No pricing").into();
        };
        let nanos = known.nanos();
        let mut price = if (1..CENT).contains(&nanos) {
            self.text("USD 0.01 미만", "< USD 0.01").into()
        } else {
            let cents = nanos / CENT + i128::from(nanos % CENT >= CENT / 2);
            format!("USD {}.{:02}", cents / 100, cents % 100)
        };
        if cost.excluded_tokens > 0 {
            price.push_str(self.text(" · 부분 합계", " · partial"));
        }
        price
    }

    fn overview(
        &self,
        page: &mut UsagePage,
        provider: &Provider,
        service: &Service,
        now: Timestamp,
    ) {
        let p = &self.prefs;
        let mut today = block(self.text("오늘", "Today"), self.device_scope(), false);
        let reading = self.local_period(provider, Period::Today, now);
        if let Some(totals) = reading {
            let metric = |name: &str, value| self.usage_metric(name, Some(value), None);
            let mut breakdown = vec![metric(self.text("입력", "Input"), totals.input_tokens)];
            if p.cached {
                breakdown.push(metric(
                    self.text("입력 중 캐시", "Cached within input"),
                    totals.cached_input_tokens,
                ));
            }
            breakdown.push(metric(self.text("출력", "Output"), totals.output_tokens));
            let total = self.usage_metric(
                self.text("토큰", "tokens"),
                Some(totals.total()),
                p.show_detail.then(|| cmd("usage/open/today")),
            );
            today.content.push(Item::Today(total, breakdown));
            if self.source == Source::Codex
                && p.show_detail
                && p.show_cost
                && totals.total() > 0
                && let Some(report) = &self.analysis
                && report.today_cost_tokens == totals.total()
                && let Some(cost) = report.today_cost.as_ref()
            {
                today.content.push(Item::Text(format!(
                    "{} · {}",
                    self.api_estimate_label(),
                    self.overview_cost(cost)
                )));
            }
            if self.partial_period(provider, Period::Today) && !self.missing_sources(&provider.id) {
                today.content.push(Item::Warning(
                    self.text(
                        "오늘 기록 중 확인된 토큰만 합산했습니다.",
                        "Some of today’s usage is incomplete. Only verified tokens are counted.",
                    )
                    .into(),
                ));
            }
        }
        self.local_guidance(&mut today, provider, reading.is_none());
        if !p.show_detail {
            today.content.push(Item::Row(Row {
                title: self.text("상세 분석 꺼짐", "Analytics is off").into(),
                detail: self
                    .text("일반 → 분석과 한도 표시", "General → Analytics and limits")
                    .into(),
                action: Some(Action::OpenSection(Section::General)),
            }));
        }
        page.sections.push(today);
        let account = service.account_consent && self.source == Source::Codex;
        let periods = self.history_metrics(provider, false, now);
        if periods.iter().any(|m| m.value.is_some()) {
            let mut history = block(
                self.text("이력", "History"),
                self.text("이 Mac", "This Mac"),
                false,
            );
            if p.show_time {
                let times = self.local_times(provider, now);
                if !times.is_empty() {
                    history.subtitle.push_str(" · ");
                    history.subtitle.push_str(&times);
                }
            }
            if let Some(note) = Metric::shared_note(&periods) {
                history.subtitle.push_str(" · ");
                history.subtitle.push_str(note);
            }
            let has_partial_total = periods.iter().any(|metric| !metric.note.is_empty());
            history.content.push(Item::History(periods));
            if has_partial_total
                && !self.partial_period(provider, Period::Today)
                && !self.missing_sources(&provider.id)
            {
                history.content.push(Item::Warning(
                    self.text(
                        "‘일부 기록’으로 표시된 합계에는 확인된 토큰만 포함됩니다.",
                        "Totals marked “Partial” include verified tokens only.",
                    )
                    .into(),
                ));
            }
            page.sections.push(history);
        }
        if p.show_detail {
            // Avoid empty destinations on first use. A Codex chat can
            // still be available in Sessions before any tokens are read.
            let usage = reading.is_some() || self.has_usage_events(&provider.id);
            let mut links = Vec::new();
            if usage {
                links.push(link(
                    self.text("기간별", "By date"),
                    cmd("usage/open/usage"),
                    "calendar",
                ));
            }
            if usage && p.show_projects {
                links.push(link(
                    self.text("프로젝트", "Projects"),
                    cmd("usage/open/projects"),
                    "folder",
                ));
            }
            if p.show_sessions && (usage || self.has_older_chats()) {
                links.push(link(
                    self.text("세션", "Sessions"),
                    cmd("usage/open/sessions"),
                    "text.bubble",
                ));
            }
            if !links.is_empty() {
                page.sections.push(Block {
                    content: vec![Item::Links(links)],
                    ..Default::default()
                });
            }
            if let Some(week) = self.recent_week(provider, now) {
                page.sections.push(week);
            }
        }
        // Keep account-wide totals outside the local history and navigation
        // group. A pending account check must not obscure local figures.
        let mut profile = Block::default();
        if account {
            profile = block(
                self.text("ChatGPT 계정 이력", "ChatGPT account history"),
                self.text("이 Mac의 사용량과 별도", "Separate from this Mac"),
                false,
            );
            if let Some(data) = &service.account {
                profile
                    .content
                    .push(Item::History(self.history_metrics(provider, true, now)));
                profile.content.push(Item::Text(format!(
                    "{} {} · {} {} · {}",
                    self.text("서버 기준일", "Server as of"),
                    data.as_of,
                    self.text("측정", "Measured"),
                    self.time(Some(data.measured)),
                    self.text(
                        "계정 집계는 늦게 반영될 수 있습니다.",
                        "Account totals may lag."
                    )
                )));
            } else {
                profile.content.push(self.history_status(service));
            }
        }
        if self.source == Source::Codex
            && !self.login_cleanup.pauses("codex")
            && p.monitors.get("codex").is_some_and(|m| !m.paused)
        {
            let (title, detail, action) = if account {
                (
                    self.text("ChatGPT 이력 제외", "Stop including ChatGPT history"),
                    self.text("기기 기록 유지", "Keep device history"),
                    cmd("overview-history/off"),
                )
            } else if self.history_configured() {
                (
                    self.text("ChatGPT 이력 포함", "Include ChatGPT history"),
                    self.text("계정 이력 조회 허용", "Allow account history checks"),
                    cmd("overview-history/on"),
                )
            } else {
                (
                    self.text("ChatGPT 이력 설정", "Set up ChatGPT history"),
                    self.text("선택 사항 · Codex 설정", "Optional · Codex settings"),
                    cmd("overview-history/setup"),
                )
            };
            profile.content.push(Item::Row(Row {
                title: title.into(),
                detail: detail.into(),
                action: Some(action),
            }));
        }
        if !profile.content.is_empty() {
            page.sections.push(profile);
        }
    }

    fn usage_limits(
        &self,
        page: &mut UsagePage,
        provider: &Provider,
        snapshot: &Snapshot,
        now: Timestamp,
    ) {
        let id = &provider.id;
        let p = &self.prefs;
        let service = &self.services[id];
        let limits = &provider.limits;
        let paused = p.monitors.get(id).is_some_and(|m| m.paused);
        let can_check = !paused && !self.login_cleanup.pauses(id);
        let enabled = can_check && p.allows_limits(id);
        let has_limits = snapshot
            .providers
            .iter()
            .any(|s| self.monitoring_mode(&s.id).is_none() && !self.login_cleanup.pauses(&s.id));
        let mut title = if enabled {
            self.status(limits.state).to_owned()
        } else {
            String::new()
        };
        if enabled
            && let Some(measured) = limits
                .updated_at
                .filter(|_| p.show_time || limits.state == State::Stale)
        {
            title.push_str(&format!(" · {}", self.time(Some(measured))));
        }
        let mut card = block(self.text("계정 한도", "Account limits"), &title, true);
        if enabled && let Some(error) = service.failure {
            // Waiting can also mean an unverified account or an empty
            // projection. It does not tell us whether a hook is installed.
            let message = if self.source == Source::Claude && error == Failure::Waiting {
                self.text(
                    "아직 상태 줄을 연결하지 않았다면 연결 설정 → Claude 상태 줄 연결을 선택하세요. 새 Claude Code 세션에서 첫 응답을 받은 뒤 다시 시도하세요.",
                    "If the status line isn’t connected, choose Connection settings → Connect status line. Retry after the first reply in a new Claude Code session.",
                )
            } else {
                self.failure(error)
            };
            card.content.push(Item::Warning(message.into()));
        }
        let head = provider.headline(self.paths.profile);
        for w in &limits.windows {
            if !enabled || !self.card_limit(provider, w, head, "usage") {
                continue;
            }
            let credit = w.unit.as_deref() == Some("resets");
            let remaining = w.remaining_percent();
            // The bar shows the remaining balance. Lead with that figure
            // without changing any reported counts or allowance captions.
            let mut reading = if let Some(used) = w.used_percent
                && w.used_count.is_none()
                && w.remaining_count.is_none()
                && w.display_value.is_none()
                && !credit
            {
                use coderim_presentation::notch::percent;
                format!(
                    "{} {} · {} {}",
                    percent(used, true),
                    self.text("남음", "left"),
                    percent(used, false),
                    self.text("사용", "used"),
                )
            } else {
                self.reading(w, false)
            };
            if credit {
                reading.push_str(self.text(" · 조회 전용", " · Read only"));
            } else if limits.state == State::Ready
                && let Some(left) = remaining
            {
                if left <= 10. {
                    reading.push_str(self.text(" · 위험", " · Critical"));
                } else if left <= 25. {
                    reading.push_str(self.text(" · 낮음", " · Low"));
                }
            }
            let reset = self.reset(w, now).map_or_else(String::new, |s| {
                format!("{} {s}", self.text("초기화", "Resets"))
            });
            card.content.push(Item::Limit(Limit {
                title: self.limit_title(w),
                reading,
                remaining,
                reset,
                pace: self.limit_pace(provider, w, now).unwrap_or_default(),
                stale: limits.state != State::Ready,
            }));
        }
        if card.content.is_empty() {
            card.content.push(Item::Text(
                if paused {
                    self.text(
                        "일시 정지됨 · 서비스 설정에서 다시 시작하세요.",
                        "Paused. Resume in provider settings.",
                    )
                } else if self.login_cleanup.pauses(id) {
                    self.login_pause_notice()
                } else if !p.allows_limits(id) {
                    self.text(
                        "한도 조회를 켜면 계정의 잔여 한도와 초기화 시각을 확인합니다.",
                        "Turn on account checks to see remaining limits and reset times.",
                    )
                } else if service.busy() {
                    self.text("한도 확인 중…", "Checking limits…")
                } else if !limits.windows.is_empty() {
                    self.text(
                        "표시 설정에서 한도를 숨겼습니다. 아래에서 표시할 항목을 선택하세요.",
                        "Limits are hidden. Choose what to show below.",
                    )
                } else {
                    self.text(
                        "확인된 한도가 없습니다. 연결 설정을 확인하세요.",
                        "No limits reported. Check your connection settings.",
                    )
                }
                .into(),
            ));
        }
        if enabled && let Some((title, action)) = self.extra_limits(provider, "usage") {
            card.content.push(Item::Links(vec![link(
                &title,
                action,
                "list.bullet.indent",
            )]));
        }
        if enabled && service.failure.is_some() && page.can_refresh && !page.refreshing {
            card.content.push(Item::Links(vec![link(
                self.text("다시 시도", "Retry"),
                cmd(format!("usage-refresh/{id}")),
                "arrow.clockwise",
            )]));
        }
        if can_check {
            card.content.push(Item::Toggle(Choice::command(
                self.text("계정 한도 조회", "Check account limits"),
                format!("local-limits/{id}"),
                p.allows_limits(id),
            )));
        }
        let mut links = vec![];
        if enabled && self.source == Source::Codex {
            links.push(link(
                self.text("다른 계정 한도만 보기", "View another account’s limits"),
                Action::OpenAccounts(id.clone()),
                "person.2",
            ));
        }
        links.push(link(
            self.text("연결 설정", "Connection settings"),
            Action::SelectProvider(id.clone()),
            "gearshape",
        ));
        card.content.push(Item::Links(links));
        if has_limits {
            card.content.push(Item::Disclosure(Choice::command(
                self.text("모든 제공업체 한도", "Limits for all providers"),
                "usage/all-limits",
                self.usage.current.show_limits,
            )));
        }
        page.sections.push(card);
        if has_limits && self.usage.current.show_limits {
            self.summary_limits(page, snapshot, now);
        }
        // Local-only discovery should not expose settings for account data
        // that no service is checking. Keep collection independently usable.
        let heading = match (has_limits, paused) {
            (false, true) => return,
            (false, false) => self.text("이 Mac의 사용량", "Usage on this Mac"),
            (true, true) => self.text("한도 표시", "Limit display"),
            (true, false) => self.text("표시와 수집", "Display and collection"),
        };
        let mut options = block(heading, "", false);
        if has_limits {
            options.content.push(Item::Toggle(Choice::command(
                self.text(
                    "모든 제공업체의 추가 한도 표시",
                    "Show additional limits for all providers",
                ),
                "extra",
                p.show_extra,
            )));
        }
        if enabled && self.source == Source::Codex {
            options.content.push(Item::Toggle(Choice::command(
                self.text("초기화 크레딧 표시", "Show reset credits"),
                "credits",
                p.show_credits,
            )));
        }
        if !paused {
            options.content.push(self.collection_switch(id));
        }
        page.sections.push(options);
    }

    fn summary_limits(&self, page: &mut UsagePage, snapshot: &Snapshot, now: Timestamp) {
        let mut all = block(self.text("모든 제공업체", "All providers"), "", true);
        for provider in &snapshot.providers {
            let ring = self.ring(provider, now);
            all.content.push(Item::Row(Row {
                title: ring.label,
                detail: if ring.detail == ring.state {
                    ring.state
                } else {
                    format!("{} · {}", ring.detail, ring.state)
                },
                action: Some(Action::SelectProvider(provider.id.clone())),
            }));
        }
        page.sections.push(all);
    }
}
