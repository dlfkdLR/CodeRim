//! Subscription page and cost statement readers. Markup is treated strictly
//! as text. No JavaScript runs, no links are followed, and optional console
//! credentials belong to a separate origin from the billing account.
use crate::{
    Failure,
    allowances::{currency, optional},
    http::{Client, key},
    value::*,
};
use coderim_contracts::{CostEntry, CostUsage, Window};
use jiff::{
    civil::{Date, DateTime},
    tz::TimeZone,
};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    match c.id() {
        "sakana" => sakana(c, c.credential()?).await,
        "mistral" => mistral(c, c.credential()?).await,
        _ => Err(Failure::Unsupported),
    }
}

async fn page(c: &Client<'_>, auth: &str, suffix: &str) -> Result<String, Failure> {
    let req = c
        .get(format!("https://console.sakana.ai/billing{suffix}"))
        .header("Cookie", auth);
    let reply = c.send(req).await?.checked()?;
    if reply.bytes.len() > 2_097_152 {
        return Err(Failure::Invalid);
    }
    let html = String::from_utf8(reply.bytes).map_err(|_| Failure::Invalid)?;
    if html.contains("Sign in") || html.contains("/login?") {
        return Err(Failure::NeedsAuth);
    }
    if !html.contains('<') {
        return Err(Failure::Invalid);
    }
    Ok(html)
}

async fn sakana(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    let primary = page(c, auth, "");
    let extra = tokio::time::timeout(
        std::time::Duration::from_millis(200),
        page(c, auth, "?tab=payAsYouGo"),
    );
    // Start both independently with the original 200 ms budget for extra
    // details. Failure of the authoritative page must stop both requests.
    let (html, extra) = tokio::try_join!(biased; primary, async {Ok(extra.await)})?;
    let mut rows = Rows::default();
    let title = Regex::new(
        r#"(?is)<div[^>]*data-slot=["']card-title["'][^>]*>.*?<span>\s*([^<]+?)\s*</span>"#,
    )
    .unwrap();
    rows.plan = title
        .captures(&html)
        .and_then(|v| v.get(1))
        .map(|v| v.as_str().replace("&amp;", "&"));
    let price = Regex::new(r#"(?is)^\s*<span[^>]*>\s*([^<]{1,80}?)\s*</span>"#).unwrap();
    if let Some(plan) = rows.plan.as_mut()
        && let Some(start) = title.find(&html)
        && let Some(label) = price.captures(&html[start.end()..])
        && !label[1].chars().any(char::is_control)
    {
        plan.push_str(" · ");
        plan.push_str(label[1].trim());
    }
    let boundary=Regex::new(r#"(?i)<p[^>]*>\s*(?:5-hour|Weekly)\s*</p>|<div[^>]*data-slot=["'](?:card|card-title)["'][^>]*>"#).unwrap();
    let percent = Regex::new(r"(?i)<p[^>]*>\s*([0-9]+(?:\.[0-9]+)?)%\s+used\s*</p>").unwrap();
    let reset = Regex::new(r"(?i)<p[^>]*>\s*Resets on ([^<]+?)\s*</p>").unwrap();
    for (name, id, duration) in [("5-hour", "fivehour", 300), ("Weekly", "weekly", 10080)] {
        let heading = Regex::new(&format!(r"(?i)<p[^>]*>\s*{name}\s*</p>")).unwrap();
        let Some(start) = heading.find(&html) else {
            continue;
        };
        let tail = &html[start.end()..];
        let section = &tail[..boundary.find(tail).map_or(tail.len(), |m| m.start())];
        let used = percent
            .captures(section)
            .and_then(|cap| cap.get(1)?.as_str().parse::<f64>().ok())
            .filter(|n| *n <= 100.);
        let when = reset.captures(section).and_then(|cap| {
            let text = cap.get(1)?.as_str().replace("&nbsp;", " ");
            DateTime::strptime("%B %d, %Y at %I:%M %p", text)
                .ok()?
                .to_zoned(TimeZone::UTC)
                .ok()
                .map(|v| v.timestamp())
        });
        rows.percent(id, &format!("{name} limit"), used, when, duration);
    }
    match extra {
        Ok(Ok(html)) => {
            let title = Regex::new(r"(?i)<h2[^>]*>\s*Credit balance\s*</h2>").unwrap();
            if let Some(h) = title.find(&html) {
                let val = Regex::new(
                    r"(?i)<p[^>]*tabular-nums[^>]*>\s*\$?([0-9][0-9,]*(?:\.[0-9]+)?)\s*</p>",
                )
                .unwrap();
                let suffix = &html[h.end()..];
                let n = val
                    .captures(suffix)
                    .filter(|cap| cap.get(0).is_some_and(|m| m.start() <= 900))
                    .and_then(|cap| cap.get(1)?.as_str().replace(',', "").parse::<f64>().ok());
                rows.amount("balance", "Pay as you go balance", n, "USD");
            }
            let clean = Regex::new(r"(?s)<!--.{0,128}?-->")
                .unwrap()
                .replace_all(&html, "");
            let usage=Regex::new(r"(?i)<h2[^>]*>\s*Usage\s*</h2>\s*<span[^>]*>\s*Total:\s*\$?([0-9][0-9,]*(?:\.[0-9]+)?)\s*</span>").unwrap();
            if let Some(n) = usage
                .captures(&clean)
                .and_then(|m| m[1].replace(',', "").parse().ok())
            {
                let period = Regex::new(
                    r#"(?i)aria-label=["']Usage date range["'][^>]*>\s*([^<]{1,120}?)\s*</button>"#,
                )
                .unwrap();
                let label = period
                    .captures(&clean)
                    .map(|m| format!("Pay as you go · {}", m[1].trim()))
                    .unwrap_or_else(|| "Pay as you go spend".into());
                rows.amount("period-spend", &label, Some(n), "USD");
            }
        }
        Ok(Err(Failure::Cancelled)) => return Err(Failure::Cancelled),
        _ => rows.partial = true,
    }
    Ok(rows)
}

fn billing_day(v: &Value) -> Option<Date> {
    wire_date(v)
        .map(|t| t.to_zoned(TimeZone::UTC).date())
        .or_else(|| text(v)?.parse().ok())
}

async fn mistral(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    let mut rows = Rows::default();
    let now = c.now.to_zoned(TimeZone::UTC).date();
    let get = |path: &str| {
        c.get(format!("https://admin.mistral.ai/api/billing/{path}"))
            .header("Cookie", auth)
            .header("Origin", "https://admin.mistral.ai")
            .header("Referer", "https://admin.mistral.ai/organization/usage")
    };
    let root = c
        .json(get(&format!(
            "v2/usage?month={}&year={}",
            now.month(),
            now.year()
        )))
        .await?;
    let credits = optional(c.json(get("credits")).await, &mut rows)?;
    if let Some(auth) = c.setting("vibe_credential") {
        let input = json!({"0":{"json":null,"meta":{"values":["undefined"],"v":1}}});
        let req = c
            .get("https://console.mistral.ai/api-ui/trpc/billing.vibeUsage?batch=1")
            .query(&[("input", input.to_string())])
            .header("Cookie", key(auth)?)
            .header("X-CSRFToken", c.required("vibe_csrf")?);
        let reply = optional(c.json(req).await, &mut rows)?;
        let quota = &reply[0]["result"]["data"]["json"];
        let used =
            positive(field(quota, &["usagePercentage", "usage_percentage"])).filter(|n| *n <= 100.);
        rows.partial |= used.is_none();
        rows.percent(
            "vibe",
            "Vibe monthly",
            used,
            wire_date(field(quota, &["resetAt", "reset_at"])),
            0,
        );
    }
    statement(&mut rows, &root, now)?;
    if let (Some(wallet), Some(unit)) = (
        decimal(&credits["wallet_amount"]),
        currency(&credits["currency"]),
    ) {
        let available = wallet + decimal(&credits["credit_notes_amount"]).unwrap_or_default()
            - decimal(&credits["ongoing_usage_balance"]).unwrap_or_default();
        rows.amount(
            "balance",
            "Available credit",
            Some(available.max(0.)),
            &unit,
        );
    }
    Ok(rows)
}

fn rate(v: &Value) -> Option<(&str, &str)> {
    Some((text(&v["billing_metric"])?, text(&v["billing_group"])?))
}

fn statement(rows: &mut Rows, root: &Value, now: Date) -> Result<(), Failure> {
    let mut prices = BTreeMap::new();
    for p in list(&root["prices"]) {
        if let (Some(key), Some(price)) = (rate(p), positive(&p["price"]))
            && prices.insert(key, price).is_some_and(|old| old != price)
        {
            return Err(Failure::Invalid);
        }
    }
    let mut cost = 0.;
    let mut totals = [0_i64; 3];
    let mut entries = Vec::new();
    let mut complete = true;
    let mut priced = true;
    let mut present = false;
    for (models, tokens) in [
        (&root["completion"]["models"], true),
        (&root["ocr"]["models"], false),
        (&root["connectors"]["models"], false),
        (&root["audio"]["models"], false),
        (&root["libraries_api"]["pages"]["models"], false),
        (&root["libraries_api"]["tokens"]["models"], true),
        (&root["fine_tuning"]["training"], false),
        (&root["fine_tuning"]["storage"], false),
    ] {
        let Some(models) = models.as_object() else {
            continue;
        };
        present = true;
        for (model, lanes) in models {
            for (i, lane) in ["input", "cached", "output"].into_iter().enumerate() {
                if !lanes[lane].is_null() && !lanes[lane].is_array() {
                    return Err(Failure::Invalid);
                }
                for entry in list(&lanes[lane]) {
                    let units =
                        count(field(entry, &["value_paid", "value"])).ok_or(Failure::Invalid)?;
                    if tokens {
                        totals[i] = totals[i].checked_add(units).ok_or(Failure::Invalid)?;
                    }
                    let charge = if units == 0 {
                        Some(0.)
                    } else {
                        rate(entry)
                            .and_then(|key| prices.get(&key))
                            .map(|r| units as f64 * r)
                            .filter(|n| n.is_finite())
                    };
                    if let Some(n) = charge {
                        cost += n;
                        if !cost.is_finite() {
                            return Err(Failure::Invalid);
                        }
                    } else {
                        priced = false;
                    }
                    let Some(date) =
                        billing_day(&entry["timestamp"]).filter(|_| entries.len() < 10000)
                    else {
                        complete = false;
                        continue;
                    };
                    entries.push(CostEntry {
                        date,
                        model: Some(model.clone()),
                        input_tokens: (tokens && i < 2).then_some(units),
                        output_tokens: (tokens && i == 2).then_some(units),
                        cost: charge,
                        ..Default::default()
                    });
                }
            }
        }
    }
    rows.partial |= !priced;
    if !present {
        return Ok(());
    }
    let currency = currency(&root["currency"]);
    if let Some(unit) = currency.as_ref().filter(|_| priced) {
        rows.add(Window {
            id: "spend".into(),
            name: "API spend · this month".into(),
            unit: Some(unit.clone()),
            display_value: Some(format!("{cost:.4} {unit}")),
            ..Default::default()
        });
    }
    if totals.iter().any(|n| *n > 0) {
        for ((id, name), used) in [
            ("input", "Input"),
            ("cached", "Cached input"),
            ("output", "Output"),
        ]
        .into_iter()
        .zip(totals)
        {
            rows.add(Window {
                id: id.into(),
                name: format!("{name} · this month"),
                used_count: Some(used),
                unit: Some("tokens".into()),
                ..Default::default()
            });
        }
    }
    if complete
        && !entries.is_empty()
        && let (Some(start), Some(end), Some(currency)) = (
            billing_day(&root["start_date"]),
            billing_day(&root["end_date"]),
            currency,
        )
        && end >= start
        && now >= start
    {
        let last = end.min(now);
        let days = i64::from(last.since(start).map_err(|_| Failure::Invalid)?.get_days()) + 1;
        rows.cost_usage = Some(CostUsage {
            currency,
            history_days: days.clamp(1, 366),
            history_label: "This month".into(),
            window_end: Some(last),
            entries,
            allow_credits: false,
        });
    }
    Ok(())
}
