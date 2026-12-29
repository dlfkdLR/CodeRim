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

mod charts;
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
            let mut ready = block(
                self.text("기기 기록", "Device history"),
                self.text(
                    "Codex 또는 Claude Code를 연결해 이 Mac의 토큰 사용량을 확인하세요.",
                    "Connect Codex or Claude Code to see token use on this Mac.",
                ),
                false,
            );
            ready.content.push(Item::Links(vec![link(
                self.text("제공업체 연결", "Connect a provider"),
                Action::OpenSection(Section::Providers),
                "plus.circle",
            )]));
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
        page.refreshing = service.busy() || service.local_job.busy();
        page.can_refresh = !p.monitors.get(id).is_some_and(|m| m.paused)
            && (p.collects(id) || p.allows_limits(id));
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
        if let Some(plan) = provider.plan.as_deref().filter(|s| !s.is_empty()) {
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
                _ => self.analytics_page(&mut page, provider, Some(detail)),
            }
        } else {
            match tab {
                Tab::Overview => self.overview(&mut page, provider, service),
                Tab::Analytics => self.analytics_page(&mut page, provider, None),
                Tab::Limits => self.usage_limits(&mut page, provider, snapshot, now),
            }
        }
        Some(page)
    }

    fn history_metrics(&self, provider: &Provider, account: bool) -> Vec<Metric> {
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
                    provider
                        .local_usage
                        .as_ref()
                        .filter(|local| local.state.readable())
                        .and_then(|local| local.totals.get(&period))
                        .map(|t| t.total())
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
                if !account && self.partial_period(provider, period) {
                    metric.note = self.text("일부 기록", "Partial").into();
                }
                metric
            })
            .collect()
    }

    fn partial_period(&self, provider: &Provider, period: Period) -> bool {
        let local = provider.local_usage.as_ref();
        period == Period::AllTime && local.is_some_and(|s| s.history_complete == Some(false))
            || self.analysis.as_ref().map_or_else(
                || local.is_some_and(|s| s.state == State::Partial),
                |report| report.period_partial[period as usize],
            )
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
            if let Ok(bounds) =
                Bounds::new(&data.measured.to_zoned(self.zone.clone()), self.prefs.week)
            {
                let start = Timestamp::from_millisecond(bounds.start(period))
                    .ok()
                    .map(|s| s.to_zoned(self.zone.clone()).date());
                for (date, count) in data
                    .daily
                    .iter()
                    .rev()
                    .filter(|(d, _)| start.is_none_or(|s| *d >= s) && *d <= data.as_of)
                    .take(50)
                {
                    card.content.push(field(
                        &date.to_string(),
                        coderim_presentation::count(*count, false),
                    ));
                }
            }
        } else {
            card.content.push(Item::Warning(
                self.text(
                    "계정 이력을 다시 확인하세요.",
                    "Refresh to check account history.",
                )
                .into(),
            ));
        }
        page.sections.push(card);
    }

    fn overview(&self, page: &mut UsagePage, provider: &Provider, service: &Service) {
        let p = &self.prefs;
        let mut today = block(
            self.text("오늘", "Today"),
            self.text("이 Mac", "This Mac"),
            false,
        );
        if let Some(local) = provider.local_usage.as_ref().filter(|s| s.state.readable())
            && let Some(totals) = local.totals.get(&Period::Today)
        {
            let metric = |name: &str, value| self.usage_metric(name, Some(value), None);
            let mut breakdown = vec![metric(self.text("입력", "Input"), totals.input_tokens)];
            if p.cached {
                breakdown.push(metric(
                    self.text("캐시 입력", "Cached input"),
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
                && let Some(cost) = report.today_cost.as_ref()
            {
                today.content.push(Item::Text(format!(
                    "{} · {}",
                    self.text("오늘 API 환산액", "Today’s API estimate"),
                    self.estimated_cost(cost)
                )));
            }
            if self.partial_period(provider, Period::Today) {
                today.content.push(Item::Warning(
                    self.text(
                        "오늘 일부 기록을 읽지 못했습니다.",
                        "Some of today’s usage could not be read.",
                    )
                    .into(),
                ));
            }
            if local.stale || local.state == State::Stale {
                today.content.push(Item::Warning(
                    self.text(
                        "마지막으로 확인한 사용량입니다.",
                        "Showing the last available usage.",
                    )
                    .into(),
                ));
            }
            if p.show_time {
                let last = self
                    .stats
                    .get(&provider.id)
                    .and_then(|s| s.latest_ms)
                    .and_then(|t| Timestamp::from_millisecond(t).ok());
                today.content.push(Item::Text(format!(
                    "{} {}  ·  {} {}",
                    self.text("수집 확인", "Checked"),
                    self.time(local.updated_at),
                    self.text("최근 이벤트", "Latest event"),
                    self.time(last)
                )));
            }
        } else {
            today.content.push(Item::Text(
                if page.refreshing {
                    self.text("기기 기록 읽는 중…", "Reading local usage…")
                } else if self.source == Source::Claude {
                    self.text(
                        "Claude Code 세션을 시작한 뒤 새로고침하세요.",
                        "Start a Claude Code session, then refresh.",
                    )
                } else {
                    self.text("아직 기기 기록이 없습니다.", "No local usage yet.")
                }
                .into(),
            ));
        }
        page.sections.push(today);
        let account = service.account_consent && self.source == Source::Codex;
        let mut history = block(
            self.text("이력", "History"),
            if account {
                self.text("ChatGPT 계정", "ChatGPT account")
            } else {
                self.text("이 Mac", "This Mac")
            },
            false,
        );
        history
            .content
            .push(Item::History(self.history_metrics(provider, account)));
        if account {
            if let Some(data) = &service.account {
                history.content.push(Item::Text(format!(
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
                history.content.push(Item::Warning(self.text("계정 집계가 아직 도착하지 않았습니다. 기기 기록은 별도로 확인할 수 있습니다.",
                    "Waiting for account totals. You can still inspect local history.").into()));
            }
            history.content.push(Item::Text(
                self.text(
                    "이 Mac의 기록 · 계정 통계와 별도",
                    "This Mac · separate from account totals",
                )
                .into(),
            ));
            history
                .content
                .push(Item::History(self.history_metrics(provider, false)));
        }
        if self.partial_period(provider, Period::AllTime) {
            history.content.push(Item::Warning(
                self.text(
                    "보존된 기기 이력 중 일부가 누락됐습니다. 확인된 토큰만 표시합니다.",
                    "Some retained local history is missing. Only verified tokens are included.",
                )
                .into(),
            ));
        }
        if self.source == Source::Codex
            && !self.login_cleanup.pauses("codex")
            && let Some(m) = p.monitors.get("codex").filter(|m| !m.paused)
        {
            let ready = m.fields.contains("profile_token") && m.fields.contains("profile_account");
            let (title, detail, action) = if account {
                (
                    self.text("ChatGPT 이력 제외", "Stop including ChatGPT history"),
                    self.text("기기 기록 유지", "Keep device history"),
                    cmd("overview-history/off"),
                )
            } else {
                let title = self.text("ChatGPT 이력 포함", "Include ChatGPT history");
                if ready {
                    (
                        title,
                        self.text("계정 이력 조회 허용", "Allow account history checks"),
                        cmd("overview-history/on"),
                    )
                } else {
                    (
                        title,
                        self.text("Codex에서 연결 설정", "Set up in Codex"),
                        Action::SelectProvider("codex".into()),
                    )
                }
            };
            history.content.push(Item::Row(Row {
                title: title.into(),
                detail: detail.into(),
                action: Some(action),
            }));
        }
        if p.show_detail {
            let mut links = vec![link(
                self.text("사용량", "Usage"),
                cmd("usage/open/usage"),
                "chart.xyaxis.line",
            )];
            if p.show_projects {
                links.push(link(
                    self.text("프로젝트", "Projects"),
                    cmd("usage/open/projects"),
                    "folder",
                ));
            }
            if p.show_sessions {
                links.push(link(
                    self.text("세션", "Sessions"),
                    cmd("usage/open/sessions"),
                    "text.bubble",
                ));
            }
            page.sections.push(Block {
                content: vec![Item::Links(links)],
                ..Default::default()
            });
        }
        page.sections.push(history);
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
        let mut title = self.status(limits.state).to_owned();
        if let Some(plan) = provider.plan.as_deref() {
            title = format!("{plan} · {title}");
        }
        if let Some(measured) = limits
            .updated_at
            .filter(|_| p.show_time || limits.state == State::Stale)
        {
            title.push_str(&format!(" · {}", self.time(Some(measured))));
        }
        let mut card = block(self.text("계정 한도", "Account limits"), &title, true);
        if let Some(error) = service.failure {
            card.content.push(Item::Warning(self.failure(error).into()));
        }
        let head = provider.headline(self.paths.profile);
        for w in &limits.windows {
            if !self.card_limit(provider, w, head, "usage") {
                continue;
            }
            let credit = w.unit.as_deref() == Some("resets");
            let remaining = w.remaining_percent();
            let mut reading = self.reading(w, false);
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
                if self.login_cleanup.pauses(id) {
                    self.login_pause_notice()
                } else if !p.allows_limits(id) {
                    self.text(
                        "계정 한도 조회가 꺼져 있습니다.",
                        "Account limit checks are off.",
                    )
                } else if page.refreshing {
                    self.text("한도 확인 중…", "Checking limits…")
                } else {
                    self.text(
                        "확인된 한도가 없습니다. 연결 설정을 확인하세요.",
                        "No limits reported. Check your connection settings.",
                    )
                }
                .into(),
            ));
        }
        if self.source == Source::Codex
            && p.allows_limits(id)
            && !self.login_cleanup.pauses(id)
            && !p.monitors.get(id).is_some_and(|m| m.paused)
        {
            card.content.push(Item::Links(vec![link(
                self.text("다른 계정 한도만 보기", "View another account’s limits"),
                Action::OpenAccounts(id.clone()),
                "person.2",
            )]));
        }
        if let Some((title, action)) = self.extra_limits(provider, "usage") {
            card.content.push(Item::Links(vec![link(
                &title,
                action,
                "list.bullet.indent",
            )]));
        }
        if service.failure.is_some() && page.can_refresh && !page.refreshing {
            card.content.push(Item::Links(vec![link(
                self.text("다시 시도", "Retry"),
                cmd(format!("usage-refresh/{id}")),
                "arrow.clockwise",
            )]));
        }
        card.content.push(Item::Links(vec![
            link(
                self.text("연결 설정", "Connection settings"),
                Action::SelectProvider(id.clone()),
                "gearshape",
            ),
            link(
                self.text("전체 보기", "View all"),
                cmd("usage/all-limits"),
                "list.bullet",
            ),
        ]));
        page.sections.push(card);
        let mut options = block(
            self.text("표시와 수집", "Display and collection"),
            self.text(
                "표시 옵션은 보관된 기록과 발행 범위를 변경하지 않습니다.",
                "Display options leave retained history and published data unchanged.",
            ),
            false,
        );
        let mut toggle = |label, action: String, active| {
            options
                .content
                .push(Item::Toggle(Choice::command(label, action, active)))
        };
        toggle(
            self.text(
                "추가 한도 · 전체 서비스",
                "Additional limits · all services",
            ),
            "extra".into(),
            p.show_extra,
        );
        if self.source == Source::Codex {
            toggle(
                self.text("초기화 크레딧 표시", "Show reset credits"),
                "credits".into(),
                p.show_credits,
            );
        }
        if !p.monitors.get(id).is_some_and(|m| m.paused) {
            if !self.login_cleanup.pauses(id) {
                toggle(
                    self.text("계정 한도 조회", "Check account limits"),
                    format!("local-limits/{id}"),
                    p.allows_limits(id),
                );
            }
            toggle(
                self.text("이 Mac의 기록 수집", "Collect usage on this Mac"),
                format!("pause/{id}"),
                p.collects(id),
            );
        } else {
            options.content.push(Item::Warning(
                self.text(
                    "일시 중지됨 · 제공업체에서 다시 시작하세요.",
                    "Paused. Resume in Providers.",
                )
                .into(),
            ));
        }
        page.sections.push(options);
        if self.usage.current.show_limits {
            self.summary_limits(page, snapshot, now);
        }
    }

    fn summary_limits(&self, page: &mut UsagePage, snapshot: &Snapshot, now: Timestamp) {
        let mut all = block(self.text("모든 제공업체", "All providers"), "", true);
        for provider in &snapshot.providers {
            let ring = self.ring(provider, now);
            all.content.push(Item::Row(Row {
                title: ring.label,
                detail: format!("{} · {}", ring.detail, ring.state),
                action: Some(Action::SelectProvider(provider.id.clone())),
            }));
        }
        page.sections.push(all);
    }
}
