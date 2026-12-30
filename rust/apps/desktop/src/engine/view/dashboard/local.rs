//! Device totals and recovery guidance shared by Overview and Analytics.
use super::*;

impl App {
    pub(super) fn comparable_change<'a>(
        &self,
        report: &'a Report,
        provider: &Provider,
    ) -> Option<&'a analytics::Comparison> {
        report.comparison.as_ref().filter(|change| {
            !change.incomplete
                && !self.missing_sources(&provider.id)
                && self.prefs.collects(&provider.id)
                && !self
                    .prefs
                    .monitors
                    .get(&provider.id)
                    .is_some_and(|m| m.paused)
                && provider
                    .local_usage
                    .as_ref()
                    .is_some_and(|l| l.state == State::Ready && !l.stale)
        })
    }

    /// A failed scan can mark an empty projection stale. A calendar change
    /// also leaves the old totals in place while the new projection runs.
    pub(super) fn local_period(
        &self,
        provider: &Provider,
        period: Period,
        now: Timestamp,
    ) -> Option<coderim_contracts::Tokens> {
        let local = provider.local_usage.as_ref()?;
        let today = self.zone.to_datetime(now).date();
        if !local.state.readable()
            || local.time_zone_identifier != self.zone.iana_name().unwrap_or("UTC")
            || self.zone.to_datetime(local.periods_as_of).date() != today
        {
            return None;
        }
        let totals = *local.totals.get(&period)?;
        if totals.total() == 0
            && (!self.has_usage_events(&provider.id)
                || self.partial_period(provider, period)
                || local
                    .updated_at
                    .is_none_or(|at| at > now || self.zone.to_datetime(at).date() != today))
        {
            return None;
        }
        Some(totals)
    }

    pub(super) fn partial_period(&self, provider: &Provider, period: Period) -> bool {
        let local = provider.local_usage.as_ref();
        if self.missing_sources(&provider.id)
            || period == Period::AllTime && local.is_some_and(|s| s.history_complete == Some(false))
        {
            return true;
        }
        // The analytics worker clears its old result before each query.
        // Keep the coverage of the visible totals through that transition.
        if let Some(usage) = local
            && let Some(coverage) = self
                .services
                .get(&provider.id)
                .and_then(|s| s.coverage_at(usage.periods_as_of))
        {
            return coverage.periods[period as usize];
        }
        self.analysis.as_ref().map_or_else(
            || {
                local.is_some_and(|s| {
                    s.state == State::Partial
                        || (s.state == State::Stale && s.history_complete == Some(false))
                })
            },
            |report| report.period_partial[period as usize],
        )
    }

    /// Limit checks and local collection are independent. Don't direct a
    /// person to sign in to resolve a missing log or a paused collector.
    pub(super) fn local_guidance(&self, block: &mut Block, provider: &Provider, empty: bool) {
        let id = &provider.id;
        if self.prefs.monitors.get(id).is_some_and(|m| m.paused) {
            block.content.push(Item::Warning(
                self.text(
                    "수집을 일시 정지했습니다. 서비스 설정에서 다시 시작하세요.",
                    "Collection is paused. Resume in provider settings.",
                )
                .into(),
            ));
            block.content.push(Item::Links(vec![link(
                self.text("서비스 설정", "Provider settings"),
                Action::SelectProvider(id.clone()),
                "gearshape",
            )]));
        } else if !self.prefs.collects(id) {
            block.content.push(Item::Text(
                if self.has_usage_events(id) {
                    self.text(
                        "기록 수집이 꺼져 있어 이전에 수집한 기록만 표시합니다.",
                        "Collection is off. Only previously collected usage is available.",
                    )
                } else {
                    self.text(
                        "기록 수집을 켜면 이 Mac의 사용량을 확인할 수 있습니다.",
                        "Collection is off. Turn it on to see usage on this Mac.",
                    )
                }
                .into(),
            ));
            block.content.push(self.collection_switch(id));
        } else if self
            .prefs
            .monitors
            .get(id)
            .is_some_and(|m| m.selected.is_some())
            && !self.profile_roots.contains_key(id)
        {
            block.content.push(Item::Warning(
                self.text(
                    "선택한 프로필의 기록을 읽을 수 없습니다. 계정에서 프로필을 확인하세요.",
                    "Cannot read the selected profile. Check it in Accounts.",
                )
                .into(),
            ));
        } else if empty || self.missing_sources(id) {
            block.content.push(if empty {
                Item::Text(self.empty_usage_message(provider).into())
            } else {
                Item::Warning(
                    self.text(
                        "일부 세션 파일을 읽지 못했습니다. 접근 권한을 확인한 뒤 새로고침하세요.",
                        "Some session files could not be read. Check access, then refresh.",
                    )
                    .into(),
                )
            });
            if self.source_needs_access(provider) {
                block.content.push(Item::Links(vec![link(
                    self.text("기기 기록 진단", "Device diagnostics"),
                    Action::OpenSection(Section::Diagnostics),
                    "stethoscope",
                )]));
            }
        } else if self.has_usage_events(id)
            && (self.failed.contains(id)
                || provider
                    .local_usage
                    .as_ref()
                    .is_some_and(|l| l.stale || l.state == State::Stale))
        {
            block.content.push(Item::Warning(
                self.text(
                    "마지막으로 확인한 사용량입니다. 새로고침하여 최신 기록을 확인하세요.",
                    "Showing the last available usage. Refresh to check for newer records.",
                )
                .into(),
            ));
        }
    }

    pub(in crate::engine) fn source_needs_access(&self, provider: &Provider) -> bool {
        let id = &provider.id;
        self.failed.contains(id)
            || self.missing_sources(id)
            || provider
                .local_usage
                .as_ref()
                .is_some_and(|l| matches!(l.state, State::AccessDenied | State::Error))
    }

    fn empty_usage_message(&self, provider: &Provider) -> &'static str {
        let id = &provider.id;
        if self.services[id].local_job.busy() || self.query_job.busy() {
            self.text("기기 기록 읽는 중…", "Reading local usage…")
        } else if self.source_needs_access(provider) {
            self.text(
                "원본 세션 파일의 접근 권한을 확인하고 새로고침하세요.",
                "Check access to the session files, then refresh.",
            )
        } else if self.partial_period(provider, Period::Today)
            || self
                .analysis
                .as_ref()
                .is_some_and(|r| r.chart_partial && r.stats.events == 0)
        {
            self.text(
                "일부 기록을 읽지 못해 토큰 수를 확인할 수 없습니다. 새로고침하세요.",
                "Some records are incomplete. Refresh to check for token usage.",
            )
        } else if self.has_usage_events(id)
            && provider.local_usage.as_ref().is_some_and(|l| {
                l.state == State::Stale
                    || l.updated_at
                        .is_none_or(|at| self.zone.to_datetime(at).date() != self.calendar_day)
            })
        {
            self.text(
                "새로고침하여 오늘의 사용량을 확인하세요.",
                "Refresh to check today’s usage.",
            )
        } else if self.has_usage_events(id) {
            self.text(
                "사용량을 표시할 수 없습니다. 새로고침하여 다시 시도하세요.",
                "Couldn’t display usage. Refresh to try again.",
            )
        } else if self.stats.get(id).is_some_and(|s| s.files > 0)
            || self.has_older_chats()
            || self.has_conversation_activity()
        {
            self.text(
                "아직 기기에 기록된 토큰이 없습니다. 세션에서 토큰을 사용한 뒤 새로고침하세요.",
                "No tokens recorded on this Mac yet. Refresh after your session reports usage.",
            )
        } else if self.source == Source::Claude {
            self.text(
                "이 Mac에서 Claude Code 세션을 시작한 뒤 새로고침하세요.",
                "Start a Claude Code session on this Mac, then refresh.",
            )
        } else {
            self.text(
                "이 Mac에서 Codex 세션을 시작한 뒤 새로고침하세요.",
                "Start a Codex session on this Mac, then refresh.",
            )
        }
    }

    pub(super) fn has_usage_events(&self, id: &str) -> bool {
        self.stats.get(id).is_some_and(|s| s.events > 0)
            || self.analysis.as_ref().is_some_and(|r| r.stats.events > 0)
    }

    pub(super) fn missing_sources(&self, id: &str) -> bool {
        self.stats.get(id).is_some_and(|s| s.unavailable > 0)
            || self
                .analysis
                .as_ref()
                .is_some_and(|r| r.stats.unavailable > 0)
    }

    pub(super) fn has_older_chats(&self) -> bool {
        self.chat_index_enabled() && self.activity.current.catalog.iter().any(|s| s.index_only)
    }

    pub(super) fn has_conversation_activity(&self) -> bool {
        self.visible_conversation().is_some_and(|c| {
            c.tools.all.total > 0 || c.skills.all.total > 0 || c.messages.all.total > 0
        })
    }

    pub(super) fn collection_switch(&self, id: &str) -> Item {
        Item::Toggle(Choice::command(
            self.text("이 Mac의 기록 수집", "Collect usage on this Mac"),
            format!("pause/{id}"),
            self.prefs.collects(id),
        ))
    }

    pub(super) fn local_times(&self, provider: &Provider, now: Timestamp) -> String {
        let checked = provider
            .local_usage
            .as_ref()
            .and_then(|l| l.updated_at)
            .filter(|at| *at <= now);
        let event = self
            .stats
            .get(&provider.id)
            .and_then(|s| s.latest_ms)
            .and_then(|ms| Timestamp::from_millisecond(ms).ok())
            .filter(|at| *at <= now);
        let today = now.to_zoned(self.zone.clone()).date();
        let stamp = |t: Timestamp| {
            let local = t.to_zoned(self.zone.clone());
            if local.date() == today {
                local.strftime("%H:%M").to_string()
            } else {
                self.time(Some(t))
            }
        };
        [
            checked.map(|at| format!("{} {}", self.text("확인", "Checked"), stamp(at))),
            event.map(|at| format!("{} {}", self.text("최근 활동", "Last activity"), stamp(at))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }
}
