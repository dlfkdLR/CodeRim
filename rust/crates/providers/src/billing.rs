//! Billing APIs with subscription, spend and quota schemas.
use crate::supplement::optional_json;
use crate::{
    Failure,
    http::{Client, identifier},
    value::*,
};
use coderim_contracts::Window;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let token = c.credential()?;
    let at = |url: &str| c.get(url).bearer_auth(token);
    match c.id() {
        "elevenlabs" => {
            let root = c
                .json(
                    c.get("https://api.elevenlabs.io/v1/user/subscription")
                        .header("xi-api-key", token),
                )
                .await?;
            let mut rows = Rows {
                plan: text(&root["tier"]).map(str::to_owned),
                ..Default::default()
            };
            if let Some(status) =
                text(&root["status"]).filter(|s| !s.eq_ignore_ascii_case("active"))
            {
                rows.plan = Some(
                    rows.plan
                        .map_or_else(|| status.into(), |tier| format!("{tier} · {status}")),
                );
            }
            let used = count(&root["character_count"]);
            let total = count(&root["character_limit"]);
            rows.add(Window {
                id: "characters".into(),
                name: "Subscription credits".into(),
                used_percent: ratio(used.map(|n| n as f64), total.map(|n| n as f64)),
                resets_at: date(&root["next_character_count_reset_unix"]),
                used_count: used,
                remaining_count: total.zip(used).map(|(cap, used)| (cap - used).max(0)),
                unit: Some("credits".into()),
                ..Default::default()
            });
            Ok(rows)
        }
        "moonshot" => {
            let (endpoint, currency) = match c.setting("region").unwrap_or("international") {
                "china" | "cn" => ("https://api.moonshot.cn/v1/users/me/balance", "CNY"),
                "international" | "intl" => ("https://api.moonshot.ai/v1/users/me/balance", "USD"),
                _ => return Err(Failure::Invalid),
            };
            let root = c.json(at(endpoint)).await?;
            let data = &root["data"];
            if integer(&root["code"]) != Some(0)
                || root["status"] != true
                || !root["scode"].is_string()
                || number(&data["voucher_balance"]).is_none()
            {
                return Err(Failure::Invalid);
            }
            let available = number(&data["available_balance"]).ok_or(Failure::Invalid)?;
            let cash = number(&data["cash_balance"]).ok_or(Failure::Invalid)?;
            let mut rows = Rows::default();
            rows.amount("balance", "Available balance", Some(available), currency);
            if cash < 0. {
                rows.add(Window {
                    id: "cash-deficit".into(),
                    name: "Cash deficit".into(),
                    unit: Some(currency.into()),
                    display_value: Some(format!("{} in deficit", amount(-cash, currency))),
                    ..Default::default()
                });
            }
            Ok(rows)
        }
        "fireworks" => {
            let slug = identifier(c.required("account_id")?)?;
            let start = epoch((c.now.as_second() - 30 * 86400) as f64).ok_or(Failure::Invalid)?;
            let endpoint = format!("https://api.fireworks.ai/v1/accounts/{slug}/billing/summary");
            let reply = c
                .send(at(&endpoint).query(&[
                    ("startTime", start.to_string()),
                    ("endTime", c.now.to_string()),
                ]))
                .await?;
            if reply.status == 404 {
                // Never silently switch billing principals, even if discovery
                // would return a single candidate.
                return Err(Failure::NeedsAuth);
            }
            let root = reply.checked()?.json()?;
            let items = root["lineItems"].as_array().ok_or(Failure::Invalid)?;
            let mut totals = BTreeMap::new();
            let mut partial = false;
            let mut first_currency = None;
            for item in items {
                let cost = &item["totalCost"];
                if let (Some(units), Some(nanos), Some(currency)) = (
                    decimal(&cost["units"]),
                    number(&cost["nanos"]),
                    currency(&cost["currencyCode"]),
                ) {
                    if nanos.abs() >= 1e9 || nanos.fract() != 0. || units.fract() != 0. {
                        return Err(Failure::Invalid);
                    }
                    first_currency.get_or_insert_with(|| currency.clone());
                    *totals.entry(currency).or_insert(0.) += units + nanos / 1e9;
                } else {
                    partial = true;
                }
            }
            ordered_spend(totals, partial, first_currency.as_deref())
        }
        "aiand" => aiand(c).await,
        "deepinfra" => {
            let root = c
                .json(at(
                    "https://api.deepinfra.com/payment/checklist?compute_owed=true",
                ))
                .await?;
            let mut rows = Rows::default();
            let recent = number(&root["recent"]).map(|v| v.max(0.));
            if let (Some(used), Some(limit)) =
                (recent, positive(&root["limit"]).filter(|n| *n > 0.))
            {
                rows.add(Window {
                    id: "billing-cycle".into(),
                    name: "Billing cycle spend".into(),
                    unit: Some("USD".into()),
                    used_percent: ratio(Some(used), Some(limit)),
                    display_value: Some(format!(
                        "{} / {}",
                        amount(used, "USD"),
                        amount(limit, "USD")
                    )),
                    ..Default::default()
                });
            }
            if root["suspended"] == true {
                let reason = text(&root["suspend_reason"]).unwrap_or("Suspended");
                rows.description("suspended", "Account suspended", reason);
            }
            if let Some((a, b)) = recent.zip(number(&root["stripe_balance"])) {
                rows.amount(
                    "balance",
                    "Available balance",
                    Some((-(a + b)).max(0.)),
                    "USD",
                );
                rows.amount("owed", "Amount owed", Some((a + b).max(0.)), "USD");
            }
            let usage = optional_json(
                c.json(at("https://api.deepinfra.com/payment/usage?from=current")),
                &mut rows,
            )
            .await?;
            let spend = list(&usage["months"])
                .last()
                .and_then(|m| positive(&m["total_cost"]))
                .map(|n| n / 100.);
            rows.partial |= spend.is_none();
            rows.amount("month", "Current month spend", spend, "USD");
            Ok(rows)
        }
        "neuralwatt" => neuralwatt(&c.json(at("https://api.neuralwatt.com/v1/quota")).await?),
        "zenmux" => {
            let root = c
                .json(at(
                    "https://zenmux.ai/api/v1/management/subscription/detail",
                ))
                .await?;
            if root["success"] != true {
                return Err(Failure::Invalid);
            }
            let data = &root["data"];
            let mut rows = Rows {
                plan: text(&data["plan"]["tier"]).map(str::to_owned),
                ..Default::default()
            };
            for (key, label, minutes) in [
                ("quota_5_hour", "5h limit", 300),
                ("quota_7_day", "Weekly limit", 10080),
            ] {
                let quota = &data[key];
                if let Some(fraction) = positive(&quota["usage_percentage"]) {
                    let used = count(&quota["used_flows"]);
                    let total = count(&quota["max_flows"]);
                    rows.add(Window {
                        id: key.into(),
                        name: label.into(),
                        duration_minutes: minutes,
                        used_percent: Some(fraction * 100.),
                        used_count: used,
                        remaining_count: used.zip(total).map(|(n, t)| (t - n).max(0)),
                        unit: Some("flows".into()),
                        display_value: used.zip(total).map(|(n, t)| format!("{n} / {t} flows")),
                        resets_at: date(&quota["resets_at"]),
                        ..Default::default()
                    });
                }
            }
            if let Some(status) = text(&data["account_status"])
                .filter(|s| !matches!(s.to_ascii_lowercase().as_str(), "healthy" | "active"))
            {
                rows.description("account-status", "Account status", status);
            }
            if !rows.windows.is_empty() {
                let supplemental = c.json(at("https://zenmux.ai/api/v1/management/payg/balance"));
                let balance = optional_json(supplemental, &mut rows).await?;
                let valid = balance["success"] == true
                    && currency(&balance["data"]["currency"]).as_deref() == Some("USD");
                if let Some(n) = number(&balance["data"]["total_credits"]).filter(|_| valid) {
                    rows.amount("payg-balance", "Pay as you go balance", Some(n), "USD");
                } else {
                    rows.partial = true;
                }
            }
            Ok(rows)
        }
        "ibmbob" => bob(c).await,
        _ => Err(Failure::Unsupported),
    }
}

fn currency(v: &Value) -> Option<String> {
    text(v)
        .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphabetic()))
        .map(str::to_ascii_uppercase)
}

fn spend(totals: BTreeMap<String, f64>, partial: bool) -> Result<Rows, Failure> {
    ordered_spend(totals, partial, None)
}

fn ordered_spend(
    totals: BTreeMap<String, f64>,
    partial: bool,
    primary: Option<&str>,
) -> Result<Rows, Failure> {
    // Use the first successfully rated currency for the headline, preserving
    // additional currencies without summing unrelated monetary units.
    let mut totals: Vec<_> = totals.into_iter().collect();
    totals.sort_by_key(|(currency, _)| Some(currency.as_str()) != primary);
    let mut rows = Rows {
        partial,
        ..Default::default()
    };
    for (i, (unit, total)) in totals.into_iter().enumerate() {
        if !total.is_finite() {
            return Err(Failure::Invalid);
        }
        let key = if i == 0 {
            "spend".into()
        } else {
            format!("spend.{unit}")
        };
        rows.amount(&key, "Last 30 days", Some(total), &unit);
    }
    Ok(rows)
}

async fn aiand(c: &Client<'_>) -> Result<Rows, Failure> {
    let mut totals = BTreeMap::new();
    let mut cursor: Option<(String, String)> = None;
    let mut seen = BTreeSet::new();
    let mut partial = false;
    for page in 0..10 {
        let mut req = c
            .get("https://api.aiand.com/logs?range=30days&limit=100")
            .bearer_auth(c.credential()?);
        if let Some((after, id)) = &cursor {
            req = req.query(&[("after", after), ("after_id", id)]);
        }
        let root = match c.json(req).await {
            Ok(root) => root,
            Err(Failure::Invalid | Failure::Unavailable) if page > 0 => {
                partial = true;
                break;
            }
            Err(reason) => return Err(reason),
        };
        let Some(entries) = root["data"].as_array() else {
            if page == 0 {
                return Err(Failure::Invalid);
            }
            partial = true;
            break;
        };
        let next = text(&root["next_after"])
            .zip(text(&root["next_after_id"]))
            .map(|(a, b)| (a.to_owned(), b.to_owned()));
        if root["has_more"] == true && next.as_ref().is_some_and(|c| !seen.insert(c.clone())) {
            partial = true;
            break;
        }
        partial |= entries.len() > 100;
        for row in entries.iter().take(100) {
            if let Some((cost, unit)) = decimal(&row["cost"]).zip(currency(&row["currency"])) {
                *totals.entry(unit).or_insert(0.) += cost;
            } else {
                partial = true;
            }
        }
        if root["has_more"] != true {
            break;
        }
        cursor = next;
        if page == 9 || cursor.is_none() || entries.len() > 100 {
            partial = true;
            break;
        }
    }
    spend(totals, partial)
}

fn neuralwatt(root: &Value) -> Result<Rows, Failure> {
    let sub = &root["subscription"];
    let mut rows = Rows {
        plan: text(&sub["plan"]).map(str::to_owned),
        ..Default::default()
    };
    let used = positive(&sub["kwh_used"]);
    let left = positive(&sub["kwh_remaining"]);
    let total = positive(&sub["kwh_included"])
        .filter(|n| *n > 0.)
        .or_else(|| Some(used? + left?));
    let used = used.or_else(|| Some((total? - left?).max(0.)));
    if let Some((used, total)) = used.zip(total).filter(|(_, t)| *t > 0.) {
        let end = date(&sub["current_period_end"]);
        rows.add(Window {
            id: "subscription".into(),
            name: "Subscription energy".into(),
            used_percent: ratio(Some(used), Some(total)),
            duration_minutes: duration(date(&sub["current_period_start"]), end),
            resets_at: end,
            unit: Some("kWh".into()),
            display_value: Some(format!("{used:.2} / {total:.2} kWh")),
            ..Default::default()
        });
    }
    let allowance = &root["key"]["allowance"];
    // Access may be blocked independently of spend or a known cap.
    let spent = positive(&allowance["spent_usd"]);
    let cap = positive(&allowance["limit_usd"]);
    rows.add(Window {
        id: "key".into(),
        name: if allowance["blocked"] == true {
            "Key blocked"
        } else {
            "Key allowance"
        }
        .into(),
        used_percent: ratio(spent, cap),
        display_value: spent
            .map(|n| amount(n, "USD"))
            .or_else(|| (allowance["blocked"] == true).then(|| "Blocked".to_owned())),
        unit: spent.map(|_| "USD".to_owned()),
        ..Default::default()
    });
    let balance = &root["balance"];
    let left = positive(&balance["credits_remaining_usd"]).or_else(|| {
        Some(
            (positive(&balance["total_credits_usd"])? - positive(&balance["credits_used_usd"])?)
                .max(0.),
        )
    });
    rows.amount("balance", "Prepaid balance", left, "USD");
    rows.amount(
        "month",
        "Current month cost",
        positive(&root["usage"]["current_month"]["cost_usd"]),
        "USD",
    );
    Ok(rows)
}

async fn bob(c: &Client<'_>) -> Result<Rows, Failure> {
    let token = c.credential()?;
    let mode = if token.split('.').count() == 3 {
        "Bearer"
    } else {
        "Apikey"
    };
    let request = |url: &str| {
        c.get(url)
            .header("authorization", format!("{mode} {token}"))
    };
    let profile = c
        .json(request("https://api.us-east.bob.ibm.com/admin/v1/profile"))
        .await?;
    let instances = profile["instances"].as_array().ok_or(Failure::Invalid)?;
    let mut rows = Rows::default();
    // Team windows use generic numbered labels to keep private identifiers
    // out of snapshots. Bind every slot in order so reordering invalidates
    // the subscriptions instead of assigning them to a different team.
    let mut owners = Vec::new();
    let mut plans = BTreeSet::new();
    let mut requests = 0;
    let mut total_used = 0.;
    let mut total_cap = Some(0.);
    let mut earliest = None;
    for (index, item) in instances.iter().enumerate() {
        let Some(user) = text(&item["user_id"]) else {
            rows.partial = true;
            continue;
        };
        let user = identifier(user)?;
        let instance = identifier(text(&item["instance_id"]).ok_or(Failure::Invalid)?)?;
        let domain = text(&item["region_domain"])
            .unwrap_or("us-east.bob.ibm.com")
            .trim_start_matches("api.");
        if !domain.ends_with(".bob.ibm.com") || domain.split('.').any(|s| identifier(s).is_err()) {
            return Err(Failure::Invalid);
        }
        let Some(teams) = item["teams"].as_array() else {
            rows.partial = true;
            continue;
        };
        for team in teams {
            let id = identifier(text(&team["id"]).ok_or(Failure::Invalid)?)?;
            if c.setting("team_id").is_some_and(|selected| selected != id) {
                continue;
            }
            requests += 1;
            if requests > 64 {
                return Err(Failure::Invalid);
            }
            owners.extend([user, instance, domain, id]);
            let endpoint = format!("https://api.{domain}/admin/v1/teams/{id}/users/{user}");
            let result = c
                .json(
                    request(&endpoint)
                        .header("x-instance-id", instance)
                        .header("x-team-id", id),
                )
                .await;
            let budget = match result {
                Ok(data) => data,
                Err(Failure::Unavailable | Failure::AccessDenied | Failure::Invalid)
                    if !rows.windows.is_empty() =>
                {
                    rows.partial = true;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let Some(used) = positive(&budget["usage"]) else {
                rows.partial = true;
                continue;
            };
            let cap = positive(&budget["budget_limit"]).or_else(|| positive(&team["budget_limit"]));
            total_used += used;
            total_cap = total_cap.zip(cap).map(|(a, b)| a + b);
            let reset = wire_date(&item["refresh_at"]);
            earliest = earliest.into_iter().chain(reset).min();
            let mut group = format!("Instance {}", index + 1);
            if let Some(plan) = text(&item["plan_name"]) {
                plans.insert(plan);
                group.push_str(" · ");
                group.push_str(plan);
            }
            // Do not publish team identifiers or account labels.
            rows.add(Window {
                id: format!("team-{requests}"),
                name: format!("Team {requests}"),
                used_percent: ratio(Some(used), cap),
                resets_at: reset,
                group: Some(group),
                unit: Some("Bobcoins".into()),
                display_value: Some(
                    cap.map(|t| format!("{used:.2} / {t:.2} Bobcoins"))
                        .unwrap_or_else(|| format!("{used:.2} Bobcoins used")),
                ),
                ..Default::default()
            });
        }
    }
    c.request.record_principal(&owners)?;
    if !plans.is_empty() {
        rows.plan = Some(plans.into_iter().collect::<Vec<_>>().join(", "));
    }
    if requests > 1 && !rows.partial {
        let cap = total_cap.filter(|n| *n > 0. && n.is_finite());
        if !total_used.is_finite() {
            return Err(Failure::Invalid);
        }
        rows.add(Window {
            id: "teams-total".into(),
            name: "All teams".into(),
            used_percent: ratio(Some(total_used), cap),
            resets_at: earliest.filter(|_| cap.is_some()),
            unit: Some("Bobcoins".into()),
            display_value: Some(cap.map_or_else(
                || format!("{total_used:.2} Bobcoins used"),
                |n| format!("{total_used:.2} / {n:.2} Bobcoins"),
            )),
            ..Default::default()
        });
        rows.windows.rotate_right(1);
    }
    Ok(rows)
}
