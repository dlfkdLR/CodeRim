//! Editor subscriptions and the local routing gateway.
use crate::{
    Failure,
    http::{Client, base_url, identifier},
    value::*,
};
use coderim_contracts::{Profile, Window};
use regex::Regex;
use serde_json::{Value, json};
pub(super) mod usage;

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    match c.id() {
        "wayfinder" => wayfinder(c).await,
        "warp" => warp(c).await,
        "zed" => zed(c).await,
        "kiro" => kiro(c).await,
        "amp" => amp(c).await,
        "augment" => augment(c).await,
        "codebuff" => codebuff(c).await,
        "kilo" => kilo(c).await,
        _ => Err(Failure::Unsupported),
    }
}

async fn wayfinder(c: &Client<'_>) -> Result<Rows, Failure> {
    let endpoint = base_url(
        c.setting("endpoint").unwrap_or("http://127.0.0.1:8088"),
        true,
    )?;
    let get = |path: &str| c.get(format!("{}{path}", endpoint.as_str().trim_end_matches('/')));
    let root = c.json(get("/healthz")).await?;
    let status = text(&root["status"]).ok_or(Failure::Invalid)?;
    let models = c.json(get("/router/models")).await?;
    let savings = c.json(get("/v1/savings?period=30d")).await?;
    let mode = if root["offline"] == true {
        "Offline mode"
    } else if models["dry_run"] == true {
        "Dry run"
    } else {
        "Local gateway"
    };
    let mut rows = Rows {
        plan: Some(mode.into()),
        ..Default::default()
    };
    rows.add(Window {
        id: "gateway".into(),
        name: "Gateway".into(),
        unit: Some("status".into()),
        display_value: Some(status.into()),
        ..Default::default()
    });
    for (key, name) in [("requests", "Last 30 days"), ("tokens", "Gateway tokens")] {
        rows.add(Window {
            id: key.into(),
            name: name.into(),
            used_count: count(&savings[key]),
            unit: Some(key.into()),
            ..Default::default()
        });
    }
    if let Some(items) = models["models"].as_array() {
        rows.counter(
            "models",
            "Gateway models",
            Some(items.len() as i64),
            "models",
        );
    }
    if let Some(routes) = savings["by_route"].as_object() {
        let mut ranked: Vec<_> = routes
            .iter()
            .filter_map(|(name, stats)| {
                let n = count(&stats["requests"])?;
                (n > 0).then_some((name, n))
            })
            .collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let start = rows.windows.len();
        for (i, (name, n)) in ranked.into_iter().take(5).enumerate() {
            rows.counter(&format!("route-{}", i + 1), name, Some(n), "requests");
        }
        rows.section(start, "Routes · 30 days");
    }
    // This optional localhost metric represents cumulative latency, not
    // the last 30 days of the savings endpoint.
    match tokio::time::timeout(std::time::Duration::from_secs(2), c.send(get("/metrics"))).await {
        Ok(Ok(reply)) if reply.status == 200 => {
            if let Ok(input) = std::str::from_utf8(&reply.bytes) {
                rows.amount("decision", "Mean decision time", decision_ms(input), "ms");
            }
        }
        Ok(Err(Failure::Cancelled)) => return Err(Failure::Cancelled),
        _ => {}
    }
    if let Some(percent) = positive(&savings["saved_pct"]) {
        rows.description(
            "saved-percent",
            "Savings · 30 days",
            &format!("{percent:.2}%"),
        );
    }
    if savings["priced"] == true {
        rows.amount(
            "saved",
            "Saved vs highest-cost route",
            positive(&savings["saved"]),
            "USD",
        );
    }
    Ok(rows)
}
fn decision_ms(metrics: &str) -> Option<f64> {
    let mut series = std::collections::BTreeMap::new();
    for line in metrics.lines() {
        let Some(rest) = line.strip_prefix("wayfinder_router_decision_latency_seconds_") else {
            continue;
        };
        let (key, index) = if let Some(t) = rest.strip_prefix("sum") {
            (t, 0)
        } else if let Some(t) = rest.strip_prefix("count") {
            (t, 1)
        } else {
            continue;
        };
        let (labels, value) = if key.starts_with('{') {
            let (labels, value) = key.rsplit_once('}')?;
            (labels, value)
        } else {
            ("", key)
        };
        if !value.starts_with(char::is_whitespace) {
            continue;
        }
        let n = value.split_whitespace().next()?.parse::<f64>().ok()?;
        if !n.is_finite() || n < 0. || series.len() > 2048 {
            return None;
        }
        series.entry(labels).or_insert([None; 2])[index] = Some(n);
    }
    let (mut sum, mut count) = (0., 0.);
    for [s, c] in series.values() {
        sum += (*s)?;
        count += (*c)?;
    }
    (count > 0.).then_some(sum / count * 1000.)
}

async fn warp(c: &Client<'_>) -> Result<Rows, Failure> {
    const QUERY: &str = "
        query GetRequestLimitInfo($requestContext: RequestContext!) {
            user(requestContext: $requestContext) {
                __typename
                ... on UserOutput {
                    user {
                        requestLimitInfo {
                            isUnlimited nextRefreshTime requestLimit requestsUsedSinceLastRefresh
                        }
                        bonusGrants {
                            requestCreditsGranted requestCreditsRemaining expiration
                        }
                        workspaces {
                            bonusGrantsInfo {
                                grants {
                                    requestCreditsGranted requestCreditsRemaining expiration
                                }
                            }
                        }
                    }
                }
            }
        }";
    let os = if c.request.profile == Profile::Mac {
        "macOS"
    } else {
        "Windows"
    };
    let body = json!({
        "query": QUERY,
        "operationName": "GetRequestLimitInfo",
        "variables": {
            "requestContext": {
                "clientContext": {},
                "osContext": {"category": os, "name": os, "version": "unknown"}
            }
        }
    });
    let req = c
        .post("https://app.warp.dev/graphql/v2?op=GetRequestLimitInfo")
        .bearer_auth(c.credential()?)
        .header("x-warp-client-id", "warp-app")
        .header("x-warp-os-category", os)
        .header("x-warp-os-name", os)
        .json(&body);
    let root = c.json(req).await?;
    if !list(&root["errors"]).is_empty() {
        return Err(Failure::Invalid);
    }
    let user = &root["data"]["user"]["user"];
    let quota = &user["requestLimitInfo"];
    let mut rows = Rows::default();
    if let Some(used) = count(&quota["requestsUsedSinceLastRefresh"]) {
        let unlimited = quota["isUnlimited"] == true;
        rows.add(Window {
            id: "requests".into(),
            name: "Monthly requests".into(),
            used_count: Some(used),
            used_percent: if unlimited {
                None
            } else {
                ratio(Some(used as f64), positive(&quota["requestLimit"]))
            },
            resets_at: date(&quota["nextRefreshTime"]),
            unit: Some("requests".into()),
            display_value: unlimited.then(|| format!("Unlimited · {used} requests used")),
            ..Default::default()
        });
    }
    let mut total = 0_i64;
    let mut left = None;
    let grants = list(&user["bonusGrants"]).iter().chain(
        list(&user["workspaces"])
            .iter()
            .flat_map(|w| list(&w["bonusGrantsInfo"]["grants"])),
    );
    for grant in grants {
        if date(&grant["expiration"]).is_some_and(|t| t <= c.now) {
            continue;
        }
        if let Some(n) = count(&grant["requestCreditsRemaining"]) {
            left = Some(n.checked_add(left.unwrap_or(0)).ok_or(Failure::Invalid)?);
            total = total
                .checked_add(count(&grant["requestCreditsGranted"]).unwrap_or_default())
                .ok_or(Failure::Invalid)?;
        }
    }
    if let Some(left) = left {
        rows.add(Window {
            id: "bonus".into(),
            name: "Bonus credits".into(),
            unit: Some("credits".into()),
            remaining_count: Some(left),
            used_percent: ratio(Some((total - left) as f64), Some(total as f64)),
            ..Default::default()
        });
    }
    Ok(rows)
}

async fn zed(c: &Client<'_>) -> Result<Rows, Failure> {
    let id = c.required("user_id")?;
    if !id.bytes().all(|b| b.is_ascii_digit()) || id.len() > 128 {
        return Err(Failure::Invalid);
    }
    let root = c
        .json(
            c.get("https://cloud.zed.dev/client/users/me")
                .header("authorization", format!("{} {}", id, c.credential()?)),
        )
        .await?;
    if root["user"]["id"]
        .as_u64()
        .map(|n| n.to_string())
        .or_else(|| text(&root["user"]["id"]).map(str::to_owned))
        .as_deref()
        != Some(id)
    {
        return Err(Failure::AccessDenied);
    }
    c.request.record_principal(&[id])?;
    let plan = &root["plan"];
    let quota = &plan["usage"]["edit_predictions"];
    let used = count(&quota["used"]).ok_or(Failure::Invalid)?;
    let limit = positive(&quota["limit"]).or_else(|| positive(&quota["limit"]["limited"]));
    let interval = &plan["subscription_period"];
    let reset = date(&interval["ended_at"]);
    let minutes = duration(date(&interval["started_at"]), reset);
    let mut rows = Rows {
        plan: text(&plan["plan_v3"]).map(str::to_owned),
        ..Default::default()
    };
    let display = if quota["limit"] == "unlimited" {
        format!("{used} used · Unlimited")
    } else if let Some(cap) = limit {
        format!("{used} / {cap} predictions")
    } else {
        format!("{used} predictions")
    };
    rows.add(Window {
        id: "edit-predictions".into(),
        name: "Edit predictions".into(),
        duration_minutes: minutes,
        resets_at: reset,
        used_count: Some(used),
        unit: Some("predictions".into()),
        display_value: Some(display),
        used_percent: ratio(Some(used as f64), limit),
        ..Default::default()
    });
    if let (Some(start), Some(end)) = (date(&interval["started_at"]), reset)
        && end > start
    {
        // Elapsed time is context, never a quota or recovery threshold.
        let elapsed = (c.now.as_millisecond() - start.as_millisecond()) as f64;
        let span = (end.as_millisecond() - start.as_millisecond()) as f64;
        rows.add(Window {
            id: "billing-elapsed".into(),
            name: "Billing cycle".into(),
            display_value: Some(format!(
                "{:.1}% elapsed",
                (elapsed * 100. / span).clamp(0., 100.)
            )),
            duration_minutes: minutes,
            resets_at: Some(end),
            ..Default::default()
        });
    }
    if plan["has_overdue_invoices"] == true {
        rows.description("billing-status", "Billing status", "Overdue invoices");
    }
    Ok(rows)
}

pub(super) fn kiro_region(profile: &str) -> Result<&str, Failure> {
    let mut parts = profile.splitn(6, ':');
    if parts.next() != Some("arn")
        || parts.next() != Some("aws")
        || parts.next() != Some("codewhisperer")
    {
        return Err(Failure::Invalid);
    }
    let region = parts.next().ok_or(Failure::Invalid)?;
    let id = parts
        .nth(1)
        .and_then(|s| s.strip_prefix("profile/"))
        .ok_or(Failure::Invalid)?;
    identifier(id)?;
    Ok(region)
}

async fn kiro(c: &Client<'_>) -> Result<Rows, Failure> {
    let profile = c.required("profile_arn")?;
    let region = kiro_region(profile)?;
    if c.setting("region").is_some_and(|r| r != region) {
        return Err(Failure::Invalid);
    }
    let endpoint = match region {
        "us-east-1" => "https://codewhisperer.us-east-1.amazonaws.com/",
        "eu-central-1" => "https://q.eu-central-1.amazonaws.com/",
        _ => return Err(Failure::Invalid),
    };
    let body = json!({"profileArn":profile});
    let root = c
        .json(
            c.post(endpoint)
                .bearer_auth(c.credential()?)
                .header("X-Amz-Target", "AmazonCodeWhispererService.GetUsageLimits")
                .header("Content-Type", "application/x-amz-json-1.0")
                .json(&body),
        )
        .await?;
    kiro_limits(&root)
}

pub(super) fn kiro_limits(root: &Value) -> Result<Rows, Failure> {
    let mut credits = list(&root["usageBreakdownList"])
        .iter()
        .filter(|r| r["resourceType"] == "CREDIT");
    let info = credits.next().ok_or(Failure::Invalid)?;
    if credits.next().is_some() {
        return Err(Failure::Invalid);
    }
    let total = positive(&info["currentUsageWithPrecision"]).ok_or(Failure::Invalid)?;
    let cap = positive(&info["usageLimitWithPrecision"]).ok_or(Failure::Invalid)?;
    let overage = decimal(&info["currentOveragesWithPrecision"]).unwrap_or_default();
    let bonus = !list(&info["bonuses"]).is_empty();
    let used = total - overage;
    if overage < 0. || used < 0. || !bonus && used > cap {
        return Err(Failure::Invalid);
    }
    let reset = decimal(&info["nextDateReset"])
        .or_else(|| decimal(&root["nextDateReset"]))
        .filter(|n| (1e9..=4102444800.).contains(n))
        .and_then(epoch)
        .ok_or(Failure::Invalid)?;
    let mut rows = Rows {
        plan: text(&root["subscriptionInfo"]["subscriptionTitle"]).map(str::to_owned),
        ..Default::default()
    };
    rows.add(Window {
        id: "credits".into(),
        name: if bonus {
            "Plan and bonus credits"
        } else {
            "Plan credits"
        }
        .into(),
        unit: Some("credits".into()),
        resets_at: Some(reset),
        used_percent: if bonus {
            None
        } else {
            ratio(Some(used), Some(cap))
        },
        display_value: Some(if bonus {
            format!("{used:.2} used · {cap:.2} plan allowance")
        } else {
            format!("{used:.2} / {cap:.2} credits")
        }),
        ..Default::default()
    });
    usage::bonus_rows(&mut rows, info)?;
    let cap = if root["overageConfiguration"]["overageStatus"] == "ENABLED" {
        positive(&info["overageCapWithPrecision"])
    } else {
        None
    };
    if cap.is_some() || overage > 0. {
        rows.add(Window {
            id: "overage".into(),
            name: "Overage credits".into(),
            unit: Some("credits".into()),
            resets_at: Some(reset),
            used_percent: ratio(Some(overage), cap).map(|p| p.min(100.)),
            display_value: Some(match cap {
                Some(cap) => format!("{overage:.2} / {cap:.2} credits"),
                None => amount(overage, "credits"),
            }),
            ..Default::default()
        });
    }
    if let Some(charges) = positive(&info["overageCharges"]) {
        let unit = text(&info["currency"]).unwrap_or("USD");
        if let Some(limit) = cap
            .zip(positive(&info["overageRate"]))
            .map(|(cap, rate)| cap * rate)
            .filter(|n| *n > 0. && n.is_finite())
        {
            rows.add(Window {
                id: "charges".into(),
                name: "Overage charges".into(),
                unit: Some(unit.into()),
                display_value: Some(format!("{charges:.2} / {limit:.2} {unit}")),
                ..Default::default()
            });
        } else {
            rows.amount("charges", "Overage charges", Some(charges), unit);
        }
    }
    usage::context_rows(&mut rows, root);
    Ok(rows)
}

async fn augment(c: &Client<'_>) -> Result<Rows, Failure> {
    let auth = c.credential()?;
    let request = |path: &str| {
        c.get(format!("https://app.augmentcode.com/api/{path}"))
            .header("cookie", auth)
    };
    let credits = c.json(request("credits")).await?;
    let mut rows = Rows::default();
    let sub = match c.json(request("subscription")).await {
        Ok(v) => v,
        Err(Failure::Cancelled) => return Err(Failure::Cancelled),
        Err(_) => {
            rows.partial = true;
            Value::Null
        }
    };
    let mut result = augment_credits(&credits, &sub)?;
    result.partial |= rows.partial;
    Ok(result)
}

pub(super) fn augment_credits(credits: &Value, sub: &Value) -> Result<Rows, Failure> {
    let reported = positive(&credits["usageUnitsConsumedThisBillingCycle"]);
    let left = positive(&credits["usageUnitsRemaining"]);
    let cap = positive(&credits["usageUnitsAvailable"])
        .filter(|n| *n > 0.)
        .or_else(|| {
            reported
                .zip(left)
                .map(|(n, l)| n + l)
                .filter(|n| *n > 0. && n.is_finite())
        });
    let used = reported.or_else(|| Some((cap? - left?).max(0.)));
    let display = match (used, cap, left) {
        (Some(n), Some(max), _) => format!("{n} / {max} credits"),
        (Some(n), None, _) => format!("{n} credits used"),
        (None, _, Some(n)) => format!("{n} credits remaining"),
        _ => return Err(Failure::Invalid),
    };
    let mut rows = Rows {
        plan: text(&sub["planName"]).map(str::to_owned),
        ..Default::default()
    };
    rows.add(Window {
        id: "credits".into(),
        name: "Credits".into(),
        unit: Some("credits".into()),
        used_percent: ratio(used, cap).map(|n| n.min(100.)),
        resets_at: date(&sub["billingPeriodEnd"]),
        display_value: Some(display),
        ..Default::default()
    });
    Ok(rows)
}

async fn codebuff(c: &Client<'_>) -> Result<Rows, Failure> {
    let token = c.credential()?;
    let root = c
        .json(
            c.post("https://www.codebuff.com/api/v1/usage")
                .bearer_auth(token)
                .json(&json!({"fingerprintId":"codexbar-usage"})),
        )
        .await?;
    let mut rows = Rows::default();
    let used = positive(&root["usage"]).or_else(|| positive(&root["used"]));
    let cap = positive(&root["quota"]).or_else(|| positive(&root["limit"]));
    let remaining = positive(&root["remainingBalance"]).or_else(|| positive(&root["remaining"]));
    if let Some(n) = used {
        rows.add(Window {
            id: "credits".into(),
            name: "Credits".into(),
            used_percent: ratio(used, cap),
            resets_at: wire_date(field(&root, &["next_quota_reset", "nextQuotaReset"])),
            unit: Some("credits".into()),
            display_value: Some(cap.map_or_else(
                || format!("{n} credits used"),
                |v| format!("{n} / {v} credits"),
            )),
            ..Default::default()
        });
    }
    rows.amount("remaining", "Credits remaining", remaining, "credits");
    if !rows.windows.is_empty()
        && let Some(enabled) = field(&root, &["autoTopupEnabled", "auto_topup_enabled"]).as_bool()
    {
        rows.description(
            "auto-topup",
            "Automatic top-up",
            if enabled { "On" } else { "Off" },
        );
    }
    if c.setting("include_subscription") != Some("false") {
        match c
            .json(
                c.get("https://www.codebuff.com/api/user/subscription")
                    .bearer_auth(token),
            )
            .await
        {
            Ok(sub) => {
                let quota = &sub["rateLimit"];
                let cap = positive(&quota["weeklyLimit"]).or_else(|| positive(&quota["limit"]));
                let used = positive(&quota["weeklyUsed"]).or_else(|| positive(&quota["used"]));
                rows.percent(
                    "weekly",
                    "Weekly limit",
                    ratio(used, cap),
                    date(&quota["weeklyResetsAt"]),
                    10080,
                );
                rows.plan = text(&sub["subscription"]["displayName"])
                    .or_else(|| text(&sub["displayName"]))
                    .map(str::to_owned);
            }
            Err(Failure::Cancelled) => return Err(Failure::Cancelled),
            Err(_) => rows.partial = true,
        }
    }
    Ok(rows)
}

async fn amp(c: &Client<'_>) -> Result<Rows, Failure> {
    let body = json!({"method":"userDisplayBalanceInfo","params":{}});
    let root = c
        .json(
            c.post("https://ampcode.com/api/internal?userDisplayBalanceInfo")
                .bearer_auth(c.credential()?)
                .json(&body),
        )
        .await?;
    if root["ok"] != true {
        return Err(Failure::Invalid);
    }
    let raw = root["result"]["displayText"]
        .as_str()
        .filter(|s| s.len() <= 131_072)
        .ok_or(Failure::Invalid)?;
    amp_report(raw, c.now)
}

pub(super) fn amp_report(raw: &str, now: jiff::Timestamp) -> Result<Rows, Failure> {
    let clean = Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]")
        .unwrap()
        .replace_all(raw, "")
        .replace("**", "")
        .replace(',', "");
    let mut rows = Rows::default();
    let match_pair = |pattern: &str| -> Option<(f64, f64)> {
        let values = Regex::new(pattern).ok()?.captures(&clean)?;
        Some((values[1].parse().ok()?, values[2].parse().ok()?))
    };
    for (id, name, unit, re) in [
        (
            "agent",
            "Agent usage",
            "USD",
            r"(?i)agent\s+usage\s+\$([0-9.]+)\s+of\s+\$([0-9.]+)\s+remaining",
        ),
        (
            "orb",
            "Orb hours",
            "hours",
            r"(?i)orb\s+usage\s+([0-9.]+)h\s+of\s+([0-9.]+)h",
        ),
        (
            "free",
            "Amp Free",
            "USD",
            r"(?im)^\s*Amp Free:\s*\$?([0-9.]+)\s*/\s*\$?([0-9.]+)\s+remaining",
        ),
    ] {
        if let Some((left, total)) =
            match_pair(re).filter(|(l, t)| l.is_finite() && t.is_finite() && *t > 0.)
        {
            rows.add(Window {
                id: id.into(),
                name: name.into(),
                used_percent: ratio(Some((total - left).max(0.)), Some(total)),
                unit: Some(unit.into()),
                display_value: Some(format!("{left:.2} / {total:.2} {unit} remaining")),
                ..Default::default()
            });
        }
    }
    if let Some((other, orb)) =
        match_pair(r"(?i)([0-9.]+)\s*%\s+other usage and\s+([0-9.]+)\s*%\s+orb usage remaining")
    {
        if other.is_finite() && !rows.windows.iter().any(|row| row.id == "agent") {
            rows.percent(
                "other",
                "Other usage",
                Some(100. - other.clamp(0., 100.)),
                None,
                0,
            );
        }
        if orb.is_finite() && !rows.windows.iter().any(|row| row.id == "orb") {
            rows.percent(
                "orb",
                "Orb usage",
                Some(100. - orb.clamp(0., 100.)),
                None,
                0,
            );
        }
    }
    if let Some(row) = Regex::new(r"(?im)^\s*Amp Free:\s*([0-9.]+)\s*%\s+remaining")
        .unwrap()
        .captures(&clean)
        && let Ok(n) = row[1].parse::<f64>()
        && n.is_finite()
        && !rows.windows.iter().any(|w| w.id == "free")
    {
        rows.percent(
            "free",
            "Amp Free",
            Some(100. - n.clamp(0., 100.)),
            None,
            1440,
        );
    }
    let balances =
        Regex::new(r"(?im)^\s*(Individual credits|Workspace [^\n:]+):\s*\$?([0-9.]+)\s+remaining")
            .unwrap();
    for row in balances.captures_iter(&clean) {
        let individual = row[1].eq_ignore_ascii_case("Individual credits");
        let (key, label) = if individual {
            ("credits", "Individual credits")
        } else {
            ("workspace", row[1].trim())
        };
        rows.amount(key, label, row[2].parse().ok(), "USD");
    }
    usage::amp_subscription(&mut rows, &clean, now);
    Ok(rows)
}

async fn kilo(c: &Client<'_>) -> Result<Rows, Failure> {
    const ENDPOINT: &str = concat!(
        "https://app.kilo.ai/api/trpc/",
        "user.getCreditBlocks,kiloPass.getState,user.getAutoTopUpPaymentMethod?batch=1"
    );
    let input = r#"{"0":{"json":null},"1":{"json":null},"2":{"json":null}}"#;
    let mut req = c
        .get(ENDPOINT)
        .query(&[("input", input)])
        .bearer_auth(c.credential()?);
    if let Some(org) = c.setting("organization_id") {
        req = req.header("X-KILOCODE-ORGANIZATIONID", identifier(org)?);
    }
    let root = c.json(req).await?;
    let payload = |index: usize| -> Result<&Value, Failure> {
        let entry = if root.is_array() {
            &root[index]
        } else if index == 0 && root["result"].is_object() {
            &root
        } else {
            &root[index.to_string()]
        };
        if entry["error"].is_object() {
            let err = entry["error"].to_string().to_ascii_lowercase();
            return Err(if err.contains("unauthorized") {
                Failure::NeedsAuth
            } else if err.contains("forbidden") {
                Failure::AccessDenied
            } else {
                Failure::Invalid
            });
        }
        let result = &entry["result"];
        let data = result.get("data").unwrap_or(result);
        Ok(data.get("json").unwrap_or(data))
    };
    let credits = payload(0)?;
    let pass = payload(1)?;
    let sub = pass.get("subscription").unwrap_or(pass);
    let mut rows = Rows {
        plan: text(&sub["tier"])
            .or_else(|| text(&pass["planName"]))
            .map(str::to_owned),
        ..Default::default()
    };
    let money = |v: &Value, key: &str| {
        positive(&v[format!("{key}Cents")])
            .map(|n| n / 100.)
            .or_else(|| positive(&v[format!("{key}_mUsd")]).map(|n| n / 1e6))
            .or_else(|| positive(&v[key]))
    };
    let bonus = positive(&sub["currentPeriodBonusCreditsUsd"]).or_else(|| money(pass, "bonus"));
    let spent = positive(&sub["currentPeriodUsageUsd"]).or_else(|| {
        ["used", "spent", "consumed", "usage"]
            .iter()
            .find_map(|s| money(pass, s))
    });
    let cap = positive(&sub["currentPeriodBaseCreditsUsd"])
        .map(|n| n + bonus.unwrap_or_default())
        .or_else(|| {
            ["amount", "total", "limit", "included", "creditsTotal"]
                .iter()
                .find_map(|s| money(pass, s))
        });
    let left = ["remaining", "available", "balance"]
        .iter()
        .find_map(|s| money(pass, s));
    let cap = cap.or_else(|| Some(spent? + left?));
    let spent = spent.or_else(|| Some(cap? - left?));
    let reset = ["nextBillingAt", "nextRenewalAt", "renewsAt", "renewAt"]
        .iter()
        .find_map(|key| date(&sub[*key]));
    // Kilo explicitly presents a zero total as exhausted. A missing
    // total carries no percentage and remains a balance-only reading.
    let utilization = |n: f64, cap: f64| {
        if cap == 0. {
            Some(100.)
        } else {
            ratio(Some(n.max(0.)), Some(cap)).map(|p| p.min(100.))
        }
    };
    if let Some((spent, cap)) = spent.zip(cap).filter(|(n, t)| *n >= 0. && *t >= 0.) {
        rows.add(Window {
            id: "pass".into(),
            name: "Kilo Pass".into(),
            unit: Some("USD".into()),
            used_percent: utilization(spent, cap),
            resets_at: reset,
            display_value: Some(format!("{spent:.2} / {cap:.2} USD used")),
            ..Default::default()
        });
    }
    let blocks = list(&credits["creditBlocks"]);
    let (total, left) = if !blocks.is_empty() {
        let sum = |field: &str| {
            blocks
                .iter()
                .map(|v| positive(&v[field]))
                .sum::<Option<f64>>()
                .map(|n| n / 1e6)
        };
        (sum("amount_mUsd"), sum("balance_mUsd"))
    } else {
        let block = list(&credits["blocks"]).first().unwrap_or(credits);
        let t = positive(&block["totalCredits"]).or_else(|| money(block, "total"));
        let l = positive(&block["remainingCredits"])
            .or_else(|| money(block, "remaining"))
            .or_else(|| money(block, "totalBalance"));
        (t, l)
    };
    if let Some(left) = left {
        rows.add(Window {
            id: "credits".into(),
            name: "Credit balance".into(),
            unit: Some("USD".into()),
            used_percent: total.and_then(|n| utilization(n - left, n)),
            display_value: Some(format!("{left:.2} USD remaining")),
            ..Default::default()
        });
    }
    rows.amount("bonus", "Pass bonus", bonus.filter(|n| *n > 0.), "USD");
    if rows
        .windows
        .iter()
        .any(|w| w.id == "credits" && w.used_percent.is_some())
    {
        rows.headline = Some("credits".into());
        rows.windows.sort_by_key(|w| w.id != "credits");
    }
    match payload(2) {
        Ok(settings) => {
            let enabled = field(settings, &["enabled", "isEnabled", "active"])
                .as_bool()
                .or_else(|| credits["autoTopUpEnabled"].as_bool());
            if let Some(enabled) = enabled {
                rows.description(
                    "auto-top-up",
                    "Automatic top-up",
                    if enabled { "Enabled" } else { "Disabled" },
                );
            }
        }
        Err(_) => rows.partial = true,
    }
    Ok(rows)
}
