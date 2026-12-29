//! Chutes reports either named subscription periods or separate quota
//! definitions and usage. Preserve a valid primary period if details fail.
use crate::{
    Failure,
    http::{Client, base_url},
    value::*,
};
use coderim_contracts::Window;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let origin = base_url(
        c.setting("endpoint").unwrap_or("https://api.chutes.ai"),
        false,
    )?;
    if origin.scheme() != "https" {
        return Err(Failure::Invalid);
    }
    let base = origin.as_str().trim_end_matches('/');
    let token = c.credential()?;
    let primary = c
        .json(
            c.get(format!("{base}/users/me/subscription_usage"))
                .bearer_auth(token),
        )
        .await?;
    let mut rows = Rows::default();
    collect(&primary, &mut rows, 0);
    if inactive(&primary) {
        rows.description("subscription-status", "Subscription", "Inactive");
        if rows.windows.len() == 1 {
            return Ok(rows);
        }
    }
    if !["monthly", "rolling"]
        .iter()
        .all(|id| rows.windows.iter().any(|w| w.id == *id))
    {
        match c
            .json(c.get(format!("{base}/users/me/quotas")).bearer_auth(token))
            .await
        {
            Ok(data) => {
                let data = payload(&data);
                let definitions = if data.is_array() {
                    list(data)
                } else {
                    list(&data["quotas"])
                };
                if definitions.is_empty() {
                    collect(data, &mut rows, 0);
                }
                if definitions.len() > 32 {
                    rows.partial = true;
                }
                for def in definitions.iter().take(32) {
                    let mut quota = def.clone();
                    let id = text(&def["id"])
                        .or_else(|| text(&def["chute_id"]))
                        .or_else(|| text(&def["chuteId"]));
                    if let Some(id) = id {
                        let mut url = base_url(&format!("{base}/users/me/quota_usage"), false)?;
                        url.path_segments_mut()
                            .map_err(|_| Failure::Invalid)?
                            .push(id);
                        match c.json(c.get(url).bearer_auth(token)).await {
                            Ok(value) => {
                                if let (Some(dst), Some(src)) =
                                    (quota.as_object_mut(), payload(&value).as_object())
                                {
                                    dst.extend(src.clone());
                                }
                            }
                            Err(Failure::Invalid | Failure::Unavailable) => rows.partial = true,
                            Err(reason) => return Err(reason),
                        }
                    }
                    collect(&quota, &mut rows, 0);
                }
            }
            Err(Failure::Invalid | Failure::Unavailable) => rows.partial = true,
            Err(reason) => return Err(reason),
        }
    }
    rows.windows.sort_by_key(|w| match w.id.as_str() {
        "rolling" => 0,
        "monthly" => 1,
        _ => 2,
    });
    Ok(rows)
}

fn inactive(root: &Value) -> bool {
    let data = payload(root);
    let fields = [root, data, &data["subscription"]].map(Fields::new);
    for f in &fields {
        let active = f.find(&[
            "active",
            "isactive",
            "subscriptionactive",
            "hassubscription",
        ]);
        if let Some(flag) = active.as_bool() {
            return !flag;
        }
    }
    fields.iter().any(|f| {
        text(f.find(&["status", "state", "subscriptionstatus"])).is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "inactive" | "expired" | "cancelled" | "canceled" | "none" | "free"
            )
        })
    })
}

fn payload(v: &Value) -> &Value {
    ["data", "result"]
        .iter()
        .map(|s| &v[*s])
        .find(|x| x.is_object() || x.is_array())
        .unwrap_or(v)
}

struct Fields<'a>(BTreeMap<String, &'a Value>);
impl<'a> Fields<'a> {
    fn new(v: &'a Value) -> Self {
        Self(
            v.as_object()
                .into_iter()
                .flat_map(|m| m.iter())
                .map(|(k, v)| {
                    (
                        k.chars()
                            .filter(char::is_ascii_alphanumeric)
                            .map(|b| b.to_ascii_lowercase())
                            .collect(),
                        v,
                    )
                })
                .collect(),
        )
    }
    fn find(&self, names: &[&str]) -> &Value {
        names
            .iter()
            .find_map(|s| self.0.get(*s).copied())
            .unwrap_or(&Value::Null)
    }
    fn numeric(&self, names: &[&str]) -> Option<f64> {
        let item = self.find(names);
        decimal(item).or_else(|| {
            text(item)?
                .replace([',', '$', '%'], "")
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
        })
    }
}

fn collect(v: &Value, rows: &mut Rows, depth: u8) {
    if depth > 4 || rows.windows.len() > 512 {
        return;
    }
    if let Some(items) = v.as_array() {
        for item in items.iter().take(512) {
            collect(item, rows, depth + 1);
        }
        return;
    }
    let fields = Fields::new(v);
    if rows.plan.is_none() {
        rows.plan = text(fields.find(PLAN)).map(str::to_owned);
    }
    for (keys, id, name, minutes) in [
        (ROLLING_PAYLOAD, "rolling", "4-hour quota", 240),
        (MONTHLY_PAYLOAD, "monthly", "Monthly quota", 43200),
    ] {
        let quota = fields.find(keys);
        if quota.is_object() && !rows.windows.iter().any(|w| w.id == id) {
            add(&Fields::new(quota), Some(id), name, minutes, rows);
        }
    }
    add(&fields, None, "Quota", 0, rows);
    for key in ["data", "result", "quotas", "limits", "windows", "items"] {
        if let Some(item) = v.get(key) {
            collect(item, rows, depth + 1);
        }
    }
}

fn add(q: &Fields<'_>, explicit: Option<&str>, label: &str, default_minutes: i64, rows: &mut Rows) {
    let used = q.numeric(USED);
    let remaining = q.numeric(REMAINING);
    let total = q.numeric(LIMIT).or_else(|| Some(used? + remaining?));
    let used = used.or_else(|| Some(total? - remaining?));
    let fraction = |n: f64| if n.abs() < 1. { n * 100. } else { n };
    let percent = q
        .numeric(PERCENT_USED)
        .map(fraction)
        .or_else(|| q.numeric(PERCENT_REMAINING).map(|n| 100. - fraction(n)))
        .or_else(|| ratio(used, total));
    let Some(percent) = percent.filter(|n| *n >= 0.) else {
        return;
    };
    let label = text(q.find(LABEL)).unwrap_or(label);
    let unit = text(q.find(UNIT)).unwrap_or("credits");
    let minutes = [
        (WINDOW_MINUTE, 1.),
        (WINDOW_HOUR, 60.),
        (WINDOW_DAY, 1440.),
        (WINDOW_SECOND, 1. / 60.),
    ]
    .into_iter()
    .find_map(|(names, m)| q.numeric(names).map(|n| n * m))
    .or_else(|| {
        let span = text(q.find(WINDOW_STRING))?.to_ascii_lowercase();
        let (n, unit) = span.split_at(span.find(|c: char| !c.is_ascii_digit() && c != '.')?);
        let unit = unit.trim();
        let multiplier = if unit.starts_with("mo") {
            43200.
        } else if unit.starts_with('h') {
            60.
        } else if unit.starts_with('d') {
            1440.
        } else {
            1.
        };
        Some(n.parse::<f64>().ok()? * multiplier)
    })
    .filter(|n| *n > 0. && *n < i32::MAX as f64)
    .map(|n| n.round() as i64)
    .unwrap_or(default_minutes);
    let name = label.to_ascii_lowercase();
    let id = explicit.map(str::to_owned).unwrap_or_else(|| {
        if minutes == 240 || name.contains("rolling") || name.contains("4h") {
            "rolling".into()
        } else if minutes >= 40320 || name.contains("month") || name.contains("subscription") {
            "monthly".into()
        } else {
            format!("quota.{}", rows.windows.len())
        }
    });
    let reset = q.find(RESET);
    rows.add(Window {
        id,
        name: label.into(),
        duration_minutes: minutes,
        resets_at: date(reset)
            .or_else(|| decimal(reset).and_then(|n| epoch(if n > 1e10 { n / 1000. } else { n }))),
        used_percent: Some(percent.min(100.)),
        unit: Some(unit.into()),
        display_value: used
            .zip(total)
            .map(|(n, t)| format!("{n:.2} / {t:.2} {unit}")),
        ..Default::default()
    });
}
const ROLLING_PAYLOAD: &[&str] = &[
    "rolling",
    "rollingwindow",
    "rolling4h",
    "fourhour",
    "fourhourusage",
    "window4h",
];
const MONTHLY_PAYLOAD: &[&str] = &[
    "monthly",
    "monthlyusage",
    "subscription",
    "subscriptionusage",
    "billingperiod",
];
const LABEL: &[&str] = &[
    "label",
    "name",
    "title",
    "type",
    "quotatype",
    "period",
    "window",
    "windowname",
    "chuteid",
];
const LIMIT: &[&str] = &[
    "limit",
    "cap",
    "max",
    "maximum",
    "quota",
    "quotalimit",
    "monthlycap",
    "monthlylimit",
    "requestlimit",
    "tokenlimit",
    "hardlimit",
    "total",
];
const USED: &[&str] = &[
    "used",
    "usage",
    "usedamount",
    "consumed",
    "consumedamount",
    "current",
    "currentusage",
    "requests",
    "requestcount",
    "tokens",
    "tokenusage",
    "monthlyusage",
];
const REMAINING: &[&str] = &[
    "remaining",
    "available",
    "balance",
    "left",
    "remainingamount",
    "availableamount",
];
const PERCENT_USED: &[&str] = &[
    "percentused",
    "usagepercent",
    "usedpercent",
    "utilization",
    "utilizationpercent",
];
const PERCENT_REMAINING: &[&str] = &["percentremaining", "remainingpercent"];
const RESET: &[&str] = &[
    "resetat",
    "resetsat",
    "resettime",
    "nextresetat",
    "renewsat",
    "renewalat",
    "periodend",
    "currentperiodend",
    "expiresat",
    "windowend",
    "endtime",
];
const UNIT: &[&str] = &["unit", "units", "currency", "quotaunit"];
const PLAN: &[&str] = &[
    "planname",
    "plan",
    "tier",
    "subscriptionplan",
    "subscriptiontier",
];
const WINDOW_MINUTE: &[&str] = &["windowminutes", "periodminutes", "durationminutes"];
const WINDOW_HOUR: &[&str] = &["windowhours", "periodhours", "durationhours"];
const WINDOW_DAY: &[&str] = &["windowdays", "perioddays", "durationdays"];
const WINDOW_SECOND: &[&str] = &["windowseconds", "periodseconds", "durationseconds"];
const WINDOW_STRING: &[&str] = &["window", "period", "interval", "duration"];
