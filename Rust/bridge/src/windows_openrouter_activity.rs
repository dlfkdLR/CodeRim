//! Bounded projection of official OpenRouter activity. Unsupported vendor shapes
//! return to the bundled script, which retains the original response and errors.
use crate::{
    json_compat::{Object, within_dotnet_json_depth},
    windows_cost_activity::calendar::days_since_origin,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::{collections::HashMap, ptr, slice};

const MAX_BYTES: usize = 384 * 1024;
const MAX_ROWS: usize = 1280;
const SAFE_INTEGER: u64 = (1 << 53) - 1;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page<'a> {
    #[serde(borrow)]
    data: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row<'a> {
    #[serde(rename = "cached_tokens")]
    _cached_tokens: Option<u64>,
    date: &'a str,
    model_permaslug: Option<&'a str>,
    model: Option<&'a str>,
    endpoint_id: Option<&'a str>,
    provider_name: Option<&'a str>,
    workspace_id: Option<&'a str>,
    #[serde(borrow)]
    prompt_tokens: &'a RawValue,
    #[serde(borrow)]
    completion_tokens: &'a RawValue,
    #[serde(borrow)]
    reasoning_tokens: Option<&'a RawValue>,
    #[serde(borrow)]
    requests: &'a RawValue,
    #[serde(borrow)]
    usage: &'a RawValue,
    #[serde(borrow)]
    byok_usage_inference: Option<&'a RawValue>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry<'a> {
    date: &'a str,
    input_tokens: u64,
    output_tokens: u64,
    reasoning_tokens: Option<u64>,
    requests: u64,
    cost: f64,
    estimated_cost: f64,
    model: Option<&'a str>,
}

fn amount(raw: &RawValue) -> Option<f64> {
    let num = raw.get().parse::<f64>().ok()?;
    (num.is_finite() && num >= 0.0).then_some(num)
}

fn count(raw: &RawValue) -> Option<u64> {
    let n = amount(raw)?;
    (n <= SAFE_INTEGER as f64 && n.fract() == 0.0).then_some(n as u64)
}

fn trim_ascii(s: &str) -> Option<&str> {
    s.is_ascii()
        .then(|| s.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b'))
}

fn day(text: &str) -> Option<(&str, i64)> {
    let text = trim_ascii(text)?;
    let date = text.get(..10)?;
    if text.len() != 10 {
        let time = text.as_bytes().get(10..)?;
        if time.len() != 9
            || time[0] != b' '
            || time[3] != b':'
            || time[6] != b':'
            || ![1, 2, 4, 5, 7, 8].iter().all(|&i| time[i].is_ascii_digit())
        {
            return None;
        }
    }
    Some((date, days_since_origin(date.as_bytes())?))
}

fn project(history: &[u8], latest: &[u8], end: &[u8]) -> Option<Vec<u8>> {
    let end_day = days_since_origin(end)?;
    let end_text = std::str::from_utf8(end).ok()?;
    if !within_dotnet_json_depth(history) || !within_dotnet_json_depth(latest) {
        return None;
    }
    let Object(first): Object<Page<'_>> = serde_json::from_slice(history).ok()?;
    let Object(last): Object<Page<'_>> = serde_json::from_slice(latest).ok()?;
    let rows = first.data.len().checked_add(last.data.len())?;
    if !(16..=MAX_ROWS).contains(&rows) {
        return None;
    }
    let mut entries = Vec::with_capacity(rows);
    let mut seen = HashMap::with_capacity(rows);
    let mut totals = [0u64; 4];
    let mut total_cost = 0.0;
    let mut total_estimated = 0.0;
    for raw in first.data.into_iter().chain(last.data) {
        let Object(r): Object<Row<'_>> = serde_json::from_str(raw.get()).ok()?;
        let (date, ordinal) = day(r.date)?;
        if ordinal > end_day {
            return None;
        }
        let model = match r.model_permaslug.or(r.model) {
            Some(value) => Some(trim_ascii(value)?).filter(|s| !s.is_empty()),
            None => None,
        };
        if model.is_some_and(|s| s.len() > 64) {
            return None;
        }
        if [r.endpoint_id, r.provider_name, r.workspace_id]
            .into_iter()
            .flatten()
            .any(|value| value.len() > 256)
        {
            return None;
        }
        let id = (
            date,
            model,
            r.endpoint_id.filter(|s| !s.is_empty()),
            r.provider_name.filter(|s| !s.is_empty()),
            r.workspace_id.filter(|s| !s.is_empty()),
        );
        let input = count(r.prompt_tokens)?;
        let output = count(r.completion_tokens)?;
        let reasoning = match r.reasoning_tokens {
            Some(raw) => Some(count(raw)?),
            None => None,
        };
        let requests = count(r.requests)?;
        let metered = amount(r.usage)?;
        let estimated = match r.byok_usage_inference {
            Some(raw) => amount(raw)?,
            None => 0.0,
        };
        let cost = metered + estimated;
        if reasoning.is_some_and(|n| n > output)
            || input + output > SAFE_INTEGER
            || !cost.is_finite()
        {
            return None;
        }
        // The script skips older dates before validating their counters. If
        // an older row has an unusual shape it can still be handled by script.
        if ordinal < end_day - 29 {
            continue;
        }
        let signature = (input, output, reasoning, requests, metered, estimated);
        if let Some(old) = seen.insert(id, signature) {
            if old != signature {
                return None;
            }
            continue;
        }
        for (sum, n) in
            totals
                .iter_mut()
                .zip([input, output, reasoning.unwrap_or_default(), requests])
        {
            *sum += n;
            if *sum > SAFE_INTEGER {
                return None;
            }
        }
        if totals[0] + totals[1] > SAFE_INTEGER {
            return None;
        }
        total_cost += cost;
        total_estimated += estimated;
        if !total_cost.is_finite() || !total_estimated.is_finite() {
            return None;
        }
        entries.push(Entry {
            date,
            input_tokens: input,
            output_tokens: output,
            reasoning_tokens: reasoning,
            requests,
            cost,
            estimated_cost: estimated,
            model,
        });
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct History<'a> {
        currency: &'static str,
        history_days: u8,
        history_label: &'static str,
        window_end: &'a str,
        entries: Vec<Entry<'a>>,
    }
    serde_json::to_vec(&History {
        currency: "USD",
        history_days: 30,
        history_label: "Last 30 days (UTC)",
        window_end: end_text,
        entries,
    })
    .ok()
}

fn project_utf16(history: &[u16], latest: &[u16], end: &[u16; 10]) -> Option<Vec<u8>> {
    // Serde borrows text from one bounded allocation. Both the input and the
    // projection temporaries drop here before the caller receives the result.
    let mut ascii = Vec::with_capacity(history.len() + latest.len());
    for &unit in history.iter().chain(latest) {
        if unit > 0x7f {
            return None;
        }
        ascii.push(unit as u8);
    }
    let mut date = [0; 10];
    for (dst, &unit) in date.iter_mut().zip(end) {
        *dst = u8::try_from(unit).ok()?;
    }
    let (first, second) = ascii.split_at(history.len());
    project(first, second, &date)
}

/// # Safety
/// Inputs are aligned UTF-16 buffers readable for their stated lengths; end
/// contains ten units. The result slot is writable and disjoint from the
/// inputs. On success the caller owns the returned byte slice and must release
/// it exactly once with its original length. No input reference is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_openrouter_activity_utf16(
    history: *const u16,
    history_len: usize,
    latest: *const u16,
    latest_len: usize,
    end: *const [u16; 10],
    result: *mut *mut u8,
) -> usize {
    if result.is_null() {
        return 0;
    }
    unsafe { result.write(ptr::null_mut()) };
    if history.is_null()
        || latest.is_null()
        || end.is_null()
        || history_len.saturating_add(latest_len) > MAX_BYTES
    {
        return 0;
    }
    let (history, latest, end) = unsafe {
        (
            slice::from_raw_parts(history, history_len),
            slice::from_raw_parts(latest, latest_len),
            &*end,
        )
    };
    let Some(bytes) = project_utf16(history, latest, end) else {
        return 0;
    };
    let bytes = bytes.into_boxed_slice();
    let length = bytes.len();
    unsafe { result.write(Box::into_raw(bytes).cast()) };
    length
}

/// # Safety
/// A non-null pointer and length must be the original pair returned by
/// cr_windows_openrouter_activity_utf16, and must not have been released.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_free_openrouter_activity(bytes: *mut u8, length: usize) {
    if !bytes.is_null() {
        unsafe { drop(Box::from_raw(ptr::slice_from_raw_parts_mut(bytes, length))) };
    }
}

// Older migration hosts supply a byte buffer while an update or rollback replaces files.
/// # Safety
/// The first two input buffers are readable for their given lengths, the date
/// for ten bytes, and the disjoint output for its stated capacity. Zero leaves
/// output unchanged and requests the existing script calculation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_openrouter_activity(
    history: *const u8,
    history_len: usize,
    latest: *const u8,
    latest_len: usize,
    end: *const u8,
    output: *mut u8,
    capacity: usize,
) -> usize {
    if history.is_null()
        || latest.is_null()
        || end.is_null()
        || output.is_null()
        || history_len.saturating_add(latest_len) > MAX_BYTES
    {
        return 0;
    }
    let (history, latest, end) = unsafe {
        (
            slice::from_raw_parts(history, history_len),
            slice::from_raw_parts(latest, latest_len),
            slice::from_raw_parts(end, 10),
        )
    };
    let Some(result) = project(history, latest, end) else {
        return 0;
    };
    if result.len() > capacity {
        return 0;
    }
    unsafe { ptr::copy_nonoverlapping(result.as_ptr(), output, result.len()) };
    result.len()
}
