use crate::{CostUsage, Error, History, Limits, Profile, Snapshot, State, catalog, provider};
use std::collections::HashSet;

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn valid_state(state: State, profile: Profile) -> bool {
    match profile {
        Profile::Mac => state != State::Error,
        Profile::Windows => state != State::AccessDenied,
    }
}

fn valid_history(history: &History) -> bool {
    valid_state(history.state, Profile::Mac)
        && history.total_tokens >= 0
        && history.days.len() <= 366
        && history
            .days
            .windows(2)
            .all(|days| days[0].date < days[1].date)
        && history.estimated_cost_usd.is_none_or(nonnegative)
        && history
            .days
            .iter()
            .all(|day| day.tokens >= 0 && day.estimated_cost_usd.is_none_or(nonnegative))
}

fn valid_cost_usage(usage: &CostUsage) -> bool {
    let amount = |value: f64| value.is_finite() && (usage.allow_credits || value >= 0.0);
    !usage.currency.trim().is_empty()
        && usage.currency.len() <= 16
        && !usage.history_label.trim().is_empty()
        && usage.history_label.chars().count() <= 256
        && (1..=366).contains(&usage.history_days)
        && usage.entries.len() <= 10_000
        && usage.entries.iter().all(|entry| {
            entry
                .model
                .as_ref()
                .is_none_or(|s| s.chars().count() <= 1024)
                && [
                    entry.input_tokens,
                    entry.output_tokens,
                    entry.reasoning_tokens,
                    entry.requests,
                ]
                .iter()
                .flatten()
                .all(|n| *n >= 0)
                && entry.cost.is_none_or(amount)
                && entry.estimated_cost.is_none_or(amount)
                && (usage.allow_credits
                    || entry
                        .estimated_cost
                        .zip(entry.cost)
                        .is_none_or(|(v, c)| v <= c))
        })
}

pub(crate) fn valid_limits(limits: &Limits, profile: Profile) -> bool {
    if !valid_state(limits.state, profile) {
        return false;
    }
    match profile {
        Profile::Mac if !(1.0..=3600.0).contains(&limits.stale_after_seconds) => return false,
        Profile::Windows
            if limits.windows.len() > 512
                || !limits.cost_usage.as_ref().is_none_or(valid_cost_usage) =>
        {
            return false;
        }
        _ => {}
    }
    let mut seen = HashSet::new();
    limits.windows.iter().all(|window| {
        window.used_percent.is_none_or(nonnegative)
            && window.used_count.is_none_or(|n| n >= 0)
            && window.remaining_count.is_none_or(|n| n >= 0)
            && (profile == Profile::Mac
                || (!window.id.trim().is_empty()
                    && seen.insert(&window.id)
                    && !window.name.trim().is_empty()
                    && (0..=i64::from(i32::MAX)).contains(&window.duration_minutes)
                    && window.account_limit_name.as_ref().is_none_or(|name| {
                        !name.trim().is_empty()
                            && name.len() <= 256
                            && !name.chars().any(char::is_control)
                    })))
    })
}

impl Snapshot {
    /// Validate on both read and write. Reject the whole candidate before
    /// publication rather than overwriting a usable previous snapshot.
    pub fn validate(&self, profile: Profile) -> Result<(), Error> {
        if profile == Profile::Windows && self.providers.len() > catalog().len() {
            return Err(Error::Invalid);
        }
        let mut ids = HashSet::new();
        for row in &self.providers {
            let known = profile == Profile::Mac
                || (provider(&row.id).is_some() && !row.name.trim().is_empty());
            if !known || !ids.insert(&row.id) || !valid_limits(&row.limits, profile) {
                return Err(Error::Invalid);
            }
            if let Some(local) = &row.local_usage
                && (!valid_state(local.state, profile) || local.totals.values().any(|t| !t.valid()))
            {
                return Err(Error::Invalid);
            }
            if profile == Profile::Mac && !row.history.as_ref().is_none_or(valid_history) {
                return Err(Error::Invalid);
            }
        }
        Ok(())
    }
}
