//! Construct the notch card from the same evaluated snapshot used by the
//! settings and CLI paths. This must not read profiles, files or the network.
use super::*;
use coderim_presentation::notch::{Card, Limit, percent};
use std::hash::{DefaultHasher, Hash, Hasher};

#[cfg(test)]
mod tests;

impl App {
    pub(in crate::engine) fn notch_scope(&self, id: &str) -> Option<u64> {
        let service = self.services.get(id)?;
        let mut scope = DefaultHasher::new();
        id.hash(&mut scope);
        // An account change followed by an immediate reversal
        // must not make a previously queued action valid again.
        self.activity.revision.hash(&mut scope);
        service.scope().hash(&mut scope);
        std::mem::discriminant(service.measured_account()).hash(&mut scope);
        if let providers::MeasuredAccount::Verified(account) = service.measured_account() {
            account.hash(&mut scope);
        }
        Some(scope.finish())
    }

    fn ring_refreshable(&self, id: &str) -> bool {
        let p = &self.prefs;
        self.paths.profile == Profile::Mac
            && self.pending.is_none()
            && p.visible
            && p.ordered.iter().any(|key| key == id)
            && !p.monitors.get(id).is_some_and(|m| m.paused)
            && contract::provider(id).is_some_and(|d| !d.paid)
            && (p.allows_limits(id)
                || local_source(id).is_some() && p.collects(id)
                || self.can_refresh_history(id))
    }

    /// A previously valid click can sit in the queue while the selected
    /// monitor or account changes. Check again before any I/O.
    pub(in crate::engine) fn refresh_ring(&mut self, arg: &str) {
        let Some((id, scope)) = arg.split_once('/') else {
            return;
        };
        let Ok(scope) = scope.parse::<u64>() else {
            return;
        };
        if self.prefs.shows_in_notch(id)
            && self.notch_scope(id) == Some(scope)
            && self.ring_refreshable(id)
            && self.services.get(id).is_some_and(|s| {
                !s.busy()
                    && !s.local_job.busy()
                    && (self.prefs.allows_limits(id)
                        || self.prefs.collects(id)
                        || !s.account_job.busy())
            })
        {
            self.refresh(id, Reason::User);
        }
    }

    pub(super) fn automatic_reset(&self, at: Timestamp, now: Timestamp) -> String {
        if at <= now {
            // An elapsed estimate ages the reading. Only a subsequent report
            // can confirm that the provider actually reset the allowance.
            return format!(
                "{} · {}",
                self.time(Some(at)),
                self.text("확인 필요", "Unconfirmed")
            );
        }
        let seconds = at.as_second() - now.as_second();
        let minutes = ((seconds + 30) / 60).max(1);
        if minutes < 60 {
            return if self.prefs.ko {
                format!("{minutes}분 후")
            } else {
                format!("in {minutes} min")
            };
        }
        let time = at.to_zoned(self.zone.clone());
        let today = now.to_zoned(self.zone.clone()).date();
        if today
            .checked_add(jiff::Span::new().days(7))
            .is_ok_and(|date| time.date() >= date)
        {
            return time
                .strftime(self.text("%-m월 %-d일", "%b %-d"))
                .to_string();
        }
        if self.prefs.ko {
            let weekday = ["월", "화", "수", "목", "금", "토", "일"]
                [time.weekday().to_monday_zero_offset() as usize];
            format!("{weekday} {}", time.strftime("%H:%M"))
        } else {
            time.strftime("%a %-I:%M %p").to_string()
        }
    }

    // A stale measurement of this day may be shown with its age. A stale
    // calendar projection belongs to another day and cannot be called Today.
    fn notch_today(&self, provider: &Provider, now: Timestamp) -> Option<(i64, State)> {
        let local = provider.local_usage.as_ref()?;
        let today = self.zone.to_datetime(now).date();
        if !local.state.readable()
            || local.time_zone_identifier != self.zone.iana_name().unwrap_or("UTC")
            || self.zone.to_datetime(local.periods_as_of).date() != today
        {
            return None;
        }
        let tokens = local.totals.get(&Period::Today)?;
        let state = if local.stale {
            State::Stale
        } else {
            local.state
        };
        // As in Usage, an empty or incomplete scan is not evidence of zero.
        // The active Usage tab may belong to another provider, so use only
        // this service's accepted scan statistics.
        if tokens.total() == 0
            && (self
                .stats
                .get(&provider.id)
                .is_none_or(|s| s.events == 0 || s.unavailable > 0)
                || local.state == State::Partial
                || state == State::Stale && local.history_complete == Some(false)
                || local
                    .updated_at
                    .is_none_or(|at| self.zone.to_datetime(at).date() != today))
        {
            return None;
        }
        tokens.valid().then_some((tokens.total(), state))
    }

    pub(super) fn notch_card_and_state(
        &self,
        s: &Provider,
        head: Option<&Window>,
        now: Timestamp,
        state: &'static str,
    ) -> (Card, &'static str) {
        if self.paths.profile != Profile::Mac || !self.prefs.visible {
            return (Card::default(), state);
        }
        let p = &self.prefs;
        let service = &self.services[&s.id];
        let descriptor = contract::provider(&s.id);
        let paused = p.monitors.get(&s.id).is_some_and(|m| m.paused);
        // Account data and local collection are independently switchable.
        // A previously evaluated snapshot may still carry both readings.
        let show_limits = !paused && p.allows_limits(&s.id);
        let show_local = !paused && p.collects(&s.id);
        let billable = descriptor.is_some_and(|d| d.paid);
        let can_refresh = self.ring_refreshable(&s.id);
        let refreshing = (show_limits && service.busy())
            || (show_local && service.local_job.busy())
            || (!show_limits
                && !show_local
                && self.history_enabled(&s.id)
                && service.account_job.busy());
        let scope = self.notch_scope(&s.id).expect("installed service");
        let account = match s.id.as_str() {
            "ollama-local" => None,
            "codex" | "claude" => Some(Action::OpenAccounts(s.id.clone())),
            _ => Some(Action::SelectProvider(s.id.clone())),
        };
        let head = head.filter(|_| show_limits);
        let quantity = head.filter(|w| w.used_percent.is_none()).and_then(|w| {
            let n = if p.remaining {
                w.remaining_count.or(w.used_count)
            } else {
                w.used_count.or(w.remaining_count)
            };
            n.map(|n| quantity(n, w.unit.as_deref(), p, true))
                .or_else(|| w.display_value.as_deref().map(|v| self.display_amount(v)))
        });
        let reading = if show_local {
            self.notch_today(s, now)
        } else {
            None
        };
        // A local total must never substitute for a missing account
        // reading. This alternative is exclusive to device-only collection.
        let device_usage = show_local && !show_limits && local_source(&s.id).is_some();
        let device_tokens = match reading {
            Some((n, State::Ready)) if device_usage => Some(n),
            _ => None,
        };
        // Explain the dash independently of the account-limits preference.
        // Preserve active scans, dated readings and ChatGPT setup guidance.
        let state =
            if device_usage && reading.is_none() && !refreshing && !self.history_enabled(&s.id) {
                self.text("오늘 토큰 미확인", "Today’s tokens unavailable")
            } else {
                state
            };
        let stale = if show_limits {
            s.limits.state == State::Stale || !s.limits.state.readable()
        } else {
            device_tokens.is_none()
        };
        let today = reading.map(|(n, state)| {
            let value = count(n, p.compact);
            if state == State::Ready {
                value
            } else {
                format!("{value} · {}", self.status(state))
            }
        });
        let limits = s
            .limits
            .windows
            .iter()
            .filter(|w| show_limits && self.card_limit(s, w, head, "notch"))
            .map(|w| Limit {
                kind: self.limit_kind(&s.id, w, head),
                visibility: self.limit_visibility(w, stale),
                id: w.id.clone(),
                name: self.limit_name(&w.name).to_owned(),
                group: w.group.clone().filter(|g| !g.is_empty()),
                used_percent: w.used_percent,
                reading: self.reading(w, false),
                reset: self.reset(w, now),
                pace: self.limit_pace(s, w, now),
            })
            .collect();
        let guidance = if paused {
            None
        } else if billable {
            Some(self.failure(Failure::PaidConsent).into())
        } else if !show_limits {
            Some(
                self.text("계정 한도 조회 꺼짐", "Account limits off")
                    .into(),
            )
        } else {
            service.failure.map(|error| self.failure(error).to_owned())
        };
        let mut sessions = Vec::new();
        if show_local && matches!(s.id.as_str(), "codex" | "claude" | "opencode") {
            sessions = self.session_rows(now, Some(&s.id));
            if s.id == "codex" {
                sessions.extend(self.remote_sessions());
            }
        }
        let card = Card {
            scope,
            stale,
            partial: show_limits && s.limits.state == State::Partial,
            refreshing,
            refresh: can_refresh.then(|| Action::Command(format!("ring-refresh/{}/{scope}", s.id))),
            account,
            plan: s
                .plan
                .as_ref()
                .filter(|value| show_limits && !value.is_empty())
                .cloned(),
            measured: s
                .limits
                .updated_at
                .filter(|_| show_limits && (p.show_time || stale))
                .map(|time| self.time(Some(time))),
            guidance,
            quantity,
            device_tokens,
            today,
            limits,
            extra: if show_limits {
                self.extra_limits(s, "notch")
            } else {
                None
            },
            sessions,
        };
        (card, state)
    }

    pub(super) fn limit_pace(&self, s: &Provider, w: &Window, now: Timestamp) -> Option<String> {
        if !self.prefs.pace || s.limits.state != State::Ready {
            return None;
        }
        let used = w.used_percent?;
        let pace = pace(
            used,
            w.duration_minutes,
            w.resets_at.map(|t| t.as_millisecond()),
            now.as_millisecond(),
        )?;
        let points = pace.difference.round_ties_even();
        let direction = if points == 0. {
            self.text("균등 사용", "on pace")
        } else if points > 0. {
            self.text("빠름", "ahead")
        } else {
            self.text("느림", "behind")
        };
        Some(format!(
            "{:.0}% {} · {} {} · {:.0}%p {direction}",
            pace.elapsed,
            self.text("경과", "elapsed"),
            percent(used, false),
            self.text("사용", "used"),
            points.abs()
        ))
    }
}
