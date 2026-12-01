//! Windows projection of the pinned ClawRouter usage ledger.
use crate::json_compat::{Object, within_dotnet_json_depth};
use crate::windows_venice_balance::fixed;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{ptr, slice};

#[derive(Deserialize)]
struct Response {
    budget: Object<Budget>,
    usage: Object<Usage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Budget {
    configured: bool,
    ledger: String,
    window_key: Option<String>,
    limit_micros: Option<i64>,
    spent_micros: Option<i64>,
    remaining_micros: Option<i64>,
}

#[derive(Deserialize)]
struct Usage {
    summary: Object<Summary>,
    providers: Vec<Object<Provider>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    request_count: i64,
    success_count: i64,
    error_count: i64,
    input_tokens: i64,
    output_tokens: i64,
    total_tokens: i64,
    actual_cost_micros: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Provider {
    provider: String,
    request_count: i64,
    success_count: i64,
    error_count: i64,
    total_tokens: i64,
    actual_cost_micros: i64,
}

// Within this range the integral inputs round trip through binary64, and
// conversion to dollars is within half a micro of the original integer.
fn regular(value: i64) -> bool {
    value.unsigned_abs() <= 1 << 48
}

fn dollars(micros: i64) -> f64 {
    micros as f64 / 1_000_000.0
}

fn six_places(micros: i64) -> String {
    let abs = micros.unsigned_abs();
    let sign = if micros < 0 { "-" } else { "" };
    format!("${sign}{}.{:06}", abs / 1_000_000, abs % 1_000_000)
}

fn monthly_reset(key: Option<&str>) -> Option<Option<String>> {
    let Some(key) = key else { return Some(None) };
    if !key.is_ascii() {
        return None;
    }
    let suffix = &key[key.len().saturating_sub(7)..];
    let Some((year, month)) = suffix.split_once('-') else {
        return Some(None);
    };
    if year.len() != 4
        || month.len() != 2
        || !year
            .bytes()
            .chain(month.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Some(None);
    }
    let mut year = year.parse::<u16>().ok()?;
    let mut month = month.parse::<u8>().ok()?;
    if !(1000..9999).contains(&year) || !(1..=12).contains(&month) {
        return None;
    }
    if month == 12 {
        year += 1;
        month = 1;
    } else {
        month += 1;
    }
    Some(Some(format!("{year:04}-{month:02}-01T00:00:00.000Z")))
}

fn project(body: &[u8]) -> Option<Vec<u8>> {
    if !within_dotnet_json_depth(body) {
        return None;
    }
    let Object(Response {
        budget: Object(budget),
        usage: Object(usage),
    }) = serde_json::from_slice(body).ok()?;
    let s = usage.summary.0;
    if ![
        s.request_count,
        s.success_count,
        s.error_count,
        s.input_tokens,
        s.output_tokens,
        s.total_tokens,
        s.actual_cost_micros,
    ]
    .into_iter()
    .all(regular)
        || ![
            budget.limit_micros,
            budget.spent_micros,
            budget.remaining_micros,
        ]
        .into_iter()
        .flatten()
        .all(regular)
    {
        return None;
    }
    let reset = monthly_reset(budget.window_key.as_deref())?;
    let mut providers = usage.providers;
    for Object(row) in &mut providers {
        if !row.provider.is_ascii()
            || ![
                row.request_count,
                row.success_count,
                row.error_count,
                row.total_tokens,
                row.actual_cost_micros,
            ]
            .into_iter()
            .all(regular)
        {
            return None;
        }
        let name = row
            .provider
            .trim_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
        if name.is_empty() {
            row.provider = "Unknown".into();
        } else if name.len() != row.provider.len() {
            row.provider = name.into();
        }
    }
    providers.sort_by_key(|Object(row)| {
        (
            std::cmp::Reverse(row.actual_cost_micros),
            std::cmp::Reverse(row.request_count),
        )
    });
    if providers.windows(2).any(|pair| {
        let (a, b) = (&pair[0].0, &pair[1].0);
        a.actual_cost_micros == b.actual_cost_micros
            && a.request_count == b.request_count
            && a.provider != b.provider
    }) {
        return None;
    } // Equal ranks with different names use the host's localeCompare.
    let mut summary = vec![
        json!({"label":"Requests","value":s.request_count.to_string(),"secondaryValue":format!("{} succeeded · {} failed", s.success_count, s.error_count)}),
        json!({"label":"Tokens","value":s.total_tokens.to_string(),"secondaryValue":format!("{} input · {} output", s.input_tokens, s.output_tokens)}),
        json!({"label":"Actual cost","value":six_places(s.actual_cost_micros)}),
        json!({"label":"Budget ledger","value":budget.ledger}),
    ];
    let mut result = json!({"dataConfidence":"exact","identity":{"organization":format!("{} routed providers",providers.len()),
        "loginMethod":if budget.configured {"Managed monthly budget"} else {"Unmetered"}}});
    if let (Some(spent), Some(limit)) = (budget.spent_micros, budget.limit_micros) {
        if limit > 0 {
            result["primary"] =
                json!({"usedPercent":(dollars(spent) / dollars(limit) * 100.0).max(0.0)});
            if let Some(reset) = &reset {
                result["primary"]["resetsAt"] = json!(reset);
            }
        }
        result["cost"] = json!({"used":dollars(spent),"limit":dollars(limit),"currency":"USD","period":"This month"});
        let mut row = json!({"label":"Monthly budget","value":format!("{} / ${}", six_places(spent), fixed(dollars(limit))?)});
        if let Some(remaining) = budget.remaining_micros {
            row["secondaryValue"] = json!(format!("{} remaining", six_places(remaining)));
        }
        summary.push(row);
    } else if s.actual_cost_micros > 0 {
        result["cost"] =
            json!({"used":dollars(s.actual_cost_micros),"currency":"USD","period":"This month"});
    }
    if result.get("cost").is_some()
        && let Some(reset) = reset
    {
        result["cost"]["resetsAt"] = json!(reset);
    }
    let mut details = vec![json!({"title":"Usage","rows":summary})];
    if !providers.is_empty() {
        // The Windows reading maps detail rows; the plugin's chart is private
        // to its intermediate object and is never consumed by MapProjection.
        let rows: Vec<Value> = providers.into_iter().take(20).map(|Object(row)| json!({
            "label":row.provider, "value":format!("{} requests",row.request_count),
            "secondaryValue":format!("{} · {} tokens",six_places(row.actual_cost_micros),row.total_tokens)
        })).collect();
        details.push(json!({"title":"Routed providers","rows":rows}));
    }
    result["details"] = json!(details);
    serde_json::to_vec(&result).ok()
}

/// # Safety
/// The caller lends `count` readable bytes and a disjoint output of `capacity`
/// bytes. Zero leaves the destination unchanged for evaluation on the original response.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_clawrouter_ledger(
    input: *const u8,
    count: usize,
    output: *mut u8,
    capacity: usize,
) -> usize {
    if input.is_null() || output.is_null() || count > 64 * 1024 {
        return 0;
    }
    let Some(bytes) = project(unsafe { slice::from_raw_parts(input, count) }) else {
        return 0;
    };
    if bytes.len() > capacity {
        return 0;
    }
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), output, bytes.len()) };
    bytes.len()
}
