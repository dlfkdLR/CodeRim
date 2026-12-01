//! Official Synthetic quota snapshots produced by the pinned plugin. The caller
//! replays the buffered response with that plugin for ambiguous JS conversions.
use crate::windows_venice_balance::ascii_number;
use serde::Serialize;
use serde_json::{Value, json, value::RawValue};
use std::{collections::BTreeMap, ptr, slice};

type Fields<'a> = BTreeMap<String, &'a RawValue>;
type Parsed<T> = Result<T, ()>;

const PERCENT: &[&str] = &[
    "percentUsed",
    "usedPercent",
    "usagePercent",
    "usage_percent",
    "used_percent",
    "percent_used",
    "percent",
];
const LEFT_PERCENT: &[&str] = &[
    "percentRemaining",
    "remainingPercent",
    "remaining_percent",
    "percent_remaining",
];
const LIMIT: &[&str] = &[
    "limit",
    "messageLimit",
    "message_limit",
    "messages",
    "maxRequests",
    "max_requests",
    "requestLimit",
    "request_limit",
    "quota",
    "max",
    "total",
    "capacity",
    "allowance",
];
const USED: &[&str] = &[
    "used",
    "usage",
    "usedMessages",
    "used_messages",
    "messagesUsed",
    "messages_used",
    "requests",
    "requestCount",
    "request_count",
    "consumed",
    "spent",
];
const LEFT: &[&str] = &["remaining", "left", "available", "balance"];
const RESET: &[&str] = &[
    "resetAt",
    "reset_at",
    "resetsAt",
    "resets_at",
    "renewAt",
    "renew_at",
    "renewsAt",
    "renews_at",
    "nextTickAt",
    "next_tick_at",
    "nextRegenAt",
    "next_regen_at",
    "periodEnd",
    "period_end",
    "expiresAt",
    "expires_at",
    "endAt",
    "end_at",
];
const PLAN: &[&str] = &[
    "plan",
    "planName",
    "plan_name",
    "subscription",
    "subscriptionPlan",
    "tier",
    "package",
    "packageName",
];

fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\x0b' | '\x0c' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn text(value: &RawValue) -> Parsed<Option<String>> {
    if !value.get().starts_with('"') {
        return Ok(None);
    }
    let s: String = serde_json::from_str(value.get()).map_err(|_| ())?;
    // The bundled Jint version trims NEL differently from ECMAScript.
    if s.contains('\u{85}') {
        return Err(());
    }
    let trimmed = s.trim_matches(js_space);
    Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
}

fn first_text(fields: &Fields<'_>, keys: &[&str]) -> Parsed<Option<String>> {
    for key in keys {
        if let Some(raw) = fields.get(*key)
            && let Some(s) = text(raw)?
        {
            return Ok(Some(s));
        }
    }
    Ok(None)
}

fn number(raw: &RawValue, currency: bool) -> Parsed<Option<f64>> {
    let value = raw.get();
    if value.starts_with('"') {
        let string: String = serde_json::from_str(value).map_err(|_| ())?;
        let digits = string.trim_matches(js_space);
        if currency {
            let stripped = digits.replace(['$', ','], "");
            let digits = stripped.trim_matches(js_space);
            if digits.is_empty() {
                return Ok(Some(0.0));
            }
            return ascii_number(digits);
        }
        if digits.is_empty() {
            return Ok(None);
        }
        return ascii_number(digits);
    }
    if value.starts_with(|c: char| c == '-' || c.is_ascii_digit()) {
        return ascii_number(value);
    }
    Ok(None)
}

fn first(fields: &Fields<'_>, keys: &[&str], currency: bool) -> Parsed<Option<f64>> {
    for key in keys {
        if let Some(raw) = fields.get(*key)
            && let Some(n) = number(raw, currency)?
        {
            return Ok(Some(n));
        }
    }
    Ok(None)
}

fn fields<'a>(raw: Option<&'a RawValue>) -> Parsed<Fields<'a>> {
    match raw {
        Some(r) if r.get().starts_with('{') => serde_json::from_str(r.get()).map_err(|_| ()),
        _ => Ok(Fields::new()),
    }
}

fn minutes(fields: &Fields<'_>) -> Parsed<Option<i32>> {
    let mut value = None;
    for (keys, scale) in [
        (
            [
                "windowMinutes",
                "window_minutes",
                "periodMinutes",
                "period_minutes",
            ],
            1.0,
        ),
        (
            ["windowHours", "window_hours", "periodHours", "period_hours"],
            60.0,
        ),
        (
            ["windowDays", "window_days", "periodDays", "period_days"],
            1440.0,
        ),
        (
            [
                "windowSeconds",
                "window_seconds",
                "periodSeconds",
                "period_seconds",
            ],
            0.0,
        ),
    ] {
        if let Some(n) = first(fields, &keys, false)? {
            value = Some(if scale == 0.0 { n / 60.0 } else { n * scale });
            break;
        }
    }
    if value.is_none()
        && let Some(s) = first_text(
            fields,
            &[
                "window",
                "windowLabel",
                "window_label",
                "period",
                "periodLabel",
                "period_label",
            ],
        )?
    {
        let joined: String = s
            .chars()
            .filter(|c| !js_space(*c))
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let cut = joined
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(joined.len());
        let (digits, unit) = joined.split_at(cut);
        let scale = match unit {
            "m" | "min" | "mins" | "minute" | "minutes" => 1.0,
            "h" | "hr" | "hrs" | "hour" | "hours" => 60.0,
            "d" | "day" | "days" => 1440.0,
            _ => return Ok(None),
        };
        if digits.ends_with('.') {
            return Ok(None);
        }
        if let Ok(n) = digits.parse::<f64>() {
            value = Some(n * scale);
        }
    }
    let Some(n) = value else { return Ok(None) };
    if !n.is_finite() || n.abs() > i32::MAX as f64 {
        return Err(());
    }
    let floor = n.floor();
    Ok(Some(
        (if n - floor >= 0.5 { floor + 1.0 } else { floor }) as i32,
    ))
}

fn reset(fields: &Fields<'_>) -> Parsed<Option<Value>> {
    for key in RESET {
        let Some(raw) = fields.get(*key) else {
            continue;
        };
        let value = raw.get();
        if value.starts_with('"') {
            let s: String = serde_json::from_str(value).map_err(|_| ())?;
            if s.len() >= 20 && s.as_bytes().get(10) == Some(&b'T') {
                return Ok(Some(Value::String(s)));
            }
        }
        if let Some(n) = number(raw, false)?
            && n > 1e9
        {
            let ms = if n > 1e12 { n } else { n * 1000.0 };
            if ms > 253402300799999.0 {
                return Err(());
            }
            return Ok(Some(json!(ms.trunc() as i64)));
        }
        if value.starts_with('"') {
            return Err(());
        }
    }
    Ok(None)
}

fn description(m: i32) -> Option<String> {
    if m <= 0 {
        return None;
    }
    let (n, unit) = if m % 1440 == 0 {
        (m / 1440, "day")
    } else if m % 60 == 0 {
        (m / 60, "hour")
    } else {
        (m, "minute")
    };
    Some(format!(
        "{n} {unit}{} window",
        if n == 1 { "" } else { "s" }
    ))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    used_percent: f64,
    window_minutes: Option<i32>,
    resets_at: Option<Value>,
    reset_description: Option<String>,
}

struct Quota {
    window: Window,
    cost: Option<Value>,
}

enum Entry {
    Branch,
    EmptyQuota,
    Quota(Quota),
}

// JSON.stringify used by the plugin emits zero for either sign.
fn script_number(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

fn parse(fields: &Fields<'_>) -> Parsed<Entry> {
    let normalize = |n: f64| if n <= 1.0 { n * 100.0 } else { n };
    let percent = first(fields, PERCENT, false)?;
    let remaining_percent = first(fields, LEFT_PERCENT, false)?;
    let limit = first(fields, LIMIT, false)?;
    let used = first(fields, USED, false)?;
    let left = first(fields, LEFT, false)?;
    if [percent, remaining_percent, limit, used, left]
        .iter()
        .all(Option::is_none)
    {
        return Ok(Entry::Branch);
    }
    let percent = percent
        .map(normalize)
        .or_else(|| remaining_percent.map(|p| 100.0 - normalize(p)))
        .or_else(|| {
            let limit = limit.or_else(|| Some(used? + left?))?;
            let used = used.or_else(|| Some(limit - left?))?;
            (limit > 0.0).then(|| ((used / limit) * 100.0).max(0.0))
        });
    let Some(percent) = percent else {
        return Ok(Entry::EmptyQuota);
    };
    if !percent.is_finite() {
        return Err(());
    }
    let used_percent = script_number(percent.clamp(0.0, 100.0));
    let window_minutes = minutes(fields)?;
    let resets_at = reset(fields)?;
    let reset_description = if resets_at.is_none() {
        window_minutes.and_then(description)
    } else {
        None
    };
    let cost = if let Some(limit) = first(fields, &["maxCredits", "max_credits"], true)? {
        let explicit = first(fields, &["usedCredits", "used_credits"], true)?;
        let left = first(fields, &["remainingCredits", "remaining_credits"], true)?;
        let used = explicit
            .or_else(|| left.map(|n| (limit - n).max(0.0)))
            .unwrap_or(used_percent * limit / 100.0);
        if !used.is_finite() {
            return Err(());
        }
        Some(
            json!({"used":script_number(used),"limit":script_number(limit),"period":"Weekly","currency":"USD"}),
        )
    } else {
        None
    };
    Ok(Entry::Quota(Quota {
        window: Window {
            used_percent,
            window_minutes,
            resets_at,
            reset_description,
        },
        cost,
    }))
}

fn collect(
    raw: &RawValue,
    depth: usize,
    budget: &mut usize,
    slots: &mut Vec<Option<Window>>,
    cost: &mut Option<Value>,
) -> Parsed<bool> {
    if depth > 24 || *budget == 0 {
        return Err(());
    }
    *budget -= 1;
    let v = raw.get();
    let values = if v.starts_with('{') {
        let object: Fields<'_> = serde_json::from_str(v).map_err(|_| ())?;
        match parse(&object)? {
            Entry::Quota(q) => {
                if cost.is_none() {
                    *cost = q.cost;
                }
                if slots.len() < 3 {
                    slots.push(Some(q.window));
                }
                return Ok(true);
            }
            Entry::EmptyQuota => return Ok(true),
            Entry::Branch => {}
        }
        let mut items = object.into_iter().collect::<Vec<_>>();
        items.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
        items
            .into_iter()
            .map(|(_, value)| value)
            .collect::<Vec<_>>()
    } else if v.starts_with('[') {
        serde_json::from_str(v).map_err(|_| ())?
    } else {
        return Ok(false);
    };
    let mut found = false;
    for value in values {
        found |= collect(value, depth + 1, budget, slots, cost)?;
    }
    Ok(found)
}

fn project(data: &[u8]) -> Parsed<Vec<u8>> {
    if !crate::json_compat::within_dotnet_json_depth(data) {
        return Err(());
    }
    let raw: &RawValue = serde_json::from_slice(data).map_err(|_| ())?;
    let array = raw.get().starts_with('[');
    let root = fields(Some(raw))?;
    let data = fields(root.get("data").copied())?;
    let root_search = fields(root.get("search").copied())?;
    let data_search = fields(data.get("search").copied())?;
    let mut slots = Vec::with_capacity(3);
    let mut cost = None;
    let mut named = false;
    for pair in [
        [
            root.get("rollingFiveHourLimit"),
            data.get("rollingFiveHourLimit"),
        ],
        [root.get("weeklyTokenLimit"), data.get("weeklyTokenLimit")],
        [root_search.get("hourly"), data_search.get("hourly")],
    ] {
        let mut window = None;
        for item in pair.into_iter().flatten() {
            let object = fields(Some(item))?;
            if object.contains_key("__proto__") {
                return Err(());
            }
            match parse(&object)? {
                Entry::Branch => continue,
                Entry::EmptyQuota => {}
                Entry::Quota(q) => {
                    window = Some(q.window);
                    if cost.is_none() {
                        cost = q.cost;
                    }
                }
            }
            named = true;
            break;
        }
        slots.push(window);
    }
    if !named {
        slots.clear();
        let mut budget = 1024;
        if array {
            collect(raw, 0, &mut budget, &mut slots, &mut cost)?;
        } else {
            for (object, keys) in [
                (
                    &root,
                    &[
                        "quotas",
                        "quota",
                        "limits",
                        "usage",
                        "entries",
                        "subscription",
                        "data",
                    ][..],
                ),
                (
                    &data,
                    &[
                        "quotas",
                        "quota",
                        "limits",
                        "usage",
                        "entries",
                        "subscription",
                    ][..],
                ),
            ] {
                let mut found = false;
                for key in keys {
                    if let Some(value) = object.get(*key)
                        && collect(value, 0, &mut budget, &mut slots, &mut cost)?
                    {
                        found = true;
                        break;
                    }
                }
                if found {
                    break;
                }
            }
        }
    }
    if !slots.iter().any(Option::is_some) {
        return Err(());
    }
    let plan = match first_text(&root, PLAN)? {
        Some(s) => Some(s),
        None => first_text(&data, PLAN)?,
    };
    let mut windows = slots.into_iter();
    serde_json::to_vec(&json!({"primary":windows.next().flatten(),"secondary":windows.next().flatten(),"tertiary":windows.next().flatten(),"identity":{"loginMethod":plan},"cost":cost})).map_err(|_| ())
}

/// # Safety
/// The input must be readable for `count` bytes and the disjoint output writable
/// for `capacity` bytes. A zero return leaves that buffer untouched.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_synthetic_quota(
    data: *const u8,
    count: usize,
    output: *mut u8,
    capacity: usize,
) -> usize {
    if data.is_null() || output.is_null() || count > 64 * 1024 {
        return 0;
    }
    let Ok(projected) = project(unsafe { slice::from_raw_parts(data, count) }) else {
        return 0;
    };
    if projected.len() > capacity {
        return 0;
    }
    unsafe {
        ptr::copy_nonoverlapping(projected.as_ptr(), output, projected.len());
    }
    projected.len()
}
