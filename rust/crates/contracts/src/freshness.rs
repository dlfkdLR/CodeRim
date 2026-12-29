//! Age measurement timestamps independently of publication. Re-exporting
//! a snapshot must not refresh a provider reading or a failed local scan.

use crate::{Limits, Profile, Snapshot, State};
use jiff::{Timestamp, tz::TimeZone};

fn age(now: Timestamp, measured: Timestamp) -> f64 {
    (now.as_nanosecond() - measured.as_nanosecond()) as f64 / 1e9
}

fn expired(now: Timestamp, measured: Option<Timestamp>, threshold: f64) -> bool {
    measured.is_none_or(|value| !(-60.0..=threshold).contains(&age(now, value)))
}

impl Limits {
    /// Use the same clock for the visible snapshot and outstanding alert actions.
    pub fn expired(&self, id: &str, profile: Profile, now: Timestamp) -> bool {
        let elapsed = || {
            self.windows
                .iter()
                .any(|w| w.resets_at.is_some_and(|at| at <= now))
        };
        match profile {
            Profile::Mac => {
                let check_time = self.state != State::Partial || self.updated_at.is_some();
                (check_time && expired(now, self.updated_at, self.stale_after_seconds)) || elapsed()
            }
            Profile::Windows => {
                let Some(at) = self.updated_at else {
                    return true;
                };
                let seconds = age(now, at);
                match id {
                    // Windows deliberately does not age Codex at a reset.
                    "codex" => !(-60.0..300.0).contains(&seconds),
                    "claude" => !(-300.0..=900.0).contains(&seconds) || elapsed(),
                    _ => !(-60.0..=300.0).contains(&seconds) || elapsed(),
                }
            }
        }
    }
}

impl Snapshot {
    /// Evaluate an unmodified projection against an explicit clock and zone.
    /// Every watch tick starts with a fresh read of the published data.
    pub fn evaluated(self, profile: Profile, now: Timestamp, zone: &TimeZone) -> Self {
        let id = zone.iana_name().unwrap_or("UTC");
        self.evaluated_in_zone(profile, now, zone, id)
    }

    /// A native client may supply its OS's local zone identifier separately
    /// from the IANA calendar rules (notably Windows TimeZoneInfo.Local.Id).
    pub fn evaluated_in_zone(
        mut self,
        profile: Profile,
        now: Timestamp,
        zone: &TimeZone,
        id: &str,
    ) -> Self {
        let day = zone.to_datetime(now).date();
        let calendar_changed = |at: Timestamp, supplied: &str| {
            zone.to_datetime(at).date() != day
                || (supplied != id && zone.iana_name() != Some(supplied))
        };
        for row in &mut self.providers {
            if let Some(local) = &mut row.local_usage
                && local.state.readable()
            {
                let obsolete =
                    match profile {
                        Profile::Mac => expired(now, local.updated_at, 300.0),
                        Profile::Windows => {
                            local.stale || expired(now, Some(local.periods_as_of), 300.0)
                        }
                    } || calendar_changed(local.periods_as_of, &local.time_zone_identifier);
                if obsolete {
                    if profile == Profile::Windows {
                        local.stale = true;
                    }
                    if profile != Profile::Windows || local.state != State::Partial {
                        local.state = State::Stale;
                    }
                }
            }
            if let Some(history) = &mut row.history
                && history.state.readable()
                && (expired(now, Some(history.updated_at), 600.0)
                    || calendar_changed(history.updated_at, &history.time_zone_identifier))
            {
                history.state = State::Stale;
            }
            if row.limits.state.readable() && row.limits.expired(&row.id, profile, now) {
                row.limits.state = State::Stale;
            }
        }
        self
    }
}
