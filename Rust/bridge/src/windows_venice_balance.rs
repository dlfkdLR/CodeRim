//! The billing projection for the pinned Venice provider. Unusual JavaScript
//! number/string conversions use the bundled script on the already-read body.
use crate::json_compat::Object;
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{borrow::Cow, ptr, slice};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Balance<'a> {
    can_consume: bool,
    #[serde(borrow)]
    consumption_currency: Option<Cow<'a, str>>,
    #[serde(borrow)]
    balances: Object<Amounts<'a>>,
    #[serde(borrow)]
    diem_epoch_allocation: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Amounts<'a> {
    #[serde(borrow)]
    usd: Option<&'a RawValue>,
    #[serde(borrow)]
    diem: Option<&'a RawValue>,
}

fn number(raw: Option<&RawValue>) -> Result<Option<f64>, ()> {
    let Some(raw) = raw else { return Ok(None) };
    let value = raw.get();
    let text: Cow<'_, str> = if value.starts_with('"') {
        let text: Cow<'_, str> = serde_json::from_str(value).map_err(|_| ())?;
        if text.is_empty() {
            return Ok(None);
        }
        text
    } else {
        Cow::Borrowed(value)
    };
    ascii_number(&text)
}

pub(super) fn ascii_number(text: &str) -> Result<Option<f64>, ()> {
    if !text.is_ascii() {
        return Err(());
    }
    let digits = text.trim_matches([' ', '\n', '\r', '\t', '\x0b', '\x0c']);
    if digits.is_empty() {
        return Ok(Some(0.0));
    }
    if let Some((prefix, digits)) = digits.split_at_checked(2) {
        let radix = match prefix {
            "0x" | "0X" => Some(16),
            "0o" | "0O" => Some(8),
            "0b" | "0B" => Some(2),
            _ => None,
        };
        if let Some(radix) = radix {
            if digits.is_empty()
                || digits.len() > 8
                || !digits.bytes().all(|b| (b as char).is_digit(radix))
            {
                return Err(());
            }
            // The bundled engine has its own overflow policy for larger radix literals.
            return u16::from_str_radix(digits, radix)
                .map(|n| Some(n as f64))
                .map_err(|_| ());
        }
    }
    // Rust accepts case-insensitive NaN/Inf spellings. JavaScript's finite
    // decimal form only has digits, signs, an exponent and a decimal point.
    if !digits
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'))
    {
        return Err(());
    }
    let n: f64 = digits.parse().map_err(|_| ())?;
    n.is_finite().then_some(Some(n)).ok_or(())
}

// ECMAScript toFixed rounds the magnitude of the precise binary64 value,
// breaking ties upward. Ordinary Rust formatting uses ties-to-even.
pub(super) fn fixed(number: f64) -> Option<String> {
    let magnitude = number.abs();
    if magnitude >= 1e21 {
        return None;
    }
    let cents = if magnitude < 0.005 {
        0
    } else {
        let bits = magnitude.to_bits();
        let mantissa = u128::from((bits & ((1 << 52) - 1)) | (1 << 52)) * 100;
        let shift = ((bits >> 52) & 0x7ff) as i32 - 1023 - 52;
        if shift >= 0 {
            mantissa << shift
        } else {
            (mantissa + (1 << (-shift - 1))) >> -shift
        }
    };
    let sign = if number < 0.0 { "-" } else { "" };
    Some(format!("{sign}{}.{:02}", cents / 100, cents % 100))
}

fn project(data: &[u8]) -> Option<(f64, String)> {
    if !crate::json_compat::within_dotnet_json_depth(data) {
        return None;
    }
    let Object(parsed): Object<Balance<'_>> = serde_json::from_slice(data).ok()?;
    let currency = parsed.consumption_currency.as_deref().unwrap_or_default();
    if !currency.is_ascii() {
        return None;
    }
    let usd = number(parsed.balances.0.usd).ok()?;
    let diem = number(parsed.balances.0.diem).ok()?;
    let allocation = number(parsed.diem_epoch_allocation).ok()?;
    if !parsed.can_consume {
        return Some((100.0, "Balance unavailable for API calls".into()));
    }
    let is_usd = currency.eq_ignore_ascii_case("USD");
    if is_usd && let Some(dollars) = usd.filter(|n| *n > 0.0) {
        return Some((0.0, format!("${} USD remaining", fixed(dollars)?)));
    }
    if !is_usd && let (Some(left), Some(limit)) = (diem, allocation.filter(|n| *n > 0.0)) {
        let percent = (((limit - left) / limit) * 100.0).max(0.0);
        if !percent.is_finite() {
            return None;
        }
        return Some((
            percent,
            format!("DIEM {} / {} epoch allocation", fixed(left)?, fixed(limit)?),
        ));
    }
    if let Some(left) = diem.filter(|n| *n > 0.0) {
        return Some((0.0, format!("DIEM {} remaining", fixed(left)?)));
    }
    if let Some(left) = usd.filter(|n| *n > 0.0) {
        return Some((0.0, format!("${} USD remaining", fixed(left)?)));
    }
    Some((100.0, "No Venice API balance available".into()))
}

/// # Safety
/// The input is readable for `count` bytes. The disjoint outputs must be
/// writable for one double and `capacity` bytes. A zero return changes neither.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_venice_balance(
    data: *const u8,
    count: usize,
    percent: *mut f64,
    output: *mut u8,
    capacity: usize,
) -> usize {
    if data.is_null() || count > 2 * 1024 * 1024 || percent.is_null() || output.is_null() {
        return 0;
    }
    let Some((value, description)) = project(unsafe { slice::from_raw_parts(data, count) }) else {
        return 0;
    };
    if description.len() > capacity {
        return 0;
    }
    unsafe {
        ptr::copy_nonoverlapping(description.as_ptr(), output, description.len());
        *percent = value;
    }
    description.len()
}
