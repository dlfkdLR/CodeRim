//! Coding Plan reports percentages. Agent Plan reports AI Flow Points and
//! may be unavailable to the account even when the Coding Plan is active.
use crate::{
    Failure,
    http::Client,
    signed::{self, Operation},
    value::*,
};
use coderim_contracts::Window;
use serde_json::Value;

fn result(root: &Value) -> Result<&Value, Failure> {
    let error = &root["ResponseMetadata"]["Error"];
    if !error.is_null() {
        return Err(match text(&error["Code"]) {
            Some("AccessDenied" | "Forbidden") => Failure::AccessDenied,
            Some("InvalidAccessKeyId" | "SignatureDoesNotMatch" | "InvalidToken") => {
                Failure::NeedsAuth
            }
            Some("LimitExceeded" | "Throttling") => Failure::RateLimited,
            _ => Failure::Invalid,
        });
    }
    root.get("Result")
        .filter(|v| v.is_object())
        .ok_or(Failure::Invalid)
}

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let main = signed::send(c, Operation::Coding, vec![])
        .await?
        .checked()?
        .json()?;
    let data = result(&main)?;
    let mut rows = Rows {
        plan: text(&data["Status"]).map(str::to_owned),
        ..Default::default()
    };
    if !data["QuotaUsage"].is_null() && !data["QuotaUsage"].is_array() {
        return Err(Failure::Invalid);
    }
    for row in list(&data["QuotaUsage"]) {
        let name = text(&row["Level"])
            .filter(|s| s.len() <= 128)
            .ok_or(Failure::Invalid)?;
        let n = positive(&row["Percent"]).ok_or(Failure::Invalid)?;
        let minutes = match name.to_ascii_lowercase().as_str() {
            "session" | "5-hour" | "five_hour" | "5h" => 300,
            "weekly" | "week" => 10080,
            "monthly" | "month" => 43200,
            _ => 0,
        };
        rows.percent(
            name,
            name,
            Some(n.min(100.)),
            wire_date(&row["ResetTimestamp"]),
            minutes,
        );
    }
    match agent(c).await {
        Ok(windows) => {
            if rows.windows.is_empty() && !windows.is_empty() {
                rows.plan = Some("Agent Plan".into());
            }
            for win in windows {
                rows.add(win);
            }
        }
        Err(Failure::Cancelled) => return Err(Failure::Cancelled),
        Err(e) if rows.windows.is_empty() => return Err(e),
        Err(_) => rows.partial = true,
    }
    if rows.windows.is_empty() && rows.plan.is_some() {
        rows.add(Window {
            id: "status".into(),
            name: "Coding Plan".into(),
            unit: Some("status".into()),
            display_value: Some("Counters unavailable".into()),
            ..Default::default()
        });
    }
    Ok(rows)
}

async fn agent(c: &Client<'_>) -> Result<Vec<Window>, Failure> {
    let reply = signed::send(c, Operation::Agent, vec![]).await?;
    if matches!(reply.status, 403 | 404) {
        return Ok(vec![]);
    }
    let root = reply.checked()?.json()?;
    let data = result(&root)?;
    let mut out = vec![];
    for (key, label, minutes) in [
        ("AFPFiveHour", "Agent 5-hour", 300),
        ("AFPWeekly", "Agent weekly", 10080),
        ("AFPMonthly", "Agent monthly", 43200),
    ] {
        let row = &data[key];
        if row.is_null() {
            continue;
        }
        let used = positive(&row["Used"]).ok_or(Failure::Invalid)?;
        let total = positive(&row["Quota"]).ok_or(Failure::Invalid)?;
        if total == 0. {
            continue;
        }
        out.push(Window {
            id: key.into(),
            name: label.into(),
            duration_minutes: minutes,
            resets_at: wire_date(&row["ResetTime"]),
            used_percent: ratio(Some(used), Some(total)).map(|n| n.min(100.)),
            unit: Some("AFP".into()),
            display_value: Some(format!("{used:.2} / {total:.2} AFP")),
            ..Default::default()
        });
    }
    Ok(out)
}
