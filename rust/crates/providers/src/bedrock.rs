//! Cost Explorer returns month-to-date billing for all Bedrock services.
//! CloudWatch independently reports fourteen days of Claude activity.
use crate::{
    Failure,
    http::Client,
    signed::{self, Operation},
    value::*,
};
use coderim_contracts::{CostEntry, CostUsage, Window};
use jiff::{civil::Date, tz::TimeZone};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn next(root: &Value, field: &str, seen: &mut BTreeSet<String>) -> Result<Option<String>, Failure> {
    let token = &root[field];
    if token.is_null() || token == "" {
        return Ok(None);
    }
    let token = token
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 8192 && !s.chars().any(char::is_control))
        .ok_or(Failure::Invalid)?;
    if !seen.insert(token.to_owned()) || seen.len() >= 20 {
        return Err(Failure::Invalid);
    }
    Ok(Some(token.to_owned()))
}

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let today = c.now.to_zoned(TimeZone::UTC).date();
    let start = today.first_of_month();
    let tomorrow = today.tomorrow().map_err(|_| Failure::Invalid)?;
    let reset = today
        .last_of_month()
        .tomorrow()
        .map_err(|_| Failure::Invalid)?
        .to_zoned(TimeZone::UTC)
        .map_err(|_| Failure::Invalid)?
        .timestamp();
    let budget = c
        .setting("budget")
        .map(|s| {
            s.parse::<f64>()
                .ok()
                .filter(|n| *n > 0. && n.is_finite())
                .ok_or(Failure::Invalid)
        })
        .transpose()?;
    let mut query = json!({"TimePeriod":{"Start":start.to_string(),"End":tomorrow.to_string()},"Granularity":"DAILY",
        "Metrics":["UnblendedCost"],"GroupBy":[{"Type":"DIMENSION","Key":"SERVICE"}]});
    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    let mut currency = None;
    let mut total = 0.;
    loop {
        let root = signed::send(c, Operation::Costs, query.to_string().into_bytes())
            .await?
            .checked()?
            .json()?;
        for period in root["ResultsByTime"].as_array().ok_or(Failure::Invalid)? {
            let date = text(&period["TimePeriod"]["Start"])
                .and_then(|s| s.parse::<Date>().ok())
                .filter(|d| *d >= start && *d <= today)
                .ok_or(Failure::Invalid)?;
            for group in period["Groups"].as_array().ok_or(Failure::Invalid)? {
                let keys = group["Keys"].as_array().ok_or(Failure::Invalid)?;
                if !keys
                    .iter()
                    .filter_map(text)
                    .any(|k| k.to_ascii_lowercase().contains("bedrock"))
                {
                    continue;
                }
                let value = &group["Metrics"]["UnblendedCost"];
                let unit = if value["Unit"].is_null() {
                    "USD".into()
                } else {
                    crate::allowances::currency(&value["Unit"]).ok_or(Failure::Invalid)?
                };
                if currency
                    .replace(unit.clone())
                    .is_some_and(|prior| prior != unit)
                {
                    return Err(Failure::Invalid);
                }
                let charge = decimal(&value["Amount"]).ok_or(Failure::Invalid)?;
                total += charge;
                if !total.is_finite() || entries.len() >= 10000 {
                    return Err(Failure::Invalid);
                }
                entries.push(CostEntry {
                    date,
                    cost: Some(charge),
                    estimated_cost: (period["Estimated"] == true).then_some(charge),
                    ..Default::default()
                });
            }
        }
        let Some(token) = next(&root, "NextPageToken", &mut seen)? else {
            break;
        };
        query["NextPageToken"] = token.into();
    }
    let unit = currency.unwrap_or_else(|| "USD".into());
    let incompatible = budget.is_some() && unit != "USD";
    let budget = budget.filter(|_| !incompatible);
    let mut rows = Rows {
        partial: incompatible,
        plan: Some(signed::region(c)?.to_owned()),
        cost_usage: Some(CostUsage {
            currency: unit.clone(),
            history_days: i64::from(today.day()),
            history_label: "This month · AWS Bedrock".into(),
            window_end: Some(tomorrow),
            entries,
            allow_credits: true,
        }),
        ..Default::default()
    };
    rows.add(Window {
        id: "monthly-spend".into(),
        name: if incompatible {
            "Monthly Bedrock spending · USD budget unavailable"
        } else {
            "Monthly Bedrock spending"
        }
        .into(),
        used_percent: ratio(Some(total.max(0.)), budget).map(|x| x.min(100.)),
        resets_at: Some(reset),
        display_value: Some(match budget {
            Some(n) => format!("{total:.2} / {n:.2} {unit}"),
            None => amount(total, &unit),
        }),
        unit: Some(unit),
        ..Default::default()
    });
    match metrics(c).await {
        Ok(totals) => {
            for ((id, name, _), value) in METRICS.into_iter().zip(totals) {
                let Some(n) = value else {
                    rows.partial = true;
                    continue;
                };
                rows.add(Window {
                    id: id.into(),
                    name: name.into(),
                    used_count: Some(n),
                    display_value: Some(n.to_string()),
                    unit: Some(
                        if id == "requests" {
                            "requests"
                        } else {
                            "tokens"
                        }
                        .into(),
                    ),
                    duration_minutes: 20160,
                    ..Default::default()
                });
            }
        }
        Err(Failure::Cancelled) => return Err(Failure::Cancelled),
        Err(_) => rows.partial = true,
    }
    Ok(rows)
}

const METRICS: [(&str, &str, &str); 3] = [
    (
        "inputTokens",
        "Claude input · last 14 days",
        "InputTokenCount",
    ),
    (
        "outputTokens",
        "Claude output · last 14 days",
        "OutputTokenCount",
    ),
    ("requests", "Claude requests · last 14 days", "Invocations"),
];

async fn metrics(c: &Client<'_>) -> Result<[Option<i64>; 3], Failure> {
    let queries=METRICS.map(|(id,_,metric)|json!({"Id":id,"ReturnData":true,
        "Expression":format!(r#"SUM(SEARCH('{{AWS/Bedrock,ModelId}} MetricName="{metric}" claude', 'Sum', 86400))"#)}));
    let mut payload = json!({"StartTime":c.now.as_second()-14*86400,"EndTime":c.now.as_second(),"ScanBy":"TimestampAscending","MetricDataQueries":queries});
    let mut seen = BTreeSet::new();
    let mut totals = [None; 3];
    loop {
        let root = signed::send(c, Operation::Metrics, payload.to_string().into_bytes())
            .await?
            .checked()?
            .json()?;
        if !list(&root["Messages"]).is_empty() {
            return Err(Failure::Invalid);
        }
        for row in root["MetricDataResults"]
            .as_array()
            .ok_or(Failure::Invalid)?
        {
            let idx = METRICS
                .iter()
                .position(|(id, _, _)| row["Id"] == *id)
                .ok_or(Failure::Invalid)?;
            if row["StatusCode"] != "Complete" || !list(&row["Messages"]).is_empty() {
                return Err(Failure::Invalid);
            }
            let mut value = totals[idx].unwrap_or(0_i64);
            for n in row["Values"].as_array().ok_or(Failure::Invalid)? {
                let n = integer(n).filter(|n| *n >= 0).ok_or(Failure::Invalid)?;
                value = value.checked_add(n).ok_or(Failure::Invalid)?;
            }
            totals[idx] = Some(value);
        }
        let Some(token) = next(&root, "NextToken", &mut seen)? else {
            break;
        };
        payload["NextToken"] = token.into();
    }
    Ok(totals)
}
