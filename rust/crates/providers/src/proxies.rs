//! User-selected gateways are the only destinations allowed to use their
//! associated keys. Validate the returned scope before publishing spend.
use crate::{
    Failure,
    http::{Client, base_url},
    value::*,
};
use coderim_contracts::Window;
use serde_json::Value;

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let endpoint = c.required("endpoint")?;
    let url = base_url(endpoint, false)?;
    let root = url.as_str().trim_end_matches('/');
    let base = root.strip_suffix("/v1").unwrap_or(root);
    let token = c.credential()?;
    let req = |path: &str| c.get(format!("{base}{path}")).bearer_auth(token);
    match c.id() {
        "llmproxy" => {
            let root = c.json(req("/v1/quota-stats")).await?;
            quota_stats(&root, c.now)
        }
        "litellm" => {
            let root = c.json(req("/key/info")).await?;
            let info = &root["info"];
            if !info.is_object() {
                return Err(Failure::Invalid);
            }
            let mut rows = Rows::default();
            let team = text(&info["team_id"]);
            if let Some(user) = text(&info["user_id"]) {
                let data = c
                    .json(req("/user/info").query(&[("user_id", user)]))
                    .await?;
                let reported = [text(&data["user_info"]["user_id"]), text(&data["user_id"])];
                if reported.iter().flatten().any(|s| *s != user) {
                    return Err(Failure::AccessDenied);
                }
                // A team alone does not establish the user's identity.
                if reported.contains(&Some(user)) {
                    c.request
                        .record_principal(&[user, team.unwrap_or(""), base])?;
                }
                budget(&mut rows, "personal", "Personal budget", &data["user_info"]);
                if let Some(team) = team
                    && let Some(item) = list(&data["teams"])
                        .iter()
                        .find(|r| text(&r["team_id"]) == Some(team))
                {
                    budget(&mut rows, "team", "Team budget", item);
                }
            } else if let Some(team) = team {
                let data = c
                    .json(req("/team/info").query(&[("team_id", team)]))
                    .await?;
                if text(&data["team_info"]["team_id"])
                    .or_else(|| text(&data["team_id"]))
                    .is_some_and(|s| s != team)
                {
                    return Err(Failure::AccessDenied);
                }
                budget(&mut rows, "team", "Team budget", &data["team_info"]);
            }
            let spend = positive(&info["spend"]);
            if let Some(used) = spend {
                rows.add(Window {
                    id: "key".into(),
                    name: "Key spend".into(),
                    unit: Some("USD".into()),
                    display_value: Some(amount(used, "USD")),
                    used_percent: ratio(spend, positive(&info["max_budget"])),
                    resets_at: date(&info["budget_reset_at"]),
                    ..Default::default()
                });
            }
            Ok(rows)
        }
        _ => Err(Failure::Unsupported),
    }
}

fn budget(rows: &mut Rows, id: &str, label: &str, data: &Value) {
    if let Some(used) = positive(&data["spend"]) {
        rows.add(Window {
            id: id.into(),
            name: label.into(),
            used_percent: ratio(Some(used), positive(&data["max_budget"])),
            resets_at: date(&data["budget_reset_at"]),
            unit: Some("USD".into()),
            display_value: Some(format!("{used:.2} USD used")),
            ..Default::default()
        });
    }
}

fn quota_stats(root: &Value, now: jiff::Timestamp) -> Result<Rows, Failure> {
    let providers = root["providers"].as_object().ok_or(Failure::Invalid)?;
    let mut usage = Vec::new();
    let mut quota: Option<f64> = None;
    let mut earliest = None;
    let mut sum_requests = None;
    let mut sum_tokens = None;
    let mut sum_cost = None;
    fn add(total: &mut Option<i64>, value: Option<i64>) -> Result<(), Failure> {
        if let Some(n) = value {
            *total = Some(
                total
                    .unwrap_or_default()
                    .checked_add(n)
                    .ok_or(Failure::Invalid)?,
            );
        }
        Ok(())
    }
    for (name, provider) in providers {
        let requests = count(&provider["total_requests"]);
        add(&mut sum_requests, requests)?;
        let mut tokens = None;
        for key in ["input_cached", "input_uncached", "output"] {
            add(&mut tokens, count(&provider["tokens"][key]))?;
        }
        add(&mut sum_tokens, tokens)?;
        let cost = positive(&provider["approx_cost"]);
        if let Some(n) = cost {
            *sum_cost.get_or_insert(0.) += n;
        }
        if let Some(requests) = requests {
            usage.push((name, requests, tokens, cost));
        }
        let groups = &provider["quota_groups"];
        for group in list(groups)
            .iter()
            .chain(groups.as_object().into_iter().flat_map(|m| m.values()))
        {
            if let Some(n) = positive(&group["remaining_percent"]).filter(|n| *n <= 100.) {
                quota = Some(quota.unwrap_or_default().max(100. - n));
            }
            let next = wire_date(&group["reset_time"]).filter(|t| *t > now);
            earliest = earliest.into_iter().chain(next).min();
        }
    }
    let summary = &root["summary"];
    let mut rows = Rows::default();
    rows.percent("quota", "Lowest remaining quota", quota, earliest, 0);
    rows.counter(
        "requests",
        "Proxy requests",
        count(&summary["total_requests"]).or(sum_requests),
        "requests",
    );
    rows.counter(
        "tokens",
        "Proxy tokens",
        count(&summary["total_tokens"]).or(sum_tokens),
        "tokens",
    );
    rows.amount(
        "cost",
        "Approximate proxy cost",
        positive(&summary["approx_cost"]).or(sum_cost),
        "USD",
    );
    usage.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    for (i, (provider, requests, tokens, cost)) in usage.into_iter().take(3).enumerate() {
        let start = rows.windows.len();
        let key = format!("provider-{}", i + 1);
        rows.counter(
            &format!("{key}-requests"),
            "Requests",
            Some(requests),
            "requests",
        );
        rows.counter(&format!("{key}-tokens"), "Tokens", tokens, "tokens");
        rows.amount(&format!("{key}-cost"), "Estimated cost", cost, "USD");
        let name = provider.trim();
        rows.section(
            start,
            if !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control) {
                name
            } else {
                "Provider"
            },
        );
    }
    Ok(rows)
}
