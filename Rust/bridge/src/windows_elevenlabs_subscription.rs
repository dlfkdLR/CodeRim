//! Windows displays three fields from the ElevenLabs subscription response.
use crate::json_compat::{Object, within_dotnet_json_depth};
use serde::Deserialize;
use std::slice;

#[derive(Deserialize)]
struct Response {
    character_count: i64,
    character_limit: i64,
    next_character_count_reset_unix: Option<i64>,
}

#[repr(C)]
pub struct Subscription {
    used: i64,
    remaining: i64,
    percent: f64,
    reset_seconds: i64,
}

fn subscription(bytes: &[u8]) -> Option<Subscription> {
    // Leave escaped names, text decoding and deeply nested metadata with the
    // managed reader. An ordinary invoice can contain unused nested objects.
    if !bytes.is_ascii() || bytes.contains(&b'\\') || !within_dotnet_json_depth(bytes) {
        return None;
    }
    let Object(response) = serde_json::from_slice::<Object<Response>>(bytes).ok()?;
    let used = response.character_count;
    let limit = response.character_limit;
    let reset_seconds = response.next_character_count_reset_unix.unwrap_or(0);
    // Above this Unix timestamp the released reader interprets the value as milliseconds.
    if !(0..=1_000_000_000_000_000).contains(&used)
        || !(1..=1_000_000_000_000_000).contains(&limit)
        || !(0..=10_000_000_000).contains(&reset_seconds)
    {
        return None;
    }
    Some(Subscription {
        used,
        remaining: (limit - used).max(0),
        percent: used as f64 / limit as f64 * 100.0,
        reset_seconds,
    })
}

/// # Safety
/// The input must span `length` bytes. The output must be aligned, writable
/// and disjoint from the input. A zero return leaves it untouched.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_elevenlabs_subscription(
    body: *const u8,
    length: usize,
    output: *mut Subscription,
) -> u8 {
    if body.is_null() || output.is_null() || length == 0 || length > 32 * 1024 {
        return 0;
    }
    let Some(value) = subscription(unsafe { slice::from_raw_parts(body, length) }) else {
        return 0;
    };
    unsafe { output.write(value) };
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_overages_and_ignores_invoice_metadata() {
        let usage = subscription(br#"{"character_count":9,"character_limit":4,"open_invoices":[{"amount":2}],"next_character_count_reset_unix":1800000000}"#).unwrap();
        assert_eq!((usage.used, usage.remaining, usage.percent), (9, 0, 225.0));
        assert_eq!(usage.reset_seconds, 1_800_000_000);
    }

    #[test]
    fn leaves_other_numeric_and_date_forms_with_the_released_reader() {
        for body in [
            r#"{"character_count":0,"character_limit":0}"#,
            r#"{"character_count":1e3,"character_limit":2}"#,
            r#"{"character_count":2,"character_count":3,"character_limit":5}"#,
            r#"{"character_count":1,"character_limit":2,"next_character_count_reset_unix":10000000001}"#,
            r#"{"character_count":1,"character_limit":2,"next_character_count_reset_unix":"2026-01-01"}"#,
        ] {
            assert!(subscription(body.as_bytes()).is_none());
        }
    }
}
