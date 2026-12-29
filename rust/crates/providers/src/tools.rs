//! The original dedicated tool adapters. All network destinations here are
//! first-party service origins. Local Ollama never receives a cloud key.
use crate::{
    Failure,
    http::{Client, identifier, key},
    value::*,
};
use coderim_contracts::{Profile, Window};
use jiff::{ToSpan, tz::TimeZone};
use serde_json::Value;

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    match c.id() {
        "ollama-local" => local(&c.json(c.get("http://127.0.0.1:11434/api/ps")).await?),
        "ollama" => {
            let env = c.ollama_env.as_deref().filter(|v| !v.trim().is_empty());
            let saved = c.setting("api_key");
            let chosen = if c.request.profile == Profile::Mac {
                env.or(saved)
            } else {
                saved.or(env)
            };
            let credential = key(chosen.ok_or(Failure::NeedsAuth)?.trim())?;
            let root = c
                .json(
                    c.get("https://ollama.com/api/usage")
                        .bearer_auth(credential),
                )
                .await?;
            cloud(&root, c.request.profile)
        }
        "gemini" | "gemini-cli" => crate::google::read(c).await,
        "commandcode" => command_code(c).await,
        "glm" => glm_monitor(c).await,
        _ => {
            let token = c.credential()?;
            let request = match c.id() {
                "copilot" => c
                    .get("https://api.github.com/copilot_internal/user")
                    .bearer_auth(token)
                    .header("X-GitHub-Api-Version", "2022-11-28"),
                "opencode" => c
                    .get("https://opencode.ai/zen/go/v1/usage")
                    .bearer_auth(token),
                "cursor" => c
                    .get("https://cursor.com/api/usage-summary")
                    .header("cookie", token),
                "grok" => c
                    .get("https://cli-chat-proxy.grok.com/v1/billing?format=credits")
                    .bearer_auth(token)
                    .header("X-XAI-Token-Auth", "xai-grok-cli"),
                _ => return Err(Failure::Unsupported),
            };
            let root = c.json(request).await?;
            match c.id() {
                "copilot" => copilot(&root),
                "opencode" => opencode(&root),
                "cursor" => cursor(&root, c.request.profile),
                "grok" => grok(&root),
                _ => Err(Failure::Unsupported),
            }
        }
    }
}

fn local(root: &Value) -> Result<Rows, Failure> {
    let models = root["models"].as_array().ok_or(Failure::Invalid)?;
    let mut rows = Rows::default();
    rows.add(Window {
        id: "loaded".into(),
        name: "Loaded models".into(),
        used_count: Some(models.len() as i64),
        unit: Some("models".into()),
        ..Default::default()
    });
    // A daemon can report several runners of the same model. Its process
    // count is the raw list length. Show one resident-size row per name.
    let mut names = std::collections::BTreeMap::new();
    for model in models {
        let Some(name) = text(&model["name"]).or_else(|| text(&model["model"])) else {
            rows.partial = true;
            continue;
        };
        let Some(size) = ["size", "size_vram"]
            .iter()
            .filter_map(|k| positive(&model[*k]))
            .max_by(f64::total_cmp)
        else {
            continue;
        };
        let largest = names.entry(name).or_insert(0_f64);
        *largest = largest.max(size);
    }
    for (name, size) in names {
        rows.add(Window {
            id: format!("model.{name}"),
            name: name.into(),
            unit: Some("MB".into()),
            display_value: Some(format!("{:.0} MB", size / 1048576.)),
            ..Default::default()
        });
    }
    Ok(rows)
}

fn cloud(root: &Value, profile: Profile) -> Result<Rows, Failure> {
    let limits = root["limits"].as_object().ok_or(Failure::Invalid)?;
    let mut rows = Rows::default();
    let keys = if profile == Profile::Mac {
        ["monthly", "session", "weekly"]
    } else {
        ["monthly", "weekly", "session"]
    };
    for key in keys {
        let Some(limit) = limits.get(key) else {
            continue;
        };
        let label = match key {
            "monthly" => "Monthly usage",
            "session" => "Session usage",
            _ => "Weekly usage",
        };
        if let Some(fraction) = number(&limit["usage"]).filter(|n| *n >= 0.) {
            rows.percent(key, label, Some(fraction * 100.), None, 0);
            if rows.headline.is_none() || key == "weekly" && profile == Profile::Mac {
                rows.headline = Some(key.into());
            }
        }
        for model in list(&limit["models"]) {
            if let (Some(name), Some(n)) = (text(&model["name"]), count(&model["request_count"])) {
                rows.add(Window {
                    id: format!("{key}.{name}"),
                    name: name.into(),
                    used_count: Some(n),
                    unit: Some("requests".into()),
                    ..Default::default()
                });
            }
        }
    }
    Ok(rows)
}

fn opencode(root: &Value) -> Result<Rows, Failure> {
    let usage = root["usage"].as_object().ok_or(Failure::Invalid)?;
    let mut rows = Rows {
        plan: Some("Go".into()),
        ..Default::default()
    };
    for (key, label, minutes) in [
        ("rolling", "5h limit", 300),
        ("weekly", "Weekly limit", 10080),
        ("monthly", "Monthly limit", 0),
    ] {
        let Some(window) = usage.get(key) else {
            continue;
        };
        let end = date(&window["resetsAt"]);
        let minutes = if key == "monthly" {
            let start = end
                .and_then(|t| t.to_zoned(TimeZone::UTC).checked_sub(1.month()).ok())
                .map(|z| z.timestamp());
            duration(start, end)
        } else {
            minutes
        };
        rows.percent(key, label, number(&window["percent"]), end, minutes);
    }
    Ok(rows)
}

fn copilot_reset(value: &Value) -> Option<jiff::Timestamp> {
    date(value).or_else(|| {
        let day = text(value)?.parse::<jiff::civil::Date>().ok()?;
        Some(day.to_zoned(TimeZone::UTC).ok()?.timestamp())
    })
}

/// A reset at a non-calendar boundary is insufficient evidence of a
/// monthly quota. In particular do not assume every month lasts 30 days.
fn monthly_minutes(reset: Option<jiff::Timestamp>) -> i64 {
    let Some(end) = reset.map(|t| t.to_zoned(TimeZone::UTC)) else {
        return 0;
    };
    if end.day() != 1 || end.time() != jiff::civil::Time::MIN {
        return 0;
    }
    let start = end.checked_sub(1.month()).ok().map(|z| z.timestamp());
    duration(start, reset)
}

fn copilot(root: &Value) -> Result<Rows, Failure> {
    let quotas = root["quota_snapshots"]
        .as_object()
        .ok_or(Failure::Invalid)?;
    let mut rows = Rows {
        plan: text(&root["copilot_plan"]).map(str::to_owned),
        ..Default::default()
    };
    let mut keys = quotas.keys().collect::<Vec<_>>();
    keys.sort_by_key(|name| *name != "premium_interactions");
    for name in keys {
        let q = &quotas[name];
        if q["unlimited"].as_bool() == Some(true) {
            continue;
        }
        let total = positive(&q["entitlement"]);
        if total == Some(0.) {
            continue;
        }
        let used = positive(&q["used"]);
        let remaining = positive(&q["remaining"]);
        let percent = ratio(used.or_else(|| Some((total? - remaining?).max(0.))), total);
        let reset = ["reset_date", "reset_at", "resets_at", "quota_reset_at"]
            .iter()
            .find_map(|key| copilot_reset(&q[*key]))
            .or_else(|| copilot_reset(&root["quota_reset_date_utc"]))
            .or_else(|| copilot_reset(&root["quota_reset_date"]));
        rows.add(Window {
            id: name.into(),
            name: name.replace('_', " "),
            used_percent: percent,
            resets_at: reset,
            duration_minutes: if percent.is_some() {
                monthly_minutes(reset)
            } else {
                0
            },
            used_count: count(&q["used"]),
            remaining_count: count(&q["remaining"]),
            unit: Some("requests".into()),
            ..Default::default()
        });
    }
    Ok(rows)
}

pub(super) fn cursor(root: &Value, profile: Profile) -> Result<Rows, Failure> {
    let usage = &root["individualUsage"];
    if !usage.is_object() && !root["teamUsage"].is_object() && root["isUnlimited"] != true {
        return Err(Failure::Invalid);
    }
    let mut rows = Rows {
        plan: text(&root["membershipType"]).map(str::to_owned),
        ..Default::default()
    };
    let reset = date(&root["billingCycleEnd"]);
    let minutes = duration(date(&root["billingCycleStart"]), reset);
    let included = &usage["plan"];
    rows.percent(
        "auto",
        "Auto usage",
        number(&included["autoPercentUsed"]),
        reset,
        minutes,
    );
    rows.percent(
        "api",
        "API usage",
        number(&included["apiPercentUsed"]).filter(|n| *n > 0.),
        reset,
        minutes,
    );
    for (key, name, bucket) in [
        ("on_demand", "On demand", &usage["onDemand"]),
        ("included", "Included usage", &usage["overall"]),
        (
            "team_on_demand",
            "Team on demand",
            &root["teamUsage"]["onDemand"],
        ),
    ] {
        if key == "included" && !rows.windows.is_empty() || bucket["enabled"] != true {
            continue;
        }
        let used = number(&bucket["used"]);
        let limit = number(&bucket["limit"]);
        if key == "team_on_demand" && profile == Profile::Mac && used == Some(0.) {
            continue;
        }
        if let Some(percent) = ratio(used, limit) {
            // Cursor reports spend in cents. Keep the original unit and
            // percentage when the plan provides both pieces.
            rows.add(Window {
                id: key.into(),
                name: name.into(),
                used_percent: Some(percent),
                resets_at: reset,
                duration_minutes: minutes,
                unit: Some("USD".into()),
                display_value: used.map(|n| amount(n / 100., "USD")),
                ..Default::default()
            });
        }
    }
    if rows.windows.is_empty() && root["isUnlimited"] == true {
        rows.add(Window {
            id: "unlimited".into(),
            name: "Plan".into(),
            display_value: Some("Unlimited".into()),
            ..Window::default()
        });
    }
    Ok(rows)
}

pub(super) fn grok(root: &Value) -> Result<Rows, Failure> {
    let config = &root["config"];
    if !config.is_object() {
        return Err(Failure::Invalid);
    }
    let period = &config["currentPeriod"];
    // Never combine the start of a calendar ledger with the end of a weekly
    // allowance. Those values describe different periods.
    let (start, end) = match date(&period["end"]) {
        Some(end) => (date(&period["start"]), Some(end)),
        None => (
            date(&config["billingPeriodStart"]),
            date(&config["billingPeriodEnd"]),
        ),
    };
    let minutes = duration(start, end);
    let mut rows = Rows::default();
    let label = |product: &str| {
        let mut name = String::new();
        for ch in product.chars() {
            if ch.is_uppercase() && !name.is_empty() && !name.ends_with(' ') {
                name.push(' ');
            }
            name.push(ch);
        }
        name
    };
    let products = list(&config["productUsage"]);
    let headline = products
        .first()
        .and_then(|p| text(&p["product"]))
        .map(label);
    rows.percent(
        "credits",
        headline.as_deref().unwrap_or("Grok Build"),
        number(&config["creditUsagePercent"]),
        end,
        minutes,
    );
    if rows.windows.is_empty() {
        for product in products {
            let name = text(&product["product"]).unwrap_or("Usage");
            let id = if rows.windows.is_empty() {
                "credits"
            } else {
                name
            };
            rows.percent(
                id,
                &label(name),
                number(&product["usagePercent"]),
                end,
                minutes,
            );
        }
    }
    if rows.windows.is_empty() && text(&period["type"]).is_some_and(|s| s.contains("WEEKLY")) {
        rows.percent("credits", "Weekly limit", Some(0.), end, minutes);
    }
    Ok(rows)
}

pub(super) fn glm(root: &Value) -> Result<Rows, Failure> {
    if let Some(code) = integer(&root["code"]).filter(|n| *n != 200) {
        return Err(failure_code(u16::try_from(code).unwrap_or(0)));
    }
    if root["success"] == false {
        return Err(Failure::Invalid);
    }
    let limits = root["data"]["limits"].as_array().ok_or(Failure::Invalid)?;
    let mut rows = Rows {
        plan: text(&root["data"]["level"]).map(str::to_owned),
        ..Default::default()
    };
    for item in limits {
        let (n, unit) = (
            integer(&item["number"]).unwrap_or(0),
            integer(&item["unit"]),
        );
        let kind = text(&item["type"]);
        let (label, minutes) = match (kind, unit) {
            (Some("TIME_LIMIT"), _) => ("MCP (1 month)".into(), 0),
            (_, Some(3)) => (format!("{n} hours"), n.saturating_mul(60)),
            (_, Some(6)) => (format!("{n} weeks"), n.saturating_mul(10080)),
            _ => ("Usage".into(), 0),
        };
        let tokens = if kind == Some("TOKENS_LIMIT") {
            count(&item["currentValue"])
        } else {
            None
        };
        rows.add(Window {
            id: label.clone(),
            name: if n == 1 && kind != Some("TIME_LIMIT") {
                label.trim_end_matches('s').to_owned()
            } else {
                label
            },
            used_count: tokens,
            unit: tokens.map(|_| "tokens".into()),
            duration_minutes: minutes.clamp(0, i64::from(i32::MAX)),
            resets_at: number(&item["nextResetTime"]).and_then(|n| epoch(n / 1000.)),
            used_percent: number(&item["percentage"]),
            ..Default::default()
        });
    }
    rows.windows.sort_by_key(|w| match w.duration_minutes {
        300 => 0,
        1..=10079 => 1,
        10080 => 2,
        10081.. => 3,
        _ if w.id == "MCP (1 month)" => 4,
        _ => 5,
    });
    Ok(rows)
}

async fn command_code(c: &Client<'_>) -> Result<Rows, Failure> {
    let auth = c.required("api_key")?;
    let request = |path: &str| {
        c.get(format!("https://api.commandcode.ai/alpha/{path}"))
            .bearer_auth(auth)
            .header("User-Agent", "command-code-desktop")
            .header("x-command-code-version", "desktop")
    };
    let who = c.json(request("whoami")).await?;
    let org = c
        .setting("organization_id")
        .or_else(|| text(&who["org"]["id"]))
        .map(identifier)
        .transpose()?;
    let billing = |path: &str| {
        let builder = request(path);
        if let Some(org) = org {
            builder.query(&[("orgId", org)])
        } else {
            builder
        }
    };
    let credits = c.json(billing("billing/credits")).await?;
    let subscription = c.json(billing("billing/subscriptions")).await?;
    let subscription = subscription
        .get("data")
        .filter(|v| v.is_object())
        .unwrap_or(&subscription);
    let mut usage = billing("usage/summary");
    if let Some(since) = date(&subscription["currentPeriodStart"]) {
        usage = usage.query(&[("since", since.to_string())]);
    }
    let usage = c.json(usage).await?;
    let spent = positive(&usage["totalCost"]);
    let remaining = positive(&credits["credits"]["monthlyCredits"]);
    let mut rows = Rows {
        plan: text(&subscription["planId"]).map(|s| {
            if s.to_ascii_lowercase().contains("goat") {
                "GOAT".into()
            } else {
                s.into()
            }
        }),
        ..Default::default()
    };
    if let Some((used, left)) = spent.zip(remaining) {
        rows.percent(
            "monthly",
            "Monthly limit",
            ratio(Some(used), Some(used + left)),
            date(&subscription["currentPeriodEnd"]),
            0,
        );
    } else {
        rows.amount("credits", "Remaining credits", remaining, "credits");
    }
    for (key, name, minutes) in [
        ("fiveHour", "5h limit", 300),
        ("weekly", "Weekly limit", 10080),
    ] {
        let window = &credits["windowLimits"][key];
        rows.percent(
            key,
            name,
            ratio(positive(&window["used"]), positive(&window["cap"])),
            date(&window["resetAt"]),
            minutes,
        );
    }
    Ok(rows)
}

async fn glm_monitor(c: &Client<'_>) -> Result<Rows, Failure> {
    let token = c.credential()?;
    let base = match c.setting("region").unwrap_or("international") {
        "cn" | "china" | "bigmodel-cn" => "https://open.bigmodel.cn",
        "intl" | "global" | "international" => "https://api.z.ai",
        _ => return Err(Failure::Invalid),
    };
    let organization = c.setting("organization_id").map(identifier).transpose()?;
    let project = c.setting("project_id").map(identifier).transpose()?;
    if organization.is_some() != project.is_some() {
        return Err(Failure::Invalid);
    }
    let request = |path: &str, kind: u8| {
        let get = c
            .get(format!("{base}/api/monitor/usage/{path}"))
            .header("authorization", token);
        if let Some((org, id)) = organization.zip(project) {
            get.header("Bigmodel-Organization", org)
                .header("Bigmodel-Project", id)
                .query(&[("type", kind)])
        } else {
            get
        }
    };
    let mut rows = glm(&c.json(request("quota/limit", 2)).await?)?;
    let timeout = std::time::Duration::from_secs(3);
    if base == "https://open.bigmodel.cn" {
        let balance = c
            .get("https://www.bigmodel.cn/api/biz/account/query-customer-account-report")
            .header("authorization", token)
            .timeout(timeout);
        if let Ok(root) = c.json(balance).await
            && root["success"] == true
        {
            rows.amount(
                "balance",
                "Account balance",
                decimal(field(&root["data"], &["availableBalance", "balance"])),
                "CNY",
            );
        }
    }
    let now = c.now.to_zoned(TimeZone::system());
    for (days, key, title) in [
        (1, "hourly", "Hourly tokens"),
        (30, "daily", "Daily tokens"),
    ] {
        let start = now
            .date()
            .checked_sub(days.days())
            .map_err(|_| Failure::Invalid)?;
        let end = now.strftime("%Y-%m-%d %H:59:59").to_string();
        let req = request("model-usage", 3)
            .query(&[("startTime", format!("{start} 00:00:00")), ("endTime", end)])
            .timeout(timeout);
        let root = match c.json(req).await {
            Ok(root) if root["success"] == true && root["code"] == 200 => root,
            Err(Failure::Cancelled) => return Err(Failure::Cancelled),
            _ => continue,
        };
        let mut total = 0_i64;
        for model in list(&root["data"]["modelDataList"]) {
            for n in list(&model["tokensUsage"]).iter().filter_map(count) {
                total = total.checked_add(n).ok_or(Failure::Invalid)?;
            }
        }
        if total > 0 {
            rows.add(Window {
                id: key.into(),
                name: title.into(),
                used_count: Some(total),
                unit: Some("tokens".into()),
                ..Default::default()
            });
        }
    }
    Ok(rows)
}
