//! Gemini CLI and Antigravity share the project discovery call. Only the
//! IDE uses the per-model API. Empty, apparently unused IDE quotas need a
//! second source because some accounts return placeholder fractions.
use crate::{
    Failure,
    http::{Client, identifier},
    value::*,
};
use coderim_contracts::Window;
use jiff::Timestamp;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let token = c.credential()?;
    let ide = c.id() == "gemini";
    let call = |method: &str| {
        c.post(format!(
            "https://cloudcode-pa.googleapis.com/v1internal:{method}"
        ))
        .bearer_auth(token)
    };
    let metadata = json!({
        "metadata": {
            "ideType": if ide {"ANTIGRAVITY"} else {"GEMINI_CLI"},
            "pluginType": "GEMINI",
            "platform": "PLATFORM_UNSPECIFIED"
        }
    });
    let assist = c.json(call("loadCodeAssist").json(&metadata)).await?;
    let project = &assist["cloudaicompanionProject"];
    let selected = c
        .setting("project_id")
        .or_else(|| text(project))
        .or_else(|| text(&project["id"]))
        .or_else(|| text(&project["projectId"]));
    let body = match selected {
        Some(id) => json!({"project":identifier(id)?}),
        None => json!({}),
    };
    let mut names = BTreeMap::new();
    let mut rows = Rows {
        plan: text(&assist["paidTier"]["name"])
            .or_else(|| text(&assist["currentTier"]["name"]))
            .or_else(|| text(&assist["currentTier"]["id"]))
            .map(str::to_owned),
        ..Default::default()
    };
    if ide {
        match c.json(call("fetchAvailableModels").json(&body)).await {
            Ok(root) => {
                available(&root, &mut rows, &mut names)?;
                if rows.windows.iter().any(|w| {
                    w.id.starts_with("group.") || w.used_percent.is_some_and(|n| n > 0.100000001)
                }) {
                    return Ok(rows);
                }
                rows.windows.clear();
            }
            Err(Failure::AccessDenied) => (),
            Err(reason) => return Err(reason),
        }
    }
    let verified = c.json(call("retrieveUserQuota").json(&body)).await?;
    quota_report(&verified, ide, rows, &names)
}

fn available(
    root: &Value,
    rows: &mut Rows,
    names: &mut BTreeMap<String, (String, Option<Timestamp>)>,
) -> Result<(), Failure> {
    antigravity_groups(rows, root);
    if let Some(models) = root["models"].as_object() {
        for (id, m) in models {
            let Some(remaining) = fraction(&m["quotaInfo"]["remainingFraction"]) else {
                continue;
            };
            let name = text(&m["displayName"])
                .or_else(|| text(&m["label"]))
                .unwrap_or(id);
            let reset = date(&m["quotaInfo"]["resetTime"]);
            names.insert(id.clone(), (name.to_owned(), reset));
            let weekly = m["quotaInfo"]["window"] == "weekly";
            rows.percent(
                id,
                name,
                Some(100. * (1. - remaining)),
                reset,
                if weekly { 10080 } else { 0 },
            );
        }
    } else if rows.windows.is_empty() {
        return Err(Failure::Invalid);
    }
    rows.windows.sort_by(|a, b| {
        b.used_percent
            .partial_cmp(&a.used_percent)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.id.cmp(&b.id))
    });
    Ok(())
}

pub(super) fn exported(root: &Value, ide: bool) -> Result<Rows, Failure> {
    let mut names = BTreeMap::new();
    let mut rows = Rows::default();
    if ide && root["models"].is_object() {
        available(root, &mut rows, &mut names)?;
        if !root["buckets"].is_array() {
            return Ok(rows);
        }
        rows.windows.clear();
    }
    quota_report(root, ide, rows, &names)
}

fn quota_report(
    verified: &Value,
    ide: bool,
    mut rows: Rows,
    names: &BTreeMap<String, (String, Option<Timestamp>)>,
) -> Result<Rows, Failure> {
    if ide {
        antigravity_groups(&mut rows, verified);
    }
    let buckets = match verified["buckets"].as_array() {
        Some(items) => items.as_slice(),
        None if !rows.windows.is_empty() => &[],
        None => return Err(Failure::Invalid),
    };
    let mut quotas: BTreeMap<&str, Window> = BTreeMap::new();
    for bucket in buckets {
        let (Some(id), Some(remaining)) = (
            text(&bucket["modelId"]),
            fraction(&bucket["remainingFraction"]),
        ) else {
            continue;
        };
        let used = 100. * (1. - remaining);
        let original = names.get(id);
        if quotas
            .get(id)
            .is_none_or(|w| w.used_percent.is_none_or(|n| used > n))
        {
            quotas.insert(
                id,
                Window {
                    id: id.to_owned(),
                    name: original
                        .map(|(name, _)| name.clone())
                        .unwrap_or_else(|| id.to_owned()),
                    duration_minutes: if !ide {
                        1440
                    } else if bucket["window"] == "weekly" {
                        10080
                    } else {
                        0
                    },
                    used_percent: Some(used),
                    resets_at: date(&bucket["resetTime"])
                        .or_else(|| original.and_then(|(_, t)| *t)),
                    ..Default::default()
                },
            );
        }
    }
    for row in quotas.into_values() {
        rows.add(row);
    }
    rows.windows.sort_by(|a, b| {
        let priority = |id: &str| if ide { 0 } else { family(id).0 };
        priority(&a.id)
            .cmp(&priority(&b.id))
            .then_with(|| {
                b.used_percent
                    .partial_cmp(&a.used_percent)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then(a.id.cmp(&b.id))
    });
    if !ide {
        // Keep every model. Families with multiple members also expose the
        // tightest remaining quota, including that exact model's reset time.
        let mut summaries = vec![];
        for index in 0..3 {
            let mut members = rows
                .windows
                .iter_mut()
                .filter(|w| family(&w.id).0 == index)
                .peekable();
            let Some(first) = members.next() else {
                continue;
            };
            let (_, name) = family(&first.id);
            let mut summary = first.clone();
            first.group = Some(name.into());
            if members.peek().is_some() {
                for row in members {
                    row.group = Some(name.into());
                }
                summary.id = format!("family.{index}");
                summary.name = name.into();
                summaries.push(summary);
            }
        }
        for row in summaries {
            rows.add(row);
        }
        rows.windows.sort_by_key(|row| {
            (
                family(if row.id.starts_with("family.") {
                    &row.name
                } else {
                    &row.id
                })
                .0,
                !row.id.starts_with("family."),
            )
        });
    }
    Ok(rows)
}
fn fraction(v: &Value) -> Option<f64> {
    decimal(v).filter(|n| (0.0..=1.0).contains(n))
}

fn family(id: &str) -> (u8, &'static str) {
    let lower = id.to_ascii_lowercase();
    if lower.contains("flash") && lower.contains("lite") {
        (2, "Flash Lite")
    } else if lower.contains("flash") {
        (1, "Flash")
    } else if lower
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|part| part == "pro")
    {
        (0, "Pro")
    } else {
        (3, "Other")
    }
}

/// Read grouped allowances only when supplied by this response. Inferring a
/// weekly reset from a model name corrupts pace and recovery notifications.
fn antigravity_groups(rows: &mut Rows, root: &Value) {
    let groups = field(root, &["groups"]);
    let groups = if groups.is_array() {
        groups
    } else {
        &root["response"]["groups"]
    };
    for group in list(groups) {
        let title = text(&group["displayName"]);
        for bucket in list(&group["buckets"]) {
            let Some(left) = fraction(&bucket["remainingFraction"]) else {
                continue;
            };
            let key = text(&bucket["bucketId"]).or(title).unwrap_or("quota");
            let label = text(&bucket["displayName"]).unwrap_or("Usage");
            rows.add(Window {
                id: format!("group.{key}"),
                name: label.strip_suffix(" Remaining").unwrap_or(label).into(),
                group: title.map(str::to_owned),
                used_percent: Some((1. - left) * 100.),
                resets_at: date(&bucket["resetTime"]),
                duration_minutes: if bucket["window"] == "weekly" {
                    10080
                } else {
                    0
                },
                ..Window::default()
            });
        }
    }
}
