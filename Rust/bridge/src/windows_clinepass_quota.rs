//! Project ordinary limits from the official ClinePass API-key response.
use crate::{
    json_compat::{Object, within_dotnet_json_depth},
    windows_cost_activity::calendar::{days_since_origin, digits},
};
use serde::Deserialize;
use serde_json::{json, value::RawValue};
use std::{ptr, slice};

#[derive(Deserialize)]
struct Response<'a> {
    success: bool,
    #[serde(borrow)]
    data: Object<Data<'a>>,
}

#[derive(Deserialize)]
struct Data<'a> {
    #[serde(borrow)]
    limits: Vec<Object<Limit<'a>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Limit<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(borrow)]
    percent_used: &'a RawValue,
    resets_at: Option<&'a str>,
}

fn utc_millis(timestamp: &str) -> Option<i64> {
    let bytes = timestamp
        .strip_suffix('Z')
        .or_else(|| timestamp.strip_suffix("+00:00"))?
        .as_bytes();
    if bytes.get(10) != Some(&b'T') || bytes.get(13) != Some(&b':') || bytes.get(16) != Some(&b':')
    {
        return None;
    }
    let days = days_since_origin(&bytes[..10])? - days_since_origin(b"1970-01-01")?;
    let hour = digits(bytes, 11, 2)?;
    let minute = digits(bytes, 14, 2)?;
    let second = digits(bytes, 17, 2)?;
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let millis = match bytes.get(19..)? {
        [] => 0,
        [b'.', fraction @ ..] if (1..=3).contains(&fraction.len()) => {
            digits(fraction, 0, fraction.len())? * [100, 10, 1][fraction.len() - 1]
        }
        _ => return None,
    };
    Some((((days * 24 + hour) * 60 + minute) * 60 + second) * 1000 + millis)
}

fn project(body: &[u8]) -> Option<Vec<u8>> {
    if !within_dotnet_json_depth(body) {
        return None;
    }
    let Object(response): Object<Response<'_>> = serde_json::from_slice(body).ok()?;
    let limits = response.data.0.limits;
    if !response.success || limits.len() > 3 {
        return None;
    }
    let mut result = json!({"identity": {"loginMethod": "API key"}});
    for Object(limit) in limits {
        let (key, minutes) = match limit.kind {
            "five_hour" => ("primary", 300),
            "weekly" => ("secondary", 10080),
            "monthly" => ("tertiary", 43200),
            _ => return None,
        };
        let raw = limit.percent_used.get();
        if result.get(key).is_some() || raw.len() > 32 {
            return None;
        }
        let percent: f64 = raw.parse().ok()?;
        if !percent.is_finite() {
            return None;
        }
        let mut window = json!({"usedPercent": if percent <= 0.0 { 0.0 } else { percent.min(100.0) }, "windowMinutes": minutes});
        if let Some(reset) = limit.resets_at {
            window["resetsAt"] = json!(utc_millis(reset)?);
        }
        result[key] = window;
    }
    serde_json::to_vec(&result).ok()
}

/// # Safety
/// The input contains `count` readable bytes. The disjoint output has
/// `capacity` writable bytes. A zero result leaves the buffer untouched so the
/// caller can evaluate the bundled plugin with the same HTTP response.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_clinepass_quota(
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
