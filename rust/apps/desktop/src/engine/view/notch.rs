//! Construct the notch card from the same evaluated snapshot used by the
//! settings and CLI paths. This must not read profiles, files or the network.
use super::*;
use coderim_presentation::notch::{Card, Limit, percent};
use std::hash::{DefaultHasher, Hash, Hasher};

impl App {
    pub(in crate::engine) fn notch_scope(&self, id: &str) -> Option<u64> {
        let service = self.services.get(id)?;
        let mut scope = DefaultHasher::new();
        id.hash(&mut scope);
        self.prefs.privacy.hash(&mut scope);
        // An account or privacy change followed by an immediate reversal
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
            && p.visible
            && p.ordered.iter().any(|key| key == id)
            && !p.monitors.get(id).is_some_and(|m| m.paused)
            && contract::provider(id).is_some_and(|d| !d.paid)
            && (p.allows_limits(id) || local_source(id).is_some() && p.collects(id))
    }

    /// A previously valid click can sit in the queue while the selected
    /// monitor, privacy mode or account changes. Check again before any I/O.
    pub(in crate::engine) fn refresh_ring(&mut self, arg: &str) {
        let Some((id, scope)) = arg.split_once('/') else {
            return;
        };
        let Ok(scope) = scope.parse::<u64>() else {
            return;
        };
        if self.notch_scope(id) == Some(scope)
            && self.ring_refreshable(id)
            && self
                .services
                .get(id)
                .is_some_and(|s| !s.busy() && !s.local_job.busy())
        {
            self.refresh(id, Reason::User);
        }
    }

    pub(super) fn automatic_reset(&self, at: Timestamp, now: Timestamp) -> String {
        let seconds = at.as_second() - now.as_second();
        if seconds <= 0 {
            // The visible caption and the accessibility label supply the subject.
            return self.text("진행 중…", "in progress…").into();
        }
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

    pub(super) fn notch_card(&self, s: &Provider, head: Option<&Window>, now: Timestamp) -> Card {
        if self.paths.profile != Profile::Mac || !self.prefs.visible {
            return Card::default();
        }
        let p = &self.prefs;
        let service = &self.services[&s.id];
        let descriptor = contract::provider(&s.id);
        let paused = p.monitors.get(&s.id).is_some_and(|m| m.paused);
        let billable = descriptor.is_some_and(|d| d.paid);
        let can_refresh = self.ring_refreshable(&s.id);
        let refreshing = service.busy() || service.local_job.busy();
        let stale = s.limits.state == State::Stale || !s.limits.state.readable();
        let scope = self.notch_scope(&s.id).expect("installed service");
        let account = match s.id.as_str() {
            _ if p.privacy => None,
            "ollama-local" => None,
            "codex" | "claude" => Some(Action::OpenAccounts(s.id.clone())),
            _ => Some(Action::SelectProvider(s.id.clone())),
        };
        let quantity = head.filter(|w| w.used_percent.is_none()).and_then(|w| {
            let n = if p.remaining {
                w.remaining_count.or(w.used_count)
            } else {
                w.used_count.or(w.remaining_count)
            };
            n.map(|n| quantity(n, w.unit.as_deref(), p, true))
                .or_else(|| {
                    w.display_value
                        .as_deref()
                        .filter(|_| !p.privacy)
                        .map(|v| self.display_amount(v))
                })
        });
        let today = s.local_usage.as_ref().and_then(|local| {
            local
                .totals
                .get(&Period::Today)
                .filter(|_| local.state.readable())
                .map(|t| {
                    let value = count(t.total(), p.compact);
                    if local.stale || local.state != State::Ready {
                        format!(
                            "{value} · {}",
                            self.status(if local.stale {
                                State::Stale
                            } else {
                                local.state
                            })
                        )
                    } else {
                        value
                    }
                })
        });
        let limits = s
            .limits
            .windows
            .iter()
            .enumerate()
            .filter(|(_, w)| self.card_limit(s, w, head, "notch"))
            .map(|(i, w)| Limit {
                kind: self.limit_kind(&s.id, w, head),
                visibility: self.limit_visibility(w, stale),
                id: if p.privacy {
                    format!("limit-{i}")
                } else {
                    w.id.clone()
                },
                name: if p.privacy {
                    self.limit_title(i, w)
                } else {
                    self.limit_name(&w.name).to_owned()
                },
                group: w.group.clone().filter(|g| !p.privacy && !g.is_empty()),
                used_percent: w.used_percent,
                reading: self.reading(w, false),
                reset: self.reset(w, now),
                pace: self.limit_pace(s, w, now),
            })
            .collect();
        let guidance = if paused {
            Some(self.text("모니터링 일시 중지", "Monitoring paused").into())
        } else if billable {
            Some(self.failure(Failure::PaidConsent).into())
        } else if !p.allows_limits(&s.id) {
            Some(
                self.text("계정 한도 조회 꺼짐", "Account limits are off")
                    .into(),
            )
        } else {
            service.failure.map(|error| self.failure(error).to_owned())
        };
        let mut sessions = Vec::new();
        if !paused && matches!(s.id.as_str(), "codex" | "claude" | "opencode") {
            sessions = self.session_rows(now, Some(&s.id));
            if s.id == "codex" && !p.privacy {
                sessions.extend(self.remote_sessions());
            }
        }
        Card {
            scope,
            stale,
            refreshing,
            refresh: can_refresh.then(|| Action::Command(format!("ring-refresh/{}/{scope}", s.id))),
            account,
            plan: s
                .plan
                .clone()
                .filter(|value| !p.privacy && !value.is_empty()),
            measured: s
                .limits
                .updated_at
                .filter(|_| p.show_time || stale)
                .map(|time| self.time(Some(time))),
            guidance,
            quantity,
            today,
            limits,
            extra: self.extra_limits(s, "notch"),
            sessions,
        }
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
