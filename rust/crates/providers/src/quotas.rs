//! Native ports of the bundled quota readers. An amount without a known
//! ceiling stays an amount. It must not turn into 0% or 100% of a quota.
use crate::{
    Failure,
    http::{Client, base_url, identifier},
    value::*,
};
use coderim_contracts::Window;
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use serde_json::Value;

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let token = c.credential()?;
    let req = |url: &str| c.get(url).bearer_auth(token);
    match c.id() {
        "clinepass" => {
            let root = c
                .json(req(
                    "https://api.cline.bot/api/v1/users/me/plan/usage-limits",
                ))
                .await?;
            if root["success"] != true {
                return Err(Failure::Invalid);
            }
            let limits = root["data"]["limits"].as_array().ok_or(Failure::Invalid)?;
            let mut rows = Rows::default();
            for (kind, label, minutes) in [
                ("five_hour", "5 hours", 300),
                ("weekly", "Weekly", 10080),
                ("monthly", "Monthly", 43200),
            ] {
                // The last reported value wins, but every matching row must
                // be valid. A bad earlier duplicate also invalidates the reply.
                let mut last = None;
                for item in limits.iter().filter(|item| item["type"] == kind) {
                    let used = number(&item["percentUsed"])
                        .ok_or(Failure::Invalid)?
                        .clamp(0., 100.);
                    let reset = match &item["resetsAt"] {
                        Value::Null => None,
                        t if t.is_string() => Some(date(t).ok_or(Failure::Invalid)?),
                        _ => return Err(Failure::Invalid),
                    };
                    last = Some((used, reset));
                }
                if let Some((used, reset)) = last {
                    rows.percent(kind, label, Some(used), reset, minutes);
                }
            }
            Ok(rows)
        }
        "crof" => {
            let root = c.json(req("https://crof.ai/usage_api/")).await?;
            let credits = number(&root["credits"]).ok_or(Failure::Invalid)?.max(0.);
            let mut rows = Rows::default();
            if let Some((cap, left)) =
                number(&root["requests_plan"]).zip(number(&root["usable_requests"]))
            {
                let percent = if cap > 0. {
                    Some(100. - (left.clamp(0., cap) / cap * 100.).floor())
                } else {
                    None
                };
                let zone = TimeZone::get("America/Chicago").map_err(|_| Failure::Invalid)?;
                let next = c
                    .now
                    .to_zoned(zone.clone())
                    .date()
                    .tomorrow()
                    .ok()
                    .and_then(|d| d.to_zoned(zone).ok())
                    .map(|v| v.timestamp());
                rows.add(Window {
                    id: "requests".into(),
                    name: "Daily requests".into(),
                    used_percent: percent,
                    remaining_count: count(&root["usable_requests"]),
                    duration_minutes: 1440,
                    resets_at: next,
                    unit: Some("requests".into()),
                    display_value: Some(format!("{} requests left", left.max(0.))),
                    ..Default::default()
                });
            }
            rows.amount(
                "credits",
                "Credit balance",
                Some((credits * 100.).floor() / 100.),
                "USD",
            );
            Ok(rows)
        }
        "venice" => {
            let root = c
                .json(req("https://api.venice.ai/api/v1/billing/balance"))
                .await?;
            let can_consume = root["canConsume"].as_bool().ok_or(Failure::Invalid)?;
            let balances = &root["balances"];
            let left = decimal(&balances["diem"]);
            let usd = decimal(&balances["usd"]);
            let allocation = positive(&root["diemEpochAllocation"]);
            let mut rows = Rows::default();
            let dollars =
                text(&root["consumptionCurrency"]).is_some_and(|s| s.eq_ignore_ascii_case("USD"));
            if dollars {
                rows.amount("usd", "USD balance", usd, "USD");
            }
            if let Some(n) = left {
                rows.add(Window {
                    id: "diem".into(),
                    name: "DIEM balance".into(),
                    used_percent: ratio(allocation.map(|a| (a - n).max(0.)), allocation),
                    unit: Some("DIEM".into()),
                    display_value: Some(amount(n, "DIEM")),
                    ..Default::default()
                });
            }
            if !dollars {
                rows.amount("usd", "USD balance", usd, "USD");
            }
            if !can_consume {
                rows.partial = true;
                rows.description("consumption", "API access", "Consumption unavailable");
            }
            Ok(rows)
        }
        "synthetic" => synthetic(&c.json(req("https://api.synthetic.new/v2/quotas")).await?),
        "deepgram" => deepgram(c).await,
        "sub2api" | "clawrouter" => {
            let claw = c.id() == "clawrouter";
            let base = base_url(
                if claw {
                    c.setting("endpoint")
                        .unwrap_or("https://clawrouter.openclaw.ai")
                } else {
                    c.required("endpoint")?
                },
                false,
            )?;
            if claw && base.scheme() != "https" {
                return Err(Failure::Invalid);
            }
            let trimmed = base.as_str().trim_end_matches('/');
            let path = if trimmed.ends_with("/v1/usage") {
                trimmed.to_owned()
            } else if trimmed.ends_with("/v1") {
                format!("{trimmed}/usage")
            } else {
                format!("{trimmed}/v1/usage")
            };
            if claw {
                clawrouter(&c.json(req(&path)).await?, c)
            } else {
                let zone = TimeZone::system();
                let request = req(&path).query(&[
                    ("days", "30"),
                    ("timezone", zone.iana_name().unwrap_or("UTC")),
                ]);
                sub2api(&c.json(request).await?)
            }
        }
        _ => Err(Failure::Unsupported),
    }
}

fn synthetic(root: &Value) -> Result<Rows, Failure> {
    let root = root.get("data").filter(|d| d.is_object()).unwrap_or(root);
    let mut rows = Rows::default();
    for (key, name, minutes) in [
        ("rollingFiveHourLimit", "Rolling 5h limit", 300),
        ("weeklyTokenLimit", "Weekly token limit", 10080),
        ("search", "Search hourly", 60),
        ("subscription", "Subscription", 0),
        ("toolCallDiscounts", "Tool calls", 0),
    ] {
        let Some(item) = root.get(key) else { continue };
        let quota = item.get("hourly").filter(|v| v.is_object()).unwrap_or(item);
        add_synthetic(&mut rows, key, name, quota, minutes);
    }
    if rows.windows.is_empty() {
        let candidates = ["quotas", "limits", "windows", "usage"]
            .into_iter()
            .find_map(|k| root.get(k))
            .unwrap_or(root);
        if let Some(object) = candidates.as_object() {
            for (key, item) in object {
                if item.is_object() {
                    add_synthetic(&mut rows, key, text(&item["name"]).unwrap_or(key), item, 0);
                }
            }
        } else {
            for (i, item) in list(candidates).iter().enumerate() {
                add_synthetic(
                    &mut rows,
                    &format!("quota-{i}"),
                    text(&item["name"])
                        .or_else(|| text(&item["label"]))
                        .unwrap_or("Usage"),
                    item,
                    0,
                );
            }
        }
    }
    rows.windows.sort_by_key(|r| r.id == "weekly-cost");
    Ok(rows)
}

fn add_synthetic(rows: &mut Rows, key: &str, name: &str, quota: &Value, minutes: i64) {
    let get = |names: &[&str]| names.iter().find_map(|k| positive(&quota[*k]));
    let used = get(&[
        "requests",
        "used",
        "usage",
        "consumed",
        "requestCount",
        "request_count",
        "usedMessages",
        "messagesUsed",
    ]);
    let left = get(&["remaining", "left", "available", "balance"]);
    let total = get(&[
        "limit",
        "max_requests",
        "maxRequests",
        "requestLimit",
        "messageLimit",
        "quota",
        "total",
        "max",
        "capacity",
        "allowance",
    ])
    .or_else(|| Some(used? + left?));
    let normalize = |n: f64| if n <= 1. { n * 100. } else { n.min(100.) };
    let percent = get(&[
        "usedPercent",
        "percentUsed",
        "percent_used",
        "usagePercent",
        "used_percent",
        "usage_percent",
        "percent",
    ])
    .map(normalize)
    .or_else(|| {
        get(&[
            "percentRemaining",
            "remainingPercent",
            "remaining_percent",
            "percent_remaining",
        ])
        .map(|n| 100. - normalize(n))
    })
    .or_else(|| ratio(used.or_else(|| Some((total? - left?).max(0.))), total).map(|p| p.min(100.)));
    let reset = [
        "renewsAt",
        "resetsAt",
        "resetAt",
        "renewal",
        "reset_at",
        "resets_at",
        "renews_at",
    ]
    .iter()
    .find_map(|k| date(&quota[*k]));
    let used_count = count(&quota["requests"]);
    rows.add(Window {
        id: key.into(),
        name: name.into(),
        duration_minutes: minutes,
        used_percent: percent,
        used_count,
        unit: used_count.map(|_| "requests".into()),
        resets_at: reset,
        ..Default::default()
    });

    // The subscription's maxCredits field describes its weekly USD
    // allowance. It may ride on another window in the same response.
    if rows.windows.iter().any(|w| w.id == "weekly-cost") {
        return;
    }
    let cash = |fields: &[&str]| -> Option<f64> {
        let v = field(quota, fields);
        positive(v).or_else(|| {
            text(v)?
                .trim_start_matches('$')
                .replace(',', "")
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.)
        })
    };
    let Some(cap) = cash(&["maxCredits", "max_credits"]).filter(|n| *n > 0.) else {
        return;
    };
    let spent = cash(&["usedCredits", "used_credits"])
        .or_else(|| cash(&["remainingCredits", "remaining_credits"]).map(|n| (cap - n).max(0.)))
        .or_else(|| percent.map(|n| cap * n / 100.));
    if let Some(n) = spent.filter(|n| n.is_finite()) {
        rows.add(Window {
            id: "weekly-cost".into(),
            name: "Weekly spending".into(),
            unit: Some("USD".into()),
            duration_minutes: 10080,
            resets_at: reset.filter(|_| minutes == 10080),
            display_value: Some(format!("{n:.2} / {cap:.2} USD")),
            ..Default::default()
        });
    }
}

async fn deepgram(c: &Client<'_>) -> Result<Rows, Failure> {
    let endpoint = base_url(
        c.setting("endpoint")
            .unwrap_or("https://api.deepgram.com/v1"),
        false,
    )?;
    if endpoint.scheme() != "https" {
        return Err(Failure::Invalid);
    }
    let token = c.credential()?;
    let ask = |path: &str| {
        c.get(format!("{}{path}", endpoint.as_str().trim_end_matches('/')))
            .header("authorization", format!("Token {token}"))
    };
    let mut project_name = None;
    let mut projects = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut partial = false;
    if let Some(id) = c.setting("project_id") {
        projects.push(identifier(id)?.to_owned());
    } else {
        let data = c.json(ask("/projects")).await?;
        for item in data["projects"].as_array().ok_or(Failure::Invalid)? {
            let id = identifier(text(&item["project_id"]).ok_or(Failure::Invalid)?)?;
            if !seen.insert(id.to_owned()) {
                continue;
            }
            if projects.len() == 32 {
                partial = true;
                break;
            }
            if projects.is_empty() {
                project_name = text(&item["name"]).map(str::to_owned);
            }
            projects.push(id.to_owned());
        }
    }
    let size = projects.len();
    let mut counts = [None; 4];
    let mut hours = [None; 3];
    let mut start = None;
    let mut end = None;
    let mut reported = 0;
    let boundary = |v: &Value| {
        wire_date(v).or_else(|| {
            text(v)?
                .parse::<Date>()
                .ok()?
                .to_zoned(TimeZone::UTC)
                .ok()
                .map(|z| z.timestamp())
        })
    };
    let limit_reached = partial;
    let mut first_failure = None;
    for id in projects {
        let data = match c
            .json(ask(&format!("/projects/{id}/usage/breakdown")))
            .await
        {
            Ok(data) => data,
            Err(Failure::Cancelled) => return Err(Failure::Cancelled),
            Err(reason @ (Failure::Unavailable | Failure::Invalid | Failure::AccessDenied))
                if size > 1 =>
            {
                first_failure.get_or_insert(reason);
                partial = true;
                continue;
            }
            Err(reason) => return Err(reason),
        };
        let Some(results) = data["results"].as_array() else {
            first_failure.get_or_insert(Failure::Invalid);
            partial = true;
            continue;
        };
        reported += 1;
        if let Some((a, b)) = boundary(&data["start"])
            .zip(boundary(&data["end"]))
            .filter(|(a, b)| a <= b)
        {
            start = start.into_iter().chain(Some(a)).min();
            end = end.into_iter().chain(Some(b)).max();
        } else if data.get("start").is_some() || data.get("end").is_some() {
            partial = true;
        }
        for item in results {
            for (total, key) in
                counts
                    .iter_mut()
                    .zip(["requests", "tokens_in", "tokens_out", "tts_characters"])
            {
                if !item[key].is_null() {
                    *total = Some(
                        count(&item[key])
                            .ok_or(Failure::Invalid)?
                            .checked_add(total.unwrap_or(0))
                            .ok_or(Failure::Invalid)?,
                    );
                }
            }
            for (total, key) in hours
                .iter_mut()
                .zip(["hours", "total_hours", "agent_hours"])
            {
                if !item[key].is_null() {
                    *total =
                        Some(positive(&item[key]).ok_or(Failure::Invalid)? + total.unwrap_or(0.));
                }
            }
        }
    }
    if reported == 0 {
        return Err(first_failure.unwrap_or(Failure::Unavailable));
    }
    let mut rows = Rows {
        plan: Some(if reported < size {
            format!("{reported} of {size} projects")
        } else if size == 1 {
            project_name.unwrap_or_else(|| "1 project".into())
        } else if limit_reached {
            "32 projects · aggregation limit".into()
        } else {
            format!("{size} projects")
        }),
        partial,
        ..Default::default()
    };
    for ((key, name, unit), used_count) in [
        ("requests", "Requests", "requests"),
        ("input", "Input tokens", "tokens"),
        ("output", "Output tokens", "tokens"),
        ("tts", "TTS characters", "characters"),
    ]
    .into_iter()
    .zip(counts)
    {
        rows.add(Window {
            id: key.into(),
            name: name.into(),
            used_count,
            unit: Some(unit.into()),
            ..Default::default()
        });
    }
    for ((key, name), value) in [
        ("audio", "Audio"),
        ("billable", "Billable"),
        ("agent", "Agent"),
    ]
    .into_iter()
    .zip(hours)
    {
        rows.amount(key, name, value, "hours");
    }
    if !rows.windows.is_empty()
        && let Some((a, b)) = start.zip(end)
    {
        rows.description("period", "Reported interval", &format!("{a} – {b}"));
    }
    Ok(rows)
}

fn monetary(
    rows: &mut Rows,
    (key, name): (&str, &str),
    used: f64,
    cap: Option<f64>,
    unit: &str,
    minutes: i64,
    reset: Option<Timestamp>,
) {
    let display = cap
        .map(|limit| format!("{used:.2} / {limit:.2} {unit}"))
        .unwrap_or_else(|| amount(used, unit));
    rows.add(Window {
        id: key.into(),
        name: name.into(),
        used_percent: ratio(Some(used), cap),
        resets_at: reset,
        duration_minutes: minutes,
        unit: Some(unit.into()),
        display_value: Some(display),
        ..Default::default()
    });
}

fn clawrouter(root: &Value, c: &Client<'_>) -> Result<Rows, Failure> {
    let budget = &root["budget"];
    let summary = &root["usage"]["summary"];
    if !budget["configured"].is_boolean()
        || !budget["ledger"].is_string()
        || !root["usage"]["providers"].is_array()
    {
        return Err(Failure::Invalid);
    }
    let micros = |v: &Value| integer(v).map(|n| n as f64 / 1e6);
    let limit = micros(&budget["limitMicros"]).or_else(|| {
        c.setting("budget")?
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n > 0.)
    });
    let spent = micros(&budget["spentMicros"]);
    let actual = micros(&summary["actualCostMicros"]).ok_or(Failure::Invalid)?;
    let reset = text(&budget["windowKey"])
        .and_then(|s| s.get(s.len().checked_sub(7)?..))
        .and_then(|s| format!("{s}-01").parse::<Date>().ok())
        .and_then(|d| d.checked_add(1.month()).ok())
        .and_then(|d| d.to_zoned(TimeZone::UTC).ok())
        .map(|v| v.timestamp());
    let mut rows = Rows::default();
    // Only the ledger's spent counter is scoped to the budget period.
    // Summary actualCostMicros may cover a different time interval.
    if let Some(spent) = spent.filter(|n| *n >= 0.) {
        monetary(
            &mut rows,
            ("budget", "Monthly budget"),
            spent,
            limit,
            "USD",
            0,
            reset,
        );
    }
    rows.amount("actual", "Actual cost", Some(actual), "USD");
    if let Some(ledger) = text(&budget["ledger"]) {
        rows.description("ledger", "Budget ledger", ledger);
    }
    for (name, key, unit) in [
        ("Requests", "requestCount", "requests"),
        ("Successful requests", "successCount", "requests"),
        ("Failed requests", "errorCount", "requests"),
        ("Input tokens", "inputTokens", "tokens"),
        ("Output tokens", "outputTokens", "tokens"),
        ("Total tokens", "totalTokens", "tokens"),
    ] {
        rows.counter(key, name, count(&summary[key]), unit);
    }
    let mut services = Vec::new();
    for provider in list(&root["usage"]["providers"]) {
        if let (Some(name), Some(cost), Some(requests)) = (
            text(&provider["provider"]),
            micros(&provider["actualCostMicros"]),
            count(&provider["requestCount"]),
        ) {
            services.push((name, cost, requests, provider));
        } else {
            rows.partial = true;
        }
    }
    services.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.0.cmp(b.0))
    });
    for (i, (name, cost, requests, provider)) in services.into_iter().take(20).enumerate() {
        let start = rows.windows.len();
        let id = format!("route-{}", i + 1);
        rows.amount(&format!("{id}-cost"), "Actual cost", Some(cost), "USD");
        rows.counter(
            &format!("{id}-requests"),
            "Requests",
            Some(requests),
            "requests",
        );
        rows.counter(
            &format!("{id}-tokens"),
            "Tokens",
            count(&provider["totalTokens"]),
            "tokens",
        );
        rows.section(start, name);
    }
    Ok(rows)
}

fn sub2api(data: &Value) -> Result<Rows, Failure> {
    if data["isValid"] == false {
        return Err(Failure::NeedsAuth);
    }
    let unit = text(&data["unit"])
        .or_else(|| text(&data["quota"]["unit"]))
        .unwrap_or("USD");
    if unit.len() > 16 {
        return Err(Failure::Invalid);
    }
    let mut rows = Rows {
        plan: text(&data["planName"]).map(str::to_owned),
        ..Default::default()
    };
    if let Some(sub) = data.get("subscription").filter(|v| v.is_object()) {
        for (key, label, minutes) in [
            ("daily", "Daily", 1440),
            ("weekly", "Weekly", 10080),
            ("monthly", "Monthly", 43200),
        ] {
            if let Some(used) = positive(&sub[format!("{key}_usage_usd")]) {
                monetary(
                    &mut rows,
                    (key, label),
                    used,
                    positive(&sub[format!("{key}_limit_usd")]),
                    "USD",
                    minutes,
                    None,
                );
            }
        }
    } else if let Some(used) = positive(&data["quota"]["used"]) {
        monetary(
            &mut rows,
            ("quota", "Quota"),
            used,
            positive(&data["quota"]["limit"]),
            unit,
            0,
            None,
        );
    }
    for item in list(&data["rate_limits"]) {
        let rate = text(&item["window"]).ok_or(Failure::Invalid)?;
        let minutes = match rate {
            "5h" => 300,
            "1d" => 1440,
            "7d" => 10080,
            _ => 0,
        };
        let used = positive(&item["used"]).ok_or(Failure::Invalid)?;
        monetary(
            &mut rows,
            (rate, &format!("{rate} limit")),
            used,
            positive(&item["limit"]),
            unit,
            minutes,
            date(&item["reset_at"]),
        );
    }
    rows.amount("balance", "Balance", decimal(&data["balance"]), unit);
    for period in ["today", "total"] {
        let start = rows.windows.len();
        rows.amount(
            &format!("{period}-actual"),
            "Actual cost",
            positive(&data["usage"][period]["actual_cost"]),
            unit,
        );
        for (key, unit) in [("requests", "requests"), ("total_tokens", "tokens")] {
            let label = format!("{period} {unit}");
            rows.add(Window {
                id: format!("{period}-{key}"),
                name: label,
                used_count: count(&data["usage"][period][key]),
                unit: Some(unit.into()),
                ..Default::default()
            });
        }
        rows.section(
            start,
            if period == "today" {
                "Today"
            } else {
                "All time"
            },
        );
    }
    Ok(rows)
}
