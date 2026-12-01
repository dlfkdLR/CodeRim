//! The Windows Moonshot balance reader handles the ordinary response without a JSON DOM.
//! Unsupported responses go through the release parser, including its duplicate-field checks.
use crate::json_compat::Object;
use serde::Deserialize;
use serde_json::value::RawValue;
use std::slice;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response<'a> {
    code: i32,
    status: bool,
    #[serde(rename = "scode", borrow)]
    _scode: &'a str,
    #[serde(borrow)]
    data: Object<Amounts<'a>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Amounts<'a> {
    #[serde(borrow)]
    available_balance: &'a RawValue,
    #[serde(borrow)]
    cash_balance: &'a RawValue,
    #[serde(borrow)]
    voucher_balance: &'a RawValue,
}

#[repr(C)]
pub struct Balance {
    available: f64,
    cash: f64,
}

fn decimal(raw: &RawValue) -> Option<f64> {
    let text = raw.get();
    // Keep extended decimal representations, exponents and non-numbers with
    // System.Text.Json. These bounded simple decimals round to binary64 directly.
    if text.len() > 17
        || !text
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'-'))
        || text.bytes().filter(u8::is_ascii_digit).count() > 15
    {
        return None;
    }
    text.parse().ok()
}

fn balance(bytes: &[u8]) -> Option<Balance> {
    let Object(response) = serde_json::from_slice::<Object<Response>>(bytes).ok()?;
    if response.code != 0 || !response.status {
        return None;
    }
    let amounts = response.data.0;
    decimal(amounts.voucher_balance)?;
    Some(Balance {
        available: decimal(amounts.available_balance)?,
        cash: decimal(amounts.cash_balance)?,
    })
}

/// # Safety
/// `body` must span `length` readable bytes. `output` must point to aligned,
/// disjoint writable storage for one balance. Zero leaves that storage untouched.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_moonshot_balance(
    body: *const u8,
    length: usize,
    output: *mut Balance,
) -> u8 {
    if body.is_null() || output.is_null() || length == 0 || length > 4096 {
        return 0;
    }
    let Some(value) = balance(unsafe { slice::from_raw_parts(body, length) }) else {
        return 0;
    };
    unsafe { output.write(value) };
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = r#"{"code":0,"status":true,"scode":"ok","data":{"available_balance":-0,"voucher_balance":2.5,"cash_balance":-2.75}}"#;

    #[test]
    fn amounts_keep_the_sign_of_zero_and_deficit() {
        let value = balance(OK.as_bytes()).unwrap();
        assert_eq!(value.available.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(value.cash, -2.75);
    }

    #[test]
    fn falls_back_before_a_partial_or_ambiguous_reading() {
        for bad in [
            OK.replace(r#""code":0"#, r#""code":1,"code":0"#),
            OK.replace(r#""scode":"ok""#, r#""extra":1,"scode":"ok""#),
            OK.replace(
                r#""cash_balance":-2.75"#,
                r#""cash_balance":0,"cash_balance":-2.75"#,
            ),
            OK.replace("2.5", "1e-20"),
            OK.replace("2.5", "null"),
            OK.replace("2.5", "1234567890123456"),
            OK.replace("true", "false"),
            r#"[0,true,"ok",[1,2,3]]"#.to_owned(),
        ] {
            assert!(balance(bad.as_bytes()).is_none());
        }
    }
}
