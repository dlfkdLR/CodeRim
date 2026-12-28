//! First-party read-only usage and balance APIs. A credential is scoped to
//! one authorized deployment or region and never retried against another.
use crate::{
    Failure,
    http::{Client, identifier},
    value::*,
};
use coderim_contracts::Window;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let auth = c.credential()?;
    match c.id() {
        "deepseek" => balance(
            &c.json(
                c.get("https://api.deepseek.com/user/balance")
                    .bearer_auth(auth),
            )
            .await?,
        ),
        "kimi" => {
            let base = c.https_base("https://api.kimi.com")?;
            let path = if base.ends_with("/coding/v1") {
                "/usages"
            } else if base.ends_with("/coding") {
                "/v1/usages"
            } else {
                "/coding/v1/usages"
            };
            kimi(
                &c.json(c.get(format!("{base}{path}")).bearer_auth(auth))
                    .await?,
            )
        }
        "groq" => groq(c, auth).await,
        "devin" => devin(c, auth).await,
        "factory" => factory(c, auth).await,
        "minimax" => minimax(c, auth).await,
        _ => Err(Failure::Unsupported),
    }
}

fn balance(root: &Value) -> Result<Rows, Failure> {
    let mut rows = Rows::default();
    let available = match root.get("is_available") {
        None => true,
        Some(flag) => flag.as_bool().ok_or(Failure::Invalid)?,
    };
    let balances = root["balance_infos"]
        .as_array()
        .filter(|l| l.len() <= 16)
        .ok_or(Failure::Invalid)?;
    let mut ordered = BTreeMap::new();
    for b in balances {
        let currency = text(&b["currency"])
            .filter(|s| s.len() <= 16 && s.bytes().all(|u| u.is_ascii_alphabetic()))
            .ok_or(Failure::Invalid)?
            .to_ascii_uppercase();
        let money = |v: &Value| {
            decimal(v)
                .filter(|n| n.abs() < 1e17)
                .ok_or(Failure::Invalid)
        };
        let total = money(&b["total_balance"])?;
        let mut value = amount(total, &currency);
        for (key, title) in [
            ("topped_up_balance", "Paid"),
            ("granted_balance", "Granted"),
        ] {
            if let Some(v) = b.get(key) {
                value += &format!(" · {title} {}", amount(money(v)?, &currency));
            }
        }
        if ordered.insert(currency, (total, value)).is_some() {
            return Err(Failure::Invalid);
        }
    }
    let mut items: Vec<_> = ordered.into_iter().collect();
    items.sort_by_key(|(unit, (total, _))| (*total <= 0., unit != "USD"));
    for (currency, (_, value)) in items {
        rows.add(Window {
            id: currency.clone(),
            name: if available {
                "Available balance"
            } else {
                "Total balance"
            }
            .into(),
            unit: Some(currency),
            display_value: Some(value),
            ..Default::default()
        });
    }
    Ok(rows)
}

async fn groq(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    let base = c.https_base("https://api.groq.com/v1")?;
    let mut metrics = [0.; 4];
    for (slot, query) in metrics.iter_mut().zip([
        "sum(model_project_id_status_code:requests:rate5m)",
        "sum(model_project_id:tokens_in:rate5m)",
        "sum(model_project_id:tokens_out:rate5m)",
        "sum(model_project_id:prompt_cache_hits:rate5m)",
    ]) {
        let request = c
            .get(format!("{base}/metrics/prometheus/api/v1/query"))
            .bearer_auth(auth)
            .query(&[("query", query)]);
        let root = c.json(request).await?;
        if root["status"] != "success" {
            return Err(Failure::Invalid);
        }
        for row in root["data"]["result"].as_array().ok_or(Failure::Invalid)? {
            let sample = list(&row["value"]);
            if sample.len() != 2 || positive(&sample[0]).is_none() {
                return Err(Failure::Invalid);
            }
            *slot += positive(&sample[1]).ok_or(Failure::Invalid)? * 60.;
            if !slot.is_finite() {
                return Err(Failure::Invalid);
            }
        }
    }
    let [requests, input, output, cache] = metrics;
    if !(input + output).is_finite() {
        return Err(Failure::Invalid);
    }
    let mut rows = Rows {
        plan: Some("Prometheus metrics".into()),
        ..Default::default()
    };
    for (id, name, n, unit) in [
        ("requests", "Request rate", requests, "requests/min"),
        ("tokens", "Token rate", input + output, "tokens/min"),
        ("cache", "Cache hit rate", cache, "hits/min"),
    ] {
        if id == "cache" && n == 0. {
            continue;
        }
        rows.add(Window {
            id: id.into(),
            name: format!("{name} · last 5 minutes"),
            unit: Some(unit.into()),
            display_value: Some(amount(n, unit)),
            duration_minutes: 5,
            ..Default::default()
        });
    }
    Ok(rows)
}

pub(super) fn kimi(root: &Value) -> Result<Rows, Failure> {
    let mut rows = Rows::default();
    let v1 = root["version"].is_null() || root["version"] == "GOODS_VERSION_V1";
    rows.plan = text(&root["user"]["membership"]["level"])
        .filter(|s| *s != "LEVEL_UNSPECIFIED")
        .map(|s| {
            match (s, v1) {
                ("LEVEL_FREE", true) => "Adagio",
                ("LEVEL_TRIAL", true) => "Andante",
                ("LEVEL_BASIC", true) => "Moderato",
                ("LEVEL_INTERMEDIATE", true) => "Allegretto",
                ("LEVEL_ADVANCED", true) => "Allegro",
                _ => s,
            }
            .to_owned()
        });
    for (id, name, minutes) in [
        ("limit_7d", "Weekly limit", 10080),
        ("limit_5h", "5h limit", 300),
        ("limit_month_total", "Monthly limit", 0),
    ] {
        let pool = &root["usages"][id];
        rows.percent(
            id,
            name,
            number(&pool["used_ratio"]).map(|x| x.min(1.) * 100.),
            wire_date(&pool["reset_time"]),
            minutes,
        );
    }
    let mut append = |minutes: i64, info: &Value| {
        let (id, name) = match minutes {
            300 => ("limit_5h".to_owned(), "5h limit".to_owned()),
            10080 => ("limit_7d".to_owned(), "Weekly limit".to_owned()),
            _ => (
                format!("window.{minutes}"),
                format!("{minutes} minute limit"),
            ),
        };
        if rows.windows.iter().any(|w| w.id == id) {
            return;
        }
        let Some(limit) = count(&info["limit"]).filter(|n| *n > 0) else {
            return;
        };
        let left = count(&info["remaining"]).filter(|n| *n <= limit);
        let Some(used) = count(&info["used"]).or_else(|| left.map(|v| limit - v)) else {
            return;
        };
        rows.add(Window {
            id,
            name,
            used_count: Some(used),
            remaining_count: left,
            unit: Some("requests".into()),
            duration_minutes: minutes,
            used_percent: ratio(Some(used as f64), Some(limit as f64)).map(|x| x.min(100.)),
            resets_at: wire_date(field(
                info,
                &["resetTime", "resetAt", "reset_time", "reset_at"],
            )),
            ..Default::default()
        });
    };
    let coding = list(&root["usages"])
        .iter()
        .find(|item| item["scope"] == "FEATURE_CODING")
        .unwrap_or(root);
    append(10080, field(coding, &["usage", "detail"]));
    for item in list(&coding["limits"]) {
        let w = &item["window"];
        if w.is_null() {
            append(300, &item["detail"]);
            continue;
        }
        let m = match text(&w["timeUnit"]) {
            Some("TIME_UNIT_MINUTE") => 1,
            Some("TIME_UNIT_HOUR") => 60,
            Some("TIME_UNIT_DAY") => 1440,
            _ => continue,
        };
        if let Some(dt) = count(&w["duration"])
            .and_then(|t| t.checked_mul(m))
            .filter(|n| *n > 0 && *n <= i64::from(i32::MAX))
        {
            append(dt, &item["detail"]);
        }
    }
    let balance = &root["subscriptionBalance"];
    if !rows.windows.iter().any(|w| w.id == "limit_month_total")
        && (balance["feature"].is_null() || balance["feature"] == "FEATURE_OMNI")
        && (balance["type"].is_null() || balance["type"] == "SUBSCRIPTION")
    {
        rows.percent(
            "limit_month_total",
            "Monthly limit",
            positive(&balance["amountUsedRatio"]).map(|v| v.min(1.) * 100.),
            wire_date(&balance["expireTime"]),
            0,
        );
    }
    let weekly = &root["ratelimitCode7d"];
    if weekly["enabled"] != false
        && let Some(used) = positive(&weekly["ratio"]).map(|n| n.min(1.) * 100.)
    {
        let end = wire_date(&weekly["resetTime"]);
        let same = rows.windows.iter().any(|w| {
            w.duration_minutes == 10080
                && w.used_percent.is_some_and(|n| (used - n).abs() <= 1.)
                && w.resets_at
                    .zip(end)
                    .is_some_and(|(a, b)| a.as_second().abs_diff(b.as_second()) <= 300)
        });
        if !same {
            rows.percent("code-weekly", "Code · 7 days", Some(used), end, 10080);
        }
    }
    rows.windows.sort_by_key(|w| match w.id.as_str() {
        "limit_7d" => 0,
        "limit_month_total" => 2,
        "code-weekly" => 3,
        _ => 1,
    });
    Ok(rows)
}

async fn devin(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    let org = identifier(c.required("organization_id")?)?;
    let internal = org.starts_with("org-") || org.starts_with("org_");
    let paths = if internal {
        [org.to_owned(), format!("organizations/{org}")]
    } else {
        [format!("org/{org}"), org.to_owned()]
    };
    let mut root = Value::Null;
    for path in paths {
        let mut req = c
            .get(format!(
                "https://app.devin.ai/api/{path}/billing/quota/usage"
            ))
            .bearer_auth(auth);
        if internal {
            req = req.header("x-cog-org-id", org);
        }
        let response = c.send(req).await?;
        if response.status == 404 {
            continue;
        }
        root = response.checked()?.json()?;
        break;
    }
    let mut rows = Rows {
        plan: text(field(
            &root,
            &[
                "plan_name",
                "planName",
                "plan",
                "tier",
                "subscription_tier",
                "subscriptionTier",
            ],
        ))
        .map(str::to_owned),
        ..Default::default()
    };
    for (period, label, short, minutes) in [
        ("daily", "Daily limit", "day", 1440),
        ("weekly", "Weekly limit", "week", 10080),
    ] {
        if period == "daily" && root["hide_daily_quota"] == true {
            continue;
        }
        let mut value = positive(&root[format!("{period}_percentage")])
            .map(|x| if x < 1. { 100. * x } else { x });
        let mut reset = wire_date(&root[format!("{period}_reset_at")]);
        if value.is_none() {
            'find: for obj in objects(&root) {
                for (key, info) in obj.as_object().ok_or(Failure::Invalid)? {
                    let key = key.to_ascii_lowercase();
                    if key.contains("hide") || !(key.contains(short) || key.contains(period)) {
                        continue;
                    }
                    let percent = |x: f64| if x <= 1. { 100. * x } else { x };
                    let used = positive(field(
                        info,
                        &[
                            "used_percent",
                            "usedPercent",
                            "usage_percent",
                            "usagePercent",
                            "percent_used",
                            "percentUsed",
                            "percent",
                        ],
                    ));
                    let remaining = positive(field(
                        info,
                        &[
                            "remaining_percent",
                            "remainingPercent",
                            "percent_remaining",
                            "percentRemaining",
                        ],
                    ));
                    let limit = positive(field(info, &["limit", "quota", "total", "max"]));
                    let n = positive(field(
                        info,
                        &["used", "usage", "used_count", "usedCount", "consumed"],
                    ))
                    .or_else(|| {
                        Some(limit? - positive(field(info, &["remaining", "left", "available"]))?)
                    });
                    value = used
                        .map(percent)
                        .or_else(|| remaining.map(|x| 100. - percent(x)))
                        .or_else(|| ratio(n, limit));
                    if value.is_some() {
                        reset = wire_date(field(
                            info,
                            &["resetAt", "reset_at", "resetTime", "reset_time", "resetsAt"],
                        ));
                        break 'find;
                    }
                }
            }
        }
        rows.percent(period, label, value.map(|x| x.min(100.)), reset, minutes);
    }
    rows.amount(
        "balance",
        "Extra usage balance",
        positive(&root["overage_balance"])
            .or_else(|| positive(&root["overage_balance_cents"]).map(|x| x / 100.)),
        "USD",
    );
    Ok(rows)
}

async fn factory(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    let get = |path: &str| {
        c.get(format!("https://api.factory.ai/api/{path}"))
            .bearer_auth(auth)
            .header("x-factory-client", "web-app")
            .header("origin", "https://app.factory.ai")
            .header("referer", "https://app.factory.ai/")
    };
    let profile = c.json(get("app/auth/me")).await?;
    let sub = &profile["organization"]["subscription"];
    let mut rows = Rows {
        plan: text(&sub["orbSubscription"]["plan"]["name"])
            .or_else(|| text(&sub["factoryTier"]))
            .map(str::to_owned),
        ..Default::default()
    };
    let reply = c.send(get("billing/limits")).await?;
    let billing = if matches!(reply.status, 404 | 405) {
        Value::Null
    } else {
        reply.checked()?.json()?
    };
    if billing["usesTokenRateLimitsBilling"] == true && billing["limits"].is_object() {
        for pool in ["standard", "core"] {
            let limits = &billing["limits"][pool];
            if pool == "core"
                && !objects(limits).iter().any(|x| {
                    positive(&x["usedPercent"]).is_some_and(|n| n > 0.)
                        || wire_date(&x["windowEnd"]).is_some()
                        || positive(&x["secondsRemaining"]).is_some()
                })
            {
                continue;
            }
            for (key, name, minutes) in [
                ("fiveHour", "5h limit", 300),
                ("weekly", "Weekly limit", 10080),
                ("monthly", "Monthly limit", 0),
            ] {
                let item = &limits[key];
                let Some(mut used) = positive(&item["usedPercent"]) else {
                    continue;
                };
                let end = wire_date(&item["windowEnd"]);
                let seconds = positive(&item["secondsRemaining"]);
                let reset = until(c.now, seconds).or_else(|| end.filter(|t| *t > c.now));
                if reset.is_none() && end.is_some() && seconds.is_none() {
                    used = 0.;
                }
                rows.percent(
                    &format!("{pool}.{key}"),
                    &if pool == "core" {
                        format!("Core · {name}")
                    } else {
                        name.into()
                    },
                    Some(used.min(100.)),
                    reset,
                    minutes,
                );
            }
        }
        rows.amount(
            "extra",
            "Extra usage balance",
            positive(&billing["extraUsageBalanceCents"]).map(|n| n / 100.),
            "USD",
        );
    } else {
        let user = text(&profile["userProfile"]["id"]);
        let mut req = get("organization/subscription/usage?useCache=true");
        if let Some(user) = user {
            req = req.query(&[("userId", identifier(user)?)]);
        }
        let report = c.json(req).await?;
        if let (Some(expect), Some(received)) = (user, text(&report["userId"]))
            && expect != received
        {
            return Err(Failure::Invalid);
        }
        let usage = &report["usage"];
        let end = wire_date(&usage["endDate"]);
        for (id, label) in [
            ("standard", "Standard tokens"),
            ("premium", "Premium tokens"),
        ] {
            let pool = &usage[id];
            let used = count(&pool["userTokens"]);
            let limit = positive(&pool["totalAllowance"]).filter(|n| *n <= 1e12);
            let fraction = positive(&pool["usedRatio"]);
            let pct = fraction
                .filter(|n| *n <= 1.001 && !(*n == 0. && used.is_some_and(|u| u > 0)))
                .map(|n| (n * 100.).min(100.))
                .or_else(|| ratio(used.map(|n| n as f64), limit))
                .or_else(|| fraction.filter(|n| *n > 1. && *n <= 100.));
            rows.add(Window {
                id: id.into(),
                name: label.into(),
                used_percent: pct,
                used_count: used,
                unit: Some("tokens".into()),
                resets_at: end,
                duration_minutes: duration(wire_date(&usage["startDate"]), end),
                ..Default::default()
            });
        }
    }
    Ok(rows)
}

fn text_model(name: &str) -> bool {
    let s = name.trim().to_ascii_lowercase();
    s == "general" || s.contains("minimax-m") || s.starts_with("m2.")
}

async fn minimax(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    let host = match c.setting("region").unwrap_or("global") {
        "global" => "https://api.minimax.io",
        "cn" => "https://api.minimaxi.com",
        _ => return Err(Failure::Invalid),
    };
    for path in [
        "/v1/token_plan/remains",
        "/v1/api/openplatform/coding_plan/remains",
    ] {
        let reply = c
            .send(c.get(format!("{host}{path}")).bearer_auth(auth))
            .await?;
        if matches!(reply.status, 404 | 405) {
            continue;
        }
        let root = reply.checked()?.json()?;
        let rows = minimax_report(&root, c.now)?;
        if !rows.windows.is_empty() {
            return Ok(rows);
        }
    }
    Err(Failure::Unavailable)
}

pub(super) fn minimax_report(root: &Value, now: jiff::Timestamp) -> Result<Rows, Failure> {
    let data = root.get("data").filter(|v| v.is_object()).unwrap_or(root);
    let meta = data.get("base_resp").unwrap_or(&root["base_resp"]);
    let status = count(&meta["status_code"]);
    if status == Some(1004)
        || text(&meta["status_msg"]).is_some_and(|s| s.eq_ignore_ascii_case("invalid api key"))
    {
        return Err(Failure::NeedsAuth);
    }
    if status.is_some_and(|code| code != 0) {
        return Err(Failure::Invalid);
    }
    let mut rows = Rows {
        plan: text(field(
            data,
            &[
                "current_subscribe_title",
                "plan_name",
                "combo_title",
                "current_plan_title",
            ],
        ))
        .map(str::to_owned),
        ..Default::default()
    };
    for model in list(&data["model_remains"]) {
        let Some(name) = text(&model["model_name"]) else {
            continue;
        };
        for (scope, period) in [("interval", ""), ("weekly", "weekly_")] {
            let weekly = scope == "weekly";
            if weekly && !text_model(name) {
                continue;
            }
            let get = |key: &str| positive(&model[format!("current_{scope}_{key}")]);
            let total = get("total_count");
            let left = get("usage_count");
            let rem = get("remaining_percent");
            let mut win = Window {
                id: format!("{name}.{scope}"),
                name: if weekly {
                    format!("{name} · Weekly")
                } else {
                    name.to_owned()
                },
                ..Default::default()
            };
            if get("status") == Some(3.) && rem.is_some_and(|n| n >= 100.) {
                if weekly {
                    win.display_value = Some("Unlimited".into());
                    win.duration_minutes = 10080;
                    rows.add(win);
                    continue;
                }
                if total.unwrap_or_default() == 0. && left.unwrap_or_default() == 0. {
                    continue;
                }
            }
            let Some(percent) = rem
                .map(|r| 100. - r)
                .or_else(|| ratio(Some(total? - left?), total))
            else {
                continue;
            };
            let start = wire_date(&model[format!("{period}start_time")]);
            let end = wire_date(&model[format!("{period}end_time")]);
            let seconds = positive(&model[format!("{period}remains_time")])
                .map(|n| if n > 1_000_000. { n / 1000. } else { n });
            let boost = positive(&model[format!("{scope}_boost_permille")])
                .or_else(|| positive(&model[format!("{scope}_boost_permill")]));
            win.used_percent = Some(percent.clamp(0., 100.));
            win.resets_at = end
                .filter(|t| *t > now)
                .or_else(|| until(now, seconds.filter(|v| *v <= 31_536_000.)))
                .or(end);
            win.duration_minutes = match (duration(start, end), weekly) {
                (0, true) => 10080,
                (n, _) => n,
            };
            win.display_value = boost
                .filter(|n| *n > 0. && *n < 1e6)
                .map(|n| format!("{}× quota", n / 1000.));
            rows.add(win);
        }
    }
    if rows.windows.is_empty() {
        for service in list(&data["services"]) {
            let Some(percent) = ratio(positive(&service["usage"]), positive(&service["limit"]))
            else {
                continue;
            };
            let name = text(&service["service_type"]).unwrap_or("Usage");
            let period = text(&service["window_type"]).unwrap_or("Plan");
            rows.percent(
                &format!("service.{}", rows.windows.len()),
                &format!("{name} · {period}"),
                positive(&service["percent"]).or(Some(percent)),
                None,
                0,
            );
        }
    }
    rows.windows.sort_by_key(|w| {
        let title = w
            .name
            .split('·')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let main = text_model(&title) || title.contains("generation") && title.contains("text");
        (
            !main,
            w.id.ends_with(".weekly") || w.name.to_ascii_lowercase().ends_with("weekly"),
        )
    });
    rows.amount(
        "points",
        "Points balance",
        positive(field(
            data,
            &[
                "points_balance",
                "point_balance",
                "credits_balance",
                "credit_balance",
            ],
        )),
        "points",
    );
    billing_history::append(&mut rows, data, now)?;
    Ok(rows)
}

mod billing_history;
