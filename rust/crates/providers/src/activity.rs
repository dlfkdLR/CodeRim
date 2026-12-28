//! Monetary ledgers with provider-specific windows and paging. Optional
//! analytics can be absent while the primary account reading remains valid.
use crate::{
    Failure,
    http::{Client, identifier, key},
    value::*,
};
use coderim_contracts::{CostEntry, CostUsage, Window};
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    match c.id() {
        "openai" => openai(c).await,
        "openrouter" => openrouter(c).await,
        "poe" => poe::read(c).await,
        "xai" => xai(c).await,
        _ => Err(Failure::Unsupported),
    }
}

fn ledger(last: Date, days: i64, entries: Vec<CostEntry>) -> CostUsage {
    CostUsage {
        currency: "USD".into(),
        history_days: days,
        history_label: format!("Last {days} days (UTC)"),
        window_end: Some(last),
        entries,
        allow_credits: true,
    }
}

fn add_count(rows: &mut Rows, key: &str, label: &str, total: i64, unit: &str) {
    rows.add(Window {
        id: key.into(),
        name: label.into(),
        used_count: Some(total),
        unit: Some(unit.into()),
        ..Default::default()
    });
}

fn optional_count(v: &Value) -> Result<i64, Failure> {
    if v.is_null() {
        Ok(0)
    } else {
        count(v).ok_or(Failure::Invalid)
    }
}

async fn openai(c: &Client<'_>) -> Result<Rows, Failure> {
    if let Some(token) = c.setting("admin_key") {
        match organization(c, key(token)?).await {
            Ok(rows) => return Ok(rows),
            Err(Failure::AccessDenied | Failure::NeedsAuth)
                if c.setting("api_key").is_some() && c.setting("project_id").is_none() => {}
            Err(reason) => return Err(reason),
        }
    }
    let root = c
        .json(
            c.get("https://api.openai.com/v1/dashboard/billing/credit_grants")
                .bearer_auth(c.required("api_key")?),
        )
        .await?;
    let available = decimal(&root["total_available"]).ok_or(Failure::Invalid)?;
    let used = decimal(&root["total_used"]).ok_or(Failure::Invalid)?;
    let granted = decimal(&root["total_granted"]).ok_or(Failure::Invalid)?;
    let expires = list(&root["grants"]["data"])
        .iter()
        .filter_map(|r| date(&r["expires_at"]))
        .filter(|t| *t > c.now)
        .min();
    let mut rows = Rows::default();
    rows.add(Window {
        id: "balance".into(),
        name: "Available credits".into(),
        used_percent: ratio(Some(used), Some(granted)),
        unit: Some("USD".into()),
        display_value: Some(amount(available, "USD")),
        resets_at: expires,
        ..Default::default()
    });
    rows.amount("used", "Used", Some(used), "USD");
    rows.amount("granted", "Granted", Some(granted), "USD");
    Ok(rows)
}

async fn organization(c: &Client<'_>, token: &str) -> Result<Rows, Failure> {
    let today = c.now.to_zoned(TimeZone::UTC).date();
    let days = c
        .setting("history_days")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(30)
        .clamp(1, 365);
    let end = today
        .tomorrow()
        .map_err(|_| Failure::Invalid)?
        .to_zoned(TimeZone::UTC)
        .map_err(|_| Failure::Invalid)?
        .timestamp()
        .as_second();
    let project = c.setting("project_id").map(identifier).transpose()?;
    let mut spend = 0.;
    let mut requests = 0_i64;
    let mut tokens = 0_i64;
    let mut cached = 0_i64;
    let mut entries = Vec::new();
    for (path, group) in [("costs", "line_item"), ("usage/completions", "model")] {
        let url = format!("https://api.openai.com/v1/organization/{path}");
        let mut start = end - days * 86400;
        while start < end {
            let limit = ((end - start) / 86400).min(31);
            let until = start + limit * 86400;
            let mut cursor = None::<String>;
            let mut seen = BTreeSet::new();
            loop {
                let mut req = c.get(&url).bearer_auth(token).query(&[
                    ("start_time", start.to_string()),
                    ("end_time", until.to_string()),
                    ("bucket_width", "1d".into()),
                    ("limit", limit.to_string()),
                    ("group_by", group.into()),
                ]);
                if let Some(project) = project {
                    req = req.query(&[("project_ids", project)]);
                }
                if let Some(page) = &cursor {
                    req = req.query(&[("page", page)]);
                }
                let root = c.json(req).await?;
                let buckets = root["data"].as_array().ok_or(Failure::Invalid)?;
                for bucket in buckets {
                    let at = integer(&bucket["start_time"]).ok_or(Failure::Invalid)?;
                    let stop = integer(&bucket["end_time"]).ok_or(Failure::Invalid)?;
                    if !(start..until).contains(&at) || stop <= at || stop > until {
                        return Err(Failure::Invalid);
                    }
                    let day = Timestamp::from_second(at)
                        .map_err(|_| Failure::Invalid)?
                        .to_zoned(TimeZone::UTC)
                        .date();
                    for item in bucket["results"].as_array().ok_or(Failure::Invalid)? {
                        let mut entry = CostEntry {
                            date: day,
                            ..Default::default()
                        };
                        if path == "costs" {
                            if text(&item["amount"]["currency"])
                                .is_some_and(|s| !s.eq_ignore_ascii_case("USD"))
                            {
                                return Err(Failure::Invalid);
                            }
                            let value = number(&item["amount"]["value"]).ok_or(Failure::Invalid)?;
                            spend += value;
                            entry.cost = Some(value);
                        } else {
                            let input = optional_count(&item["input_tokens"])?
                                + optional_count(&item["input_audio_tokens"])?;
                            let output = optional_count(&item["output_tokens"])?
                                + optional_count(&item["output_audio_tokens"])?;
                            let n = optional_count(&item["num_model_requests"])?;
                            tokens = tokens.checked_add(input + output).ok_or(Failure::Invalid)?;
                            cached = cached
                                .checked_add(optional_count(&item["input_cached_tokens"])?)
                                .ok_or(Failure::Invalid)?;
                            requests = requests.checked_add(n).ok_or(Failure::Invalid)?;
                            entry.input_tokens = Some(input);
                            entry.output_tokens = Some(output);
                            entry.requests = Some(n);
                            entry.model = text(&item["model"]).map(str::to_owned);
                        }
                        if entries.len() >= 10_000 {
                            return Err(Failure::Invalid);
                        }
                        entries.push(entry);
                    }
                }
                if !root["has_more"].as_bool().ok_or(Failure::Invalid)? {
                    break;
                }
                let page = text(&root["next_page"]).ok_or(Failure::Invalid)?;
                if seen.len() >= 99 || !seen.insert(page.to_owned()) {
                    return Err(Failure::Invalid);
                }
                cursor = Some(page.to_owned());
            }
            start = until;
        }
    }
    if entries.is_empty() {
        return Err(Failure::Unavailable);
    }
    let mut rows = Rows {
        cost_usage: Some(ledger(today, days, entries)),
        ..Default::default()
    };
    rows.amount("spend", &format!("Last {days} days"), Some(spend), "USD");
    add_count(&mut rows, "requests", "Requests", requests, "requests");
    add_count(&mut rows, "tokens", "Tokens", tokens, "tokens");
    add_count(&mut rows, "cached", "Cached input", cached, "tokens");
    Ok(rows)
}

async fn openrouter(c: &Client<'_>) -> Result<Rows, Failure> {
    let token = c.required("api_key")?;
    let base = c.https_base("https://openrouter.ai/api/v1")?;
    let request = |path: &str| {
        c.get(format!("{base}/{path}"))
            .bearer_auth(token)
            .header("X-Title", "CodeRim")
    };
    let mut rows = Rows::default();
    let credits = match c.json(request("credits")).await {
        Ok(root) => {
            positive(&root["data"]["total_credits"]).zip(positive(&root["data"]["total_usage"]))
        }
        Err(Failure::Invalid | Failure::Unavailable | Failure::AccessDenied) => None,
        Err(reason) => return Err(reason),
    };
    let root = match c.json(request("key")).await {
        Ok(root) => root,
        Err(Failure::Unavailable | Failure::Invalid | Failure::AccessDenied)
            if credits.is_some() =>
        {
            Value::Null
        }
        Err(reason) => return Err(reason),
    };
    let info = &root["data"];
    let limit = positive(&info["limit"]).filter(|v| *v > 0.);
    let usage = positive(&info["usage"]);
    let left = decimal(&info["limit_remaining"]);
    let (label, period) = match text(&info["limit_reset"]) {
        Some("daily") => ("Daily key spending", Some("usage_daily")),
        Some("weekly") => ("Weekly key spending", Some("usage_weekly")),
        Some("monthly") => ("Monthly key spending", Some("usage_monthly")),
        _ => ("Key spending", None),
    };
    let consumed = limit
        .zip(left)
        .map(|(cap, n)| cap - n.clamp(0., cap))
        .or_else(|| period.and_then(|field| positive(&info[field])))
        .or_else(|| period.is_none().then_some(usage).flatten());
    // The headline amount and the ring must use the same window. The API's
    // lifetime usage may be far larger than a daily or weekly cap.
    rows.add(Window {
        id: "spend".into(),
        name: if period.is_none() && limit.is_none() {
            "Lifetime key spending"
        } else {
            label
        }
        .into(),
        used_percent: ratio(consumed, limit),
        unit: Some("USD".into()),
        display_value: match (consumed, limit) {
            (Some(n), Some(cap)) => Some(format!("{n:.2} / {cap:.2} USD")),
            (Some(n), None) => Some(amount(n, "USD")),
            _ => None,
        },
        ..Default::default()
    });
    if let Some(cap) = limit {
        let remaining = consumed.map(|n| (cap - n).max(0.));
        rows.amount("key-left", "Key remaining", remaining, "USD");
        if consumed.is_none() {
            rows.amount("key-limit", "Key limit", Some(cap), "USD");
            rows.partial = true;
        }
    }
    if limit.is_some() || period.is_some() {
        rows.amount("lifetime", "Lifetime key spending", usage, "USD");
    }
    for (field, name) in [
        ("usage_daily", "Today"),
        ("usage_weekly", "This week"),
        ("usage_monthly", "This month"),
    ] {
        if period != Some(field) || positive(&info[field]) != consumed {
            rows.amount(field, name, positive(&info[field]), "USD");
        }
    }
    rows.partial |= credits.is_none() || rows.windows.is_empty();
    let rate = &info["rate_limit"];
    if let (Some(n), Some(interval)) = (
        count(&rate["requests"]),
        text(&rate["interval"]).filter(|s| s.len() <= 32),
    ) {
        rows.add(Window {
            id: "rate".into(),
            name: "Key rate limit".into(),
            unit: Some("requests".into()),
            display_value: Some(format!("{n} requests / {interval}")),
            ..Window::default()
        });
    }
    if let Some((total, spent)) = credits {
        rows.amount(
            "account-credits",
            "Account credits purchased",
            Some(total),
            "USD",
        );
        rows.amount("account-usage", "Account usage", Some(spent), "USD");
        rows.amount(
            "balance",
            "Remaining balance",
            Some((total - spent).max(0.)),
            "USD",
        );
    }
    if let Some(management) = c.setting("management_key") {
        match openrouter_activity(c, key(management)?).await {
            Ok(ledger) => {
                let aggregate = |get: fn(&CostEntry) -> Option<i64>| {
                    ledger
                        .entries
                        .iter()
                        .try_fold(0_i64, |sum, e| sum.checked_add(get(e)?))
                };
                if let Some(tokens) = aggregate(|e| e.input_tokens?.checked_add(e.output_tokens?)) {
                    add_count(
                        &mut rows,
                        "activity-tokens",
                        "Tokens · 30 full UTC days",
                        tokens,
                        "tokens",
                    );
                } else {
                    rows.partial = true;
                }
                if let Some(requests) = aggregate(|e| e.requests) {
                    add_count(
                        &mut rows,
                        "activity-requests",
                        "Requests · 30 full UTC days",
                        requests,
                        "requests",
                    );
                } else {
                    rows.partial = true;
                }
                let total = ledger.entries.iter().filter_map(|e| e.cost).sum::<f64>();
                let estimate = ledger
                    .entries
                    .iter()
                    .any(|e| e.estimated_cost.is_some_and(|n| n > 0.));
                let title = if estimate {
                    "Activity · 30 full days incl. estimates"
                } else {
                    "Activity · 30 full days"
                };
                rows.amount("activity", title, Some(total), "USD");
                rows.cost_usage = Some(ledger);
            }
            Err(Failure::Cancelled) => return Err(Failure::Cancelled),
            Err(_) => rows.partial = true,
        }
    }
    Ok(rows)
}

async fn openrouter_activity(c: &Client<'_>, token: &str) -> Result<CostUsage, Failure> {
    let end = c
        .now
        .to_zoned(TimeZone::UTC)
        .date()
        .yesterday()
        .map_err(|_| Failure::Invalid)?;
    let cutoff = end.checked_sub(29.days()).map_err(|_| Failure::Invalid)?;
    let mut unique = BTreeSet::new();
    let mut entries = Vec::new();
    for latest in [false, true] {
        let mut req = c
            .get("https://openrouter.ai/api/v1/activity")
            .bearer_auth(token);
        if latest {
            req = req.query(&[("date", end.to_string())]);
        }
        let body = c.json(req).await?;
        for item in body["data"].as_array().ok_or(Failure::Invalid)? {
            let raw = text(&item["date"]).ok_or(Failure::Invalid)?;
            let date = raw
                .get(..10)
                .ok_or(Failure::Invalid)?
                .parse::<Date>()
                .map_err(|_| Failure::Invalid)?;
            if date > end {
                return Err(Failure::Invalid);
            }
            if date < cutoff {
                continue;
            }
            let model = text(&item["model_permaslug"]).or_else(|| text(&item["model"]));
            if model.is_some_and(|s| s.len() > 64) {
                return Err(Failure::Invalid);
            }
            let input = count(&item["prompt_tokens"]).ok_or(Failure::Invalid)?;
            let output = count(&item["completion_tokens"]).ok_or(Failure::Invalid)?;
            let calls = count(&item["requests"]).ok_or(Failure::Invalid)?;
            let metered = positive(&item["usage"]).ok_or(Failure::Invalid)?;
            let byok = positive(&item["byok_usage_inference"]).unwrap_or_default();
            let key = (
                date,
                model.map(str::to_owned),
                input,
                output,
                calls,
                metered.to_bits(),
                byok.to_bits(),
                count(&item["reasoning_tokens"]),
            );
            if !unique.insert(key) {
                continue;
            }
            if entries.len() >= 10_000 {
                return Err(Failure::Invalid);
            }
            entries.push(CostEntry {
                date,
                model: model.map(str::to_owned),
                input_tokens: Some(input),
                output_tokens: Some(output),
                reasoning_tokens: count(&item["reasoning_tokens"]),
                requests: Some(calls),
                cost: Some(metered + byok),
                estimated_cost: Some(byok),
            });
        }
    }
    let mut usage = ledger(end, 30, entries);
    usage.allow_credits = false;
    Ok(usage)
}

async fn xai(c: &Client<'_>) -> Result<Rows, Failure> {
    let token = c.credential()?;
    let team = identifier(c.required("team_id")?)?;
    let root = format!("https://management-api.x.ai/v1/billing/teams/{team}");
    let balance = c
        .json(c.get(format!("{root}/prepaid/balance")).bearer_auth(token))
        .await?;
    let raw = text(&balance["total"]["val"]).ok_or(Failure::Invalid)?;
    if !raw
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b'-' || b == b'.')
    {
        return Err(Failure::Invalid);
    }
    let balance = -decimal(&balance["total"]["val"]).ok_or(Failure::Invalid)? / 100.;
    let mut rows = Rows::default();
    rows.amount("balance", "Prepaid balance", Some(balance), "USD");
    let now = c.now.to_zoned(TimeZone::UTC);
    let since = now
        .date()
        .checked_sub(29.days())
        .map_err(|_| Failure::Invalid)?;
    let body = json!({"analyticsRequest":{
        "timeRange":{"startTime":format!("{since} 00:00:00"),"endTime":now.strftime("%Y-%m-%d %H:%M:%S").to_string(),"timezone":"Etc/GMT"},
        "timeUnit":"TIME_UNIT_DAY","values":[{"name":"usd","aggregation":"AGGREGATION_SUM"}],"groupBy":[],"filters":[]
    }});
    let usage = c
        .json(
            c.post(format!("{root}/usage"))
                .bearer_auth(token)
                .json(&body),
        )
        .await;
    let usage = match usage {
        Ok(v) => v,
        Err(Failure::Cancelled) => return Err(Failure::Cancelled),
        Err(_) => {
            rows.partial = true;
            return Ok(rows);
        }
    };
    let Some(history) = usage["timeSeries"].as_array() else {
        rows.partial = true;
        return Ok(rows);
    };
    let mut daily = BTreeMap::new();
    rows.partial = usage["limitReached"] == true;
    for series in history {
        let Some(points) = series["dataPoints"].as_array() else {
            rows.partial = true;
            continue;
        };
        for point in points {
            let Some((at, cost)) = date(&point["timestamp"]).zip(positive(&point["values"][0]))
            else {
                rows.partial = true;
                continue;
            };
            let day = at.to_zoned(TimeZone::UTC).date();
            if (since..=now.date()).contains(&day) {
                *daily.entry(day).or_insert(0.) += cost;
            }
        }
    }
    if !daily.is_empty() {
        rows.amount("spend", "Last 30 days", Some(daily.values().sum()), "USD");
        rows.cost_usage = Some(ledger(
            now.date(),
            30,
            daily
                .into_iter()
                .map(|(date, cost)| CostEntry {
                    date,
                    cost: Some(cost),
                    ..Default::default()
                })
                .collect(),
        ));
    }
    Ok(rows)
}

mod poe;
