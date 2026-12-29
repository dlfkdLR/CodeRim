//! Optional cloud history, viewed only in memory. The desktop's explicit
//! provider configuration is the only source of client authorization.
use crate::{
    accounts::{Account, Probe},
    refresh::AccountHistory,
    settings::Monitor,
    vault::Vault,
};
use coderim_domain::periods::{Bounds, WeekStart};
use coderim_providers::{Failure, Request};
use jiff::{Timestamp, Zoned, civil::Date};
use reqwest::{Url, blocking::Client, redirect::Policy};
use serde::Deserialize;
use std::{collections::BTreeSet, io::Read, sync::atomic::Ordering, time::Duration};
const ENDPOINT: &str = "https://chatgpt.com/backend-api/wham/profiles/me";
const LIMIT: usize = 1_024 * 1_024;

#[derive(Deserialize)]
struct Metadata {
    generated_at: Timestamp,
    stats_as_of: Date,
    stats_error: (),
}
#[derive(Deserialize)]
struct Stats {
    lifetime_tokens: i64,
    daily_usage_buckets: Vec<Bucket>,
}
#[derive(Deserialize)]
struct Bucket {
    start_date: Date,
    tokens: i64,
}
#[derive(Deserialize)]
struct Reply {
    metadata: Metadata,
    stats: Stats,
}

pub fn decode(bytes: &[u8], now: &Zoned, week: WeekStart) -> Result<AccountHistory, Failure> {
    if bytes.len() > LIMIT {
        return Err(Failure::Invalid);
    }
    let reply: Reply = serde_json::from_slice(bytes).map_err(|_| Failure::Invalid)?;
    let Metadata {
        generated_at,
        stats_as_of,
        stats_error: (),
    } = reply.metadata;
    if reply.stats.lifetime_tokens < 0 {
        return Err(Failure::Invalid);
    }
    let mut history = AccountHistory {
        daily: Vec::new(),
        measured: generated_at,
        as_of: stats_as_of,
        today: 0,
        week: 0,
        month: 0,
        all: reply.stats.lifetime_tokens,
    };
    let mut seen = BTreeSet::new();
    for Bucket { start_date, tokens } in reply.stats.daily_usage_buckets {
        if tokens < 0 || start_date > stats_as_of || !seen.insert(start_date) {
            return Err(Failure::Invalid);
        }
        if start_date == stats_as_of {
            history.today = tokens;
        }
        history.daily.push((start_date, tokens));
    }
    history.reproject(now, week)?;
    Ok(history)
}

impl AccountHistory {
    /// Only server day totals remain in memory, for the duration of consent.
    /// Recompute both ranges before exposing either to the next view.
    pub fn reproject(&mut self, now: &Zoned, week: WeekStart) -> Result<(), Failure> {
        let bounds = Bounds::new(now, week).map_err(|_| Failure::Invalid)?;
        let date = |ms| {
            Timestamp::from_millisecond(ms)
                .map(|t| t.to_zoned(now.time_zone().clone()).date())
                .map_err(|_| Failure::Invalid)
        };
        let first_week = date(bounds.week)?;
        let first_month = date(bounds.month)?;
        let end = first_week
            .checked_add(jiff::Span::new().days(7))
            .map_err(|_| Failure::Invalid)?;
        let (mut week_sum, mut month_sum) = (0_i64, 0_i64);
        for &(start_date, tokens) in &self.daily {
            if (first_week..end).contains(&start_date) {
                week_sum = week_sum.checked_add(tokens).ok_or(Failure::Invalid)?;
            }
            if (first_month..=first_month.last_of_month()).contains(&start_date) {
                month_sum = month_sum.checked_add(tokens).ok_or(Failure::Invalid)?;
            }
        }
        self.week = week_sum;
        self.month = month_sum;
        Ok(())
    }
}
fn load(token: &str, account: &str) -> Result<Vec<u8>, Failure> {
    for header in [token, account] {
        if header.is_empty() || !header.bytes().all(|c| c.is_ascii_graphic()) {
            return Err(Failure::Invalid);
        }
    }
    let url = Url::parse(ENDPOINT).map_err(|_| Failure::Invalid)?;
    let response = Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(Policy::none())
        .https_only(true)
        .build()
        .map_err(|_| Failure::Unavailable)?
        .get(url.clone())
        .bearer_auth(token)
        .header("ChatGPT-Account-ID", account)
        .header("Accept", "application/json")
        .header("Cache-Control", "no-store")
        .send()
        .map_err(|_| Failure::Unavailable)?;
    if response.url() != &url || response.content_length().is_some_and(|n| n > LIMIT as u64) {
        return Err(Failure::Invalid);
    }
    match response.status().as_u16() {
        200 => {}
        401 => return Err(Failure::NeedsAuth),
        403 => return Err(Failure::AccessDenied),
        429 => return Err(Failure::RateLimited),
        _ => return Err(Failure::Unavailable),
    }
    let mut bytes = Vec::new();
    response
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Unavailable)?;
    Ok(bytes)
}

pub fn fetch(
    mut request: Request,
    monitor: &Monitor,
    vault: &dyn Vault,
    probe: Probe,
    now: &Zoned,
    week: WeekStart,
) -> Result<(AccountHistory, String), Failure> {
    let active = |r: &Request| !r.cancelled.load(Ordering::Acquire);
    if !monitor.account_history || request.id != "codex" || !active(&request) {
        return Err(Failure::Cancelled);
    }
    if !monitor.fields.contains("profile_token") || !monitor.fields.contains("profile_account") {
        return Err(Failure::NeedsAuth);
    }
    request.config = vault
        .config("codex", monitor)
        .map_err(|_| Failure::NeedsAuth)?;
    let expected = monitor
        .selected
        .as_ref()
        .map(|key| Account::load(vault, "codex", key))
        .transpose()?;
    if let Some(selected) = &expected {
        selected.link_request(vault, &mut request)?;
    }
    let identity = probe(&request)?;
    if monitor
        .profile_binding
        .as_ref()
        .is_some_and(|s| s != &identity.scope)
        || expected.as_ref().is_some_and(|s| s.scope != identity.scope)
    {
        return Err(Failure::NeedsAuth);
    }
    if !active(&request) {
        return Err(Failure::Cancelled);
    }
    let token = vault
        .load("codex", "profile_token")
        .map_err(|_| Failure::NeedsAuth)?;
    let id = vault
        .load("codex", "profile_account")
        .map_err(|_| Failure::NeedsAuth)?;
    let result = decode(&load(&token, &id)?, now, week)?;
    if !active(&request) {
        return Err(Failure::Cancelled);
    }
    if probe(&request)?.scope != identity.scope {
        return Err(Failure::NeedsAuth);
    }
    Ok((result, identity.scope))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn cloud_history_keeps_server_day_and_rejects_non_unique_buckets() {
        let now = "2026-01-15T00:30[Asia/Seoul]".parse().unwrap();
        let mut input = json!({"metadata":{"stats_as_of":"2026-01-14","generated_at":"2026-01-14T13:12:03Z","stats_error":null},
            "stats":{"lifetime_tokens":850,"daily_usage_buckets":[
              {"start_date":"2025-12-31","tokens":500},{"start_date":"2026-01-11","tokens":150},
              {"start_date":"2026-01-12","tokens":50},{"start_date":"2026-01-14","tokens":20}]}});
        let read =
            |input: &serde_json::Value, week| decode(input.to_string().as_bytes(), &now, week);
        let result = read(&input, WeekStart::Monday).unwrap();
        assert_eq!(
            (result.today, result.week, result.month, result.all),
            (20, 70, 220, 850)
        );
        assert_eq!(read(&input, WeekStart::Sunday).unwrap().week, 220);
        let mut retained = result;
        retained.reproject(&now, WeekStart::Sunday).unwrap();
        assert_eq!((retained.week, retained.month), (220, 220));
        let next = "2026-02-01T01:30[Asia/Seoul]".parse().unwrap();
        retained.reproject(&next, WeekStart::Sunday).unwrap();
        assert_eq!(
            (retained.today, retained.week, retained.month, retained.all),
            (20, 0, 0, 850)
        );
        input["stats"]["daily_usage_buckets"][0]["start_date"] = json!("2026-01-14");
        assert_eq!(read(&input, WeekStart::Sunday), Err(Failure::Invalid));
        input["stats"]["daily_usage_buckets"][0]["start_date"] = json!("2026-01-16");
        assert!(read(&input, WeekStart::Sunday).is_err());
        input["stats"]["daily_usage_buckets"] = json!([]);
        input["metadata"]
            .as_object_mut()
            .unwrap()
            .remove("stats_error");
        assert!(read(&input, WeekStart::Sunday).is_err());
    }
}
