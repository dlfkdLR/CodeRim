//! OpenCode Zen workspace billing uses the public workspace server handlers.
//! Treat responses strictly as data, including serialized JavaScript literals.
use crate::{
    Failure,
    http::{Client, identifier},
    value::*,
};
use coderim_contracts::Window;
use jiff::Timestamp;
use regex::Regex;
use serde_json::json;

const WORKSPACES: &str = "def39973159c7f0483d8793a822b8dbb10d067e12c65455fcb4608459ba0234f";
const SUBSCRIPTION: &str = "7abeebee372f304e050aaaf92be863f4a86490e382f8c79db68fd94040d691b4";
const BILLING: &str = "c83b78a614689c38ebee981f9b39a8b377716db85c1fd7dbab604adc02d3313d";
const ENDPOINT: &str = "https://opencode.ai/_server";

async fn request(
    c: &Client<'_>,
    id: &str,
    workspace: Option<&str>,
    post: bool,
) -> Result<String, Failure> {
    let args = workspace.map(|s| json!([s])).unwrap_or_else(|| json!([]));
    let req = if post {
        c.post(ENDPOINT).json(&args)
    } else {
        let get = c.get(ENDPOINT).query(&[("id", id)]);
        if workspace.is_some() {
            get.query(&[("args", args.to_string())])
        } else {
            get
        }
    };
    let endpoint = workspace
        .map(|id| format!("https://opencode.ai/workspace/{id}/billing"))
        .unwrap_or_else(|| "https://opencode.ai".into());
    let reply = c
        .send(
            req.header("X-Server-Id", id)
                .header(
                    "X-Server-Instance",
                    format!("server-fn:{}", uuid::Uuid::new_v4()),
                )
                .header("Origin", "https://opencode.ai")
                .header("Referer", endpoint)
                .header("Cookie", c.credential()?),
        )
        .await?
        .checked()?;
    if reply.bytes.len() > 2_097_152 || reply.bytes.is_empty() {
        return Err(Failure::Invalid);
    }
    let value = String::from_utf8(reply.bytes).map_err(|_| Failure::Invalid)?;
    let lower = value.to_ascii_lowercase();
    if [
        "sign in",
        "auth/authorize",
        "not associated with an account",
        "login",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return Err(Failure::NeedsAuth);
    }
    Ok(value)
}

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let ws = Regex::new(r"\bwrk_[A-Za-z0-9]+\b").unwrap();
    let workspace = if let Some(raw) = c.setting("workspace_id") {
        ws.find(raw).ok_or(Failure::Invalid)?.as_str().to_owned()
    } else {
        let first = request(c, WORKSPACES, None, false).await?;
        if let Some(v) = ws.find(&first) {
            v.as_str().to_owned()
        } else {
            let second = request(c, WORKSPACES, None, true).await?;
            ws.find(&second)
                .ok_or(Failure::Unavailable)?
                .as_str()
                .to_owned()
        }
    };
    let workspace = Some(identifier(&workspace)?);
    for post in [false, true] {
        let wire = request(c, SUBSCRIPTION, workspace, post).await?;
        if wire.trim().trim_end_matches(';') == "null" {
            break;
        }
        if wire.trim_start().starts_with(['{', '[']) && crate::wire::parse(wire.as_bytes()).is_err()
        {
            return Err(Failure::Invalid);
        }
        if let Some(rows) = subscription(&wire, c.now) {
            return Ok(rows);
        }
    }
    let billing = request(c, BILLING, workspace, false).await?;
    let id = Regex::new(r#"(?i)\b["']?customerID["']?\s*:\s*["'][^"']+["']"#).unwrap();
    if !id.is_match(&billing)
        || Regex::new(r#"["']?subscription["']?\s*:\s*\{"#)
            .unwrap()
            .is_match(&billing)
    {
        return Err(Failure::Unavailable);
    }
    let used = field_number(&billing, "monthlyUsage").ok_or(Failure::Invalid)? / 1e8;
    let cap = field_number(&billing, "monthlyLimit");
    let mut rows = Rows {
        plan: Some("Pay as you go".into()),
        ..Default::default()
    };
    rows.add(Window {
        id: "monthly-spend".into(),
        name: "Monthly spending".into(),
        unit: Some("USD".into()),
        display_value: Some(amount(used, "USD")),
        used_percent: ratio(Some(used), cap),
        ..Default::default()
    });
    rows.amount(
        "balance",
        "Available balance",
        field_number(&billing, "balance").map(|n| n / 1e8),
        "USD",
    );
    Ok(rows)
}

fn field_number(text: &str, key: &str) -> Option<f64> {
    let regex = Regex::new(&format!(
        r#"["']?{}["']?\s*:\s*(?:\$R\[\d+\]\s*=\s*)?["']?(-?[0-9]+(?:\.[0-9]+)?)"#,
        regex::escape(key)
    ))
    .ok()?;
    regex.captures(text)?[1]
        .parse()
        .ok()
        .filter(|n: &f64| n.is_finite())
}

fn subscription(wire: &str, now: Timestamp) -> Option<Rows> {
    let mut rows = Rows {
        plan: Some("Subscription".into()),
        ..Default::default()
    };
    let parsed = crate::wire::parse(wire.as_bytes()).ok();
    for (key, name, pattern, minutes) in [
        ("rolling", "5h limit", "rolling|fiveHour|primary|5h", 300),
        ("weekly", "Weekly limit", "weekly|week|secondary|7d", 10080),
    ] {
        let matcher = Regex::new(&format!(
            r#"(?i)["']?(?:{pattern})[a-z_]*["']?\s*:\s*(?:\$R\[\d+\]\s*=\s*)?\{{([^}}]+)\}}"#
        ))
        .ok()?;
        let regex_match = matcher.captures(wire)?;
        let chunk = &regex_match[1];
        if chunk.len() > 16_384 {
            return None;
        }
        let used = || {
            ["used", "usage", "consumed", "count", "usedTokens"]
                .iter()
                .find_map(|k| field_number(chunk, k))
        };
        let cap = || {
            ["limit", "total", "quota", "max", "cap", "tokenLimit"]
                .iter()
                .find_map(|k| field_number(chunk, k))
        };
        let percent = [
            "usagePercent",
            "usedPercent",
            "percentUsed",
            "percent",
            "usage_percent",
            "used_percent",
            "utilization",
            "utilizationPercent",
            "utilization_percent",
        ]
        .iter()
        .find_map(|k| field_number(chunk, k))
        .map(|n| {
            if parsed.is_some() && (0.0..=1.0).contains(&n) {
                100. * n
            } else {
                n
            }
        })
        .or_else(|| ratio(used(), cap()))?;
        let relative = [
            "resetInSec",
            "resetInSeconds",
            "resetSeconds",
            "reset_sec",
            "reset_in_sec",
            "resetsInSec",
            "resetsInSeconds",
            "resetIn",
            "resetSec",
        ]
        .iter()
        .find_map(|k| field_number(chunk, k));
        let absolute = crate::wire::parse(format!("{{{chunk}}}").as_bytes())
            .ok()
            .and_then(|obj| {
                [
                    "resetAt",
                    "resetsAt",
                    "reset_at",
                    "resets_at",
                    "nextReset",
                    "renewAt",
                    "renew_at",
                ]
                .iter()
                .find_map(|k| date(&obj[*k]))
            });
        let reset = relative
            .filter(|n| (0.0..=31622400.).contains(n))
            .and_then(|n| epoch(now.as_second() as f64 + n))
            .or(absolute);
        rows.percent(key, name, Some(percent.clamp(0., 100.)), reset, minutes);
    }
    Some(rows)
}
