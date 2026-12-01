//! Project the official Crof usage reply into the pinned plugin's two windows.
use crate::{json_compat::Object, windows_venice_balance::fixed};
use serde::Deserialize;
use serde_json::{json, value::RawValue};
use std::{ptr, slice};

#[derive(Deserialize)]
struct Usage<'a> {
    #[serde(borrow)]
    credits: &'a RawValue,
    #[serde(borrow)]
    requests_plan: Option<&'a RawValue>,
    #[serde(borrow)]
    usable_requests: Option<&'a RawValue>,
}

fn number(raw: &RawValue) -> Option<f64> {
    let n = raw.get().parse::<f64>().ok()?;
    n.is_finite().then_some(n)
}

fn project(body: &[u8]) -> Option<Vec<u8>> {
    if !crate::json_compat::within_dotnet_json_depth(body) {
        return None;
    }
    let Object(usage): Object<Usage<'_>> = serde_json::from_slice(body).ok()?;
    let credits = number(usage.credits)?.max(0.0);
    let plan = match usage.requests_plan {
        Some(raw) => Some(number(raw)?),
        None => None,
    };
    let remaining = match usage.usable_requests {
        Some(raw) => Some(number(raw)?),
        None => None,
    };
    let dollars = fixed((credits * 100.0).floor() / 100.0)?;
    let balance = json!({
        "usedPercent": if credits > 0.0 { 0 } else { 100 },
        "resetDescription": format!("${dollars}"),
    });
    let mut result = json!({ "identity": { "loginMethod": "API key" } });
    if let (Some(plan), Some(remaining)) = (plan, remaining) {
        let requests = remaining.max(0.0);
        if requests >= 1e21 {
            return None;
        }
        let text = if requests.fract() == 0.0 {
            format!("{requests:.0}")
        } else {
            fixed(requests)?
        };
        let percent_left = if plan > 0.0 {
            ((requests.min(plan) / plan * 100.0).floor()).clamp(0.0, 100.0)
        } else {
            0.0
        };
        result["primary"] = json!({
            "usedPercent": 100.0 - percent_left,
            "windowMinutes": 1440, "resetsAt": true,
            "resetDescription": format!("{text} requests left"),
        });
        result["secondary"] = balance;
    } else {
        result["primary"] = balance;
    }
    serde_json::to_vec(&result).ok()
}

/// # Safety
/// The input points to `count` readable bytes and the disjoint output points to
/// `capacity` writable bytes. Zero requests buffered plugin evaluation and
/// leaves the output untouched.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_crof_quota(
    input: *const u8,
    count: usize,
    output: *mut u8,
    capacity: usize,
) -> usize {
    if input.is_null() || output.is_null() || count > 64 * 1024 {
        return 0;
    }
    let Some(json) = project(unsafe { slice::from_raw_parts(input, count) }) else {
        return 0;
    };
    if json.len() > capacity {
        return 0;
    }
    unsafe { ptr::copy_nonoverlapping(json.as_ptr(), output, json.len()) };
    json.len()
}
