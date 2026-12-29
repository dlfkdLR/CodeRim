//! Account allowances and workspace-scoped usage. All authentication is
//! explicit, supplied for the selected account and destination by the app.
use crate::{
    Failure,
    http::{Client, identifier},
    value::*,
};
use coderim_contracts::Window;
use jiff::{civil::DateTime, tz::TimeZone};
use serde_json::{Value, json};

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let credential = c.credential()?;
    match c.id() {
        "zoommate" => zoommate::read(c, credential).await,
        "abacus" => abacus(c, credential).await,
        "notion" => notion(c, credential).await,
        "mimo" => mimo(c, credential).await,
        "stepfun" => stepfun(c, credential).await,
        "longcat" => longcat(c, credential).await,
        _ => Err(Failure::Unsupported),
    }
}

pub(super) fn optional(result: Result<Value, Failure>, rows: &mut Rows) -> Result<Value, Failure> {
    match result {
        Ok(v) => Ok(v),
        Err(Failure::Unavailable | Failure::Invalid) => {
            rows.partial = true;
            Ok(Value::Null)
        }
        Err(e) => Err(e),
    }
}

pub(super) fn currency(v: &Value) -> Option<String> {
    text(v)
        .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphabetic()))
        .map(str::to_ascii_uppercase)
}

mod zoommate;

async fn abacus(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    let root = c
        .json(
            c.get("https://apps.abacus.ai/api/_getOrganizationComputePoints")
                .header("cookie", auth),
        )
        .await?;
    if root["success"] != true {
        return Err(Failure::Invalid);
    }
    let total = positive(&root["result"]["totalComputePoints"]).ok_or(Failure::Invalid)?;
    let left = positive(&root["result"]["computePointsLeft"]).ok_or(Failure::Invalid)?;
    let mut rows = Rows::default();
    let info = optional(
        c.json(
            c.post("https://apps.abacus.ai/api/_getBillingInfo")
                .header("cookie", auth)
                .json(&json!({})),
        )
        .await,
        &mut rows,
    )?;
    let billing = info
        .get("result")
        .filter(|_| info["success"] == true)
        .unwrap_or(&Value::Null);
    rows.partial |= billing.is_null();
    rows.plan = text(&billing["currentTier"]).map(str::to_owned);
    rows.add(Window {
        id: "credits".into(),
        name: "Compute credits".into(),
        used_percent: ratio(Some((total - left).max(0.)), Some(total)),
        resets_at: wire_date(&billing["nextBillingDate"]),
        unit: Some("credits".into()),
        display_value: Some(format!("{left:.0} / {total:.0} credits remaining")),
        ..Default::default()
    });
    Ok(rows)
}

fn ack(v: &Value) -> Result<(), Failure> {
    match count(&v["code"]) {
        Some(401 | 403) => Err(Failure::NeedsAuth),
        Some(429) => Err(Failure::RateLimited),
        Some(0) => Ok(()),
        _ => Err(Failure::Invalid),
    }
}

// Keep only the fields covered by this account authorization. Reject an
// incomplete or ambiguous selection before issuing the first request.
fn scope_header(auth: &str, required: &[&str], optional: &[&str]) -> Result<String, Failure> {
    let mut names = std::collections::BTreeSet::new();
    let mut result = vec![];
    for pair in auth.split(';').map(str::trim) {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        if !(required.contains(&k) || optional.contains(&k)) {
            continue;
        }
        if v.trim().is_empty() || !names.insert(k) {
            return Err(Failure::NeedsAuth);
        }
        result.push(pair);
    }
    if required.iter().any(|k| !names.contains(k)) {
        return Err(Failure::NeedsAuth);
    }
    Ok(result.join("; "))
}

async fn mimo(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    let auth = scope_header(
        auth,
        &["userId", "api-platform_serviceToken"],
        &["api-platform_ph", "api-platform_slh"],
    )?;
    let get = |path: &str| {
        c.get(format!("https://platform.xiaomimimo.com/api/v1/{path}"))
            .header("cookie", &auth)
            .header("x-timeZone", "UTC+00:00")
            .header("origin", "https://platform.xiaomimimo.com")
            .header(
                "referer",
                "https://platform.xiaomimimo.com/#/console/balance",
            )
    };
    let root = c.json(get("balance")).await?;
    ack(&root)?;
    let data = &root["data"];
    let currency = currency(&data["currency"]).ok_or(Failure::Invalid)?;
    let balance = decimal(&data["balance"]).ok_or(Failure::Invalid)?;
    let mut rows = Rows::default();
    let detail = optional(
        c.json(get("tokenPlan/detail"))
            .await
            .and_then(|v| ack(&v).map(|_| v)),
        &mut rows,
    )?;
    let usage = optional(
        c.json(get("tokenPlan/usage"))
            .await
            .and_then(|v| ack(&v).map(|_| v)),
        &mut rows,
    )?;
    let detail = &detail["data"];
    rows.plan = text(&detail["planCode"]).map(str::to_owned);
    let end = wire_date(&detail["currentPeriodEnd"]).or_else(|| {
        text(&detail["currentPeriodEnd"])?
            .parse::<DateTime>()
            .ok()?
            .to_zoned(TimeZone::UTC)
            .ok()
            .map(|z| z.timestamp())
    });
    for item in list(&usage["data"]["monthUsage"]["items"]) {
        if let (Some(limit), Some(used)) = (
            positive(&item["limit"]).filter(|n| *n > 0.),
            positive(&item["used"]),
        ) {
            let percent = positive(&item["percent"])
                .filter(|n| *n <= 1.)
                .map(|n| n * 100.)
                .or_else(|| ratio(Some(used), Some(limit)));
            rows.add(Window {
                id: format!("credits.{}", rows.windows.len()),
                name: text(&item["name"]).unwrap_or("Monthly credits").into(),
                used_percent: percent,
                resets_at: end,
                unit: Some("credits".into()),
                display_value: Some(format!("{used:.0} / {limit:.0} credits")),
                ..Default::default()
            });
        }
    }
    rows.amount("balance", "Available balance", Some(balance), &currency);
    rows.amount(
        "cash",
        "Cash balance",
        decimal(&data["cashBalance"]),
        &currency,
    );
    rows.amount(
        "gift",
        "Gift balance",
        decimal(&data["giftBalance"]),
        &currency,
    );
    Ok(rows)
}

async fn stepfun(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    if auth.contains([';', ',', ' ']) {
        return Err(Failure::NeedsAuth);
    }
    let device = identifier(c.required("device_id")?)?;
    let post = |method: &str| {
        c.post(format!(
            "https://platform.stepfun.com/api/step.openapi.devcenter.Dashboard/{method}"
        ))
        .header("oasis-appid", "10300")
        .header("oasis-platform", "web")
        .header("oasis-webid", device)
        .header(
            "cookie",
            format!("Oasis-Token={auth}; Oasis-Webid={device}"),
        )
        .json(&json!({}))
    };
    let root = c.json(post("QueryStepPlanRateLimit")).await?;
    match count(&root["status"]) {
        Some(1) => (),
        Some(401 | 403) => return Err(Failure::NeedsAuth),
        _ => return Err(Failure::Invalid),
    }
    let mut rows = Rows::default();
    let five = wire_date(&root["five_hour_usage_reset_time"]);
    let week = wire_date(&root["weekly_usage_reset_time"]);
    let pct = |x: f64| {
        if (0.0..=1.).contains(&x) {
            Some((1. - x) * 100.)
        } else {
            None
        }
    };
    if five.is_none() && week.is_none() {
        let credit = &root["plan_credit_rate_limit"];
        let buckets = list(&credit["credit_buckets"]);
        let balance = buckets.iter().try_fold((0., 0.), |(left, total), b| {
            let n = positive(&b["credit_total"]).filter(|v| *v > 0.)?;
            let l = positive(&b["credit_residual"]).filter(|v| *v <= n)?;
            Some((left + l, total + n))
        });
        let remaining = balance
            .filter(|(_, t)| *t > 0.)
            .map(|(l, t)| l / t)
            .or_else(|| {
                positive(field(
                    credit,
                    &["subscription_credit_left_rate", "topup_credit_left_rate"],
                ))
            });
        rows.percent(
            "credits",
            "Monthly credits",
            remaining.and_then(pct),
            wire_date(&credit["subscription_credit_reset_time"]),
            0,
        );
    } else {
        for (id, label, reset, minutes) in [
            ("five_hour_usage_left_rate", "5h limit", five, 300),
            ("weekly_usage_left_rate", "Weekly limit", week, 10080),
        ] {
            rows.percent(id, label, positive(&root[id]).and_then(pct), reset, minutes);
        }
    }
    if rows.windows.is_empty() {
        return Err(Failure::Unavailable);
    }
    let status = optional(c.json(post("GetStepPlanStatus")).await, &mut rows)?;
    if count(&status["status"]) == Some(1) {
        rows.plan = text(&status["subscription"]["name"]).map(str::to_owned);
    } else {
        rows.partial = true;
    }
    Ok(rows)
}

fn longcat_data(mut v: Value) -> Result<Value, Failure> {
    if !v["code"].is_null() && count(&v["code"]) != Some(200) {
        ack(&v)?;
    }
    if v.get("data").is_some() {
        v = v["data"].take();
    }
    if !v.is_object() {
        return Err(Failure::Invalid);
    }
    Ok(v)
}

async fn longcat(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    let request = |path: &str, post: bool| {
        let url = format!("https://longcat.chat/api/{path}");
        let req = if post {
            c.post(url).json(&json!({}))
        } else {
            c.get(url)
        };
        req.header("cookie", auth)
            .header("Origin", "https://longcat.chat")
            .header("Referer", "https://longcat.chat/platform/usage")
    };
    longcat_data(c.json(request("v1/user-current", false)).await?)?;
    let mut rows = Rows::default();
    let packs = optional(
        c.json(request("pay/quota/metering/token-packs/summary", true))
            .await
            .and_then(longcat_data),
        &mut rows,
    )?;
    let lot = &packs["currentLot"];
    let active = text(&lot["status"]).is_some_and(|s| s.eq_ignore_ascii_case("active"))
        && count(&lot["totalToken"]).is_some_and(|n| n > 0);
    let (total, used, left) = if active {
        let total = count(&lot["totalToken"]).ok_or(Failure::Invalid)?;
        let used = count(&lot["consumedToken"]);
        rows.partial |= used.is_none();
        (total, used, used.map(|n| (total - n).max(0)))
    } else {
        let data = longcat_data(c.json(request("lc-platform/v1/tokenUsage", false)).await?)?;
        let usage = data.get("usage").filter(|v| v.is_object()).unwrap_or(&data);
        let total = count(&usage["totalToken"])
            .filter(|n| *n > 0)
            .ok_or(Failure::Invalid)?;
        let left = count(&usage["availableToken"]);
        let used = count(&usage["usedToken"])
            .or_else(|| left.map(|l| total - l))
            .filter(|n| *n >= 0)
            .ok_or(Failure::Invalid)?;
        (
            total,
            Some(used),
            Some(left.unwrap_or((total - used).max(0))),
        )
    };
    let row =
        |id: &str, name: &str, total: i64, used: Option<i64>, left: Option<i64>, end| Window {
            id: id.into(),
            name: name.into(),
            used_percent: ratio(used.map(|n| n as f64), Some(total as f64)),
            used_count: used,
            remaining_count: left,
            resets_at: end,
            unit: Some("tokens".into()),
            display_value: Some(left.map_or_else(
                || format!("{total} tokens allotted"),
                |n| format!("{n} / {total} tokens remaining"),
            )),
            ..Default::default()
        };
    rows.add(row("tokens", "Token quota", total, used, left, None));
    let fuel = optional(
        c.json(request("lc-platform/v1/pending-fuel-packages", false))
            .await
            .and_then(longcat_data),
        &mut rows,
    )?;
    if let (Some(total), Some(packs)) = (
        count(&fuel["totalQuota"]).filter(|n| *n > 0),
        fuel["list"].as_array(),
    ) {
        let left = (!packs.is_empty())
            .then(|| {
                packs.iter().try_fold(0_i64, |sum, item| {
                    sum.checked_add(count(&item["availableToken"])?)
                })
            })
            .flatten();
        rows.partial |= left.is_none();
        let end = packs
            .iter()
            .filter_map(|p| wire_date(&p["expireTime"]))
            .min();
        rows.add(row(
            "fuel",
            "Fuel packs",
            total,
            left.map(|n| (total - n).max(0)),
            left,
            end,
        ));
    }
    Ok(rows)
}

fn record(mut val: &Value) -> &Value {
    for _ in 0..2 {
        if val["value"].is_object() {
            val = &val["value"];
        }
    }
    val
}

fn select_workspace<'a>(
    root: &'a Value,
    preferred: Option<&str>,
) -> Result<(&'a str, &'a str, Option<&'a str>), Failure> {
    let accounts = root.as_object().ok_or(Failure::Invalid)?;
    let identified: Vec<_> = accounts
        .iter()
        .filter(|(id, acct)| text(&record(&acct["notion_user"][*id])["id"]) == Some(id.as_str()))
        .collect();
    let (user, acct) = match identified.as_slice() {
        [entry] => *entry,
        [] if accounts.len() == 1 => accounts.iter().next().ok_or(Failure::Invalid)?,
        _ => return Err(Failure::Invalid),
    };
    let spaces = acct["space"].as_object().ok_or(Failure::Invalid)?;
    let normalize = |s: &str| s.replace('-', "").to_ascii_lowercase();
    let mut selected = None;
    for (id, r) in spaces {
        let info = record(r);
        let space = text(&info["id"]).unwrap_or(id);
        let tier = text(&info["subscription_tier"]);
        if let Some(p) = preferred {
            if normalize(space) != normalize(p) {
                continue;
            }
            if selected.is_some() {
                return Err(Failure::Invalid);
            }
            selected = Some((space, tier));
        } else if matches!(
            tier.map(str::to_ascii_lowercase).as_deref(),
            Some("enterprise" | "business")
        ) {
            selected = Some((space, tier));
            break;
        } else if selected.is_none() {
            selected = Some((space, tier));
        }
    }
    let (space, tier) = selected.ok_or(Failure::AccessDenied)?;
    Ok((identifier(user)?, identifier(space)?, tier))
}

async fn notion(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    let auth = scope_header(auth, &["token_v2"], &[])?;
    let request = |method: &str| {
        c.post(format!("https://app.notion.com/api/v3/{method}"))
            .header("cookie", &auth)
            .header("Origin", "https://app.notion.com")
            .header("Referer", "https://app.notion.com/")
    };
    let accounts = c.json(request("getSpaces").json(&json!({}))).await?;
    let (user, space, tier) = select_workspace(&accounts, c.setting("workspace_id"))?;
    let root = c
        .json(
            request("getCreditRateLimitStatus")
                .header("x-notion-active-user-header", user)
                .json(&json!({"spaceId":space})),
        )
        .await?;
    let mut rows = Rows {
        plan: tier.map(str::to_owned),
        ..Default::default()
    };
    if root["status"] == "not_applicable" {
        rows.add(Window {
            id: "allowance".into(),
            name: "AI allowance".into(),
            unit: Some("status".into()),
            display_value: Some("Not applicable".into()),
            ..Default::default()
        });
        return Ok(rows);
    }
    let rolling = &root["window"];
    let billing = &root["billingPeriodWindow"];
    let interval = text(&rolling["window"]).and_then(|s| {
        let (n, suffix) = s.split_at_checked(s.len().checked_sub(1)?)?;
        let n = n
            .parse::<i64>()
            .ok()
            .filter(|v| (1..=100_000).contains(v))?;
        let multiplier = match suffix.to_ascii_lowercase().as_str() {
            "m" => 1,
            "h" => 60,
            "d" => 1440,
            "w" => 10080,
            _ => return None,
        };
        Some((s, n * multiplier))
    });
    // A workspace may switch the same displayed limit from a personal to a
    // shared pool. Treat that as a new subscription scope.
    c.request.record_principal(&[
        user,
        space,
        text(&rolling["scope"]).unwrap_or(""),
        text(&billing["scope"]).unwrap_or(""),
    ])?;
    let (label, minutes) = interval.unwrap_or(("Rolling allowance", 0));
    for (v, id, name, reset, duration) in [
        (
            rolling,
            "rolling",
            label,
            until(c.now, positive(&root["resetsInSeconds"])),
            minutes,
        ),
        (
            billing,
            "billing",
            "Billing period",
            wire_date(&billing["periodEndMs"]),
            0,
        ),
    ] {
        let (Some(used), Some(limit)) = (
            positive(&v["used"]),
            positive(&v["limit"]).filter(|n| *n > 0.),
        ) else {
            continue;
        };
        let scope = text(&v["scope"]).filter(|s| {
            matches!(
                *s,
                "user" | "space" | "workspace" | "organization" | "team" | "member"
            )
        });
        rows.add(Window {
            id: id.into(),
            name: scope.map_or_else(|| name.into(), |s| format!("{name} · {s}")),
            // Only the ring sweep is capped. Preserve reported overage.
            used_percent: ratio(Some(used), Some(limit)),
            resets_at: reset,
            duration_minutes: duration,
            unit: Some("credits".into()),
            display_value: Some(format!("{used:.2} / {limit:.2} credits")),
            ..Default::default()
        });
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notion_rejects_missing_or_ambiguous_account_instead_of_silently_switching() {
        let mut root = json!({"user":{"space":{"a":{"subscription_tier":"business"},"b":{"subscription_tier":"free"}}}});
        assert_eq!(
            select_workspace(&root, None),
            Ok(("user", "a", Some("business")))
        );
        assert_eq!(
            select_workspace(&root, Some("b")),
            Ok(("user", "b", Some("free")))
        );
        assert_eq!(
            select_workspace(&root, Some("c")),
            Err(Failure::AccessDenied)
        );
        root["other"] = json!({"space":{"c":{}}});
        assert_eq!(select_workspace(&root, Some("c")), Err(Failure::Invalid));
    }
}
