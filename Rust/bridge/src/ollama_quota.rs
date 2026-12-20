//! Public Ollama usage JSON only. The hosts retain transport, accounts and labels.
use crate::json_compat::Object;
use serde::Deserialize;
use serde_json::value::RawValue;
#[cfg(target_os = "macos")]
use std::ffi::c_void;
use std::slice;

const WINDOWS_CAPACITY: usize = 32;

#[derive(Deserialize)]
struct Response<'a> {
    #[serde(borrow)]
    limits: Option<Object<Limits<'a>>>,
}

#[derive(Deserialize, Default)]
struct Limits<'a> {
    #[serde(borrow)]
    monthly: Option<Object<Period<'a>>>,
    #[serde(borrow)]
    session: Option<Object<Period<'a>>>,
    #[serde(borrow)]
    weekly: Option<Object<Period<'a>>>,
}

#[derive(Deserialize)]
struct Period<'a> {
    #[serde(borrow)]
    usage: Option<&'a RawValue>,
    #[serde(borrow)]
    models: Option<Vec<Object<Model<'a>>>>,
}

#[derive(Deserialize)]
struct Model<'a> {
    #[serde(borrow)]
    name: Option<&'a str>,
    request_count: Option<i64>,
}

#[repr(C)]
#[derive(Default)]
pub struct Row {
    offset: usize,
    length: usize,
    requests: i64,
    fraction: f64,
    period: u32,
}
#[cfg(target_os = "macos")]
type Accept = unsafe extern "C" fn(*mut c_void, *const Row, usize, u32);

// The Swift callback needs a contiguous array. Windows writes directly to
// caller storage. An unsupported field or full buffer defers the whole body.
fn project_rows<const WINDOWS: bool>(
    bytes: &[u8],
    mut emit: impl FnMut(Row) -> Option<()>,
) -> Option<u32> {
    // At most 32 model objects, the root, limits and three periods in the
    // common Windows case. Extra metadata can always use the host decoder.
    if WINDOWS
        && memchr::memchr_iter(b'{', bytes)
            .nth(WINDOWS_CAPACITY + 5)
            .is_some()
    {
        return None;
    }
    // Foundation strips a leading byte-order mark from individual string tokens.
    if !crate::json_compat::supported_strings::<false>(bytes, |s| {
        (WINDOWS || !s.starts_with(&[0xef, 0xbb, 0xbf])) && std::str::from_utf8(s).is_ok()
    }) {
        return None;
    }
    let limits = serde_json::from_slice::<Object<Response>>(bytes)
        .ok()?
        .0
        .limits
        .map(|l| l.0)
        .unwrap_or_default();
    let mut periods = [(1, limits.monthly), (2, limits.session), (3, limits.weekly)];
    if WINDOWS {
        periods.swap(1, 2);
    }
    let mut headline = 0;
    for (period, window) in periods {
        let Some(Object(window)) = window else {
            continue;
        };
        if let Some(raw) = window.usage {
            // Parse the original numeric spelling. A Boolean has NSNumber-specific casts.
            let fraction = raw.get().parse::<f64>().ok()?;
            if fraction > 0.0 || (WINDOWS && fraction == 0.0) {
                emit(Row {
                    period,
                    fraction,
                    // macOS uses zero as its fraction tag. Zero is a valid Windows count.
                    requests: if WINDOWS { -1 } else { 0 },
                    ..Row::default()
                })?;
                if headline == 0 || period == 3 {
                    headline = period;
                }
            }
        }
        let mut seen = Vec::new();
        for Object(model) in window.models.unwrap_or_default() {
            let (Some(name), Some(requests)) = (model.name, model.request_count) else {
                continue;
            };
            if WINDOWS {
                // Match ordinal first-metered-ID wins within each period.
                if !(0..=1_000_000_000_000_000).contains(&requests) || seen.contains(&name) {
                    continue;
                }
                seen.push(name);
            } else if requests <= 0 {
                continue;
            }
            let offset = (name.as_ptr() as usize).checked_sub(bytes.as_ptr() as usize)?;
            bytes.get(offset..offset.checked_add(name.len())?)?;
            emit(Row {
                offset,
                length: name.len(),
                requests,
                period,
                ..Row::default()
            })?;
        }
    }
    Some(headline)
}

#[cfg(any(target_os = "macos", test))]
fn project(bytes: &[u8]) -> Option<(Vec<Row>, u32)> {
    let mut rows = Vec::new();
    let headline = project_rows::<false>(bytes, |row| {
        rows.push(row);
        Some(())
    })?;
    Some((rows, headline))
}

/// # Safety
/// The input and aligned, initialized output are disjoint for this call. Offsets
/// borrow the input. Discard all output on a negative count.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_ollama_quotas_v1(
    bytes: *const u8,
    length: usize,
    rows: *mut Row,
    capacity: usize,
) -> isize {
    if bytes.is_null()
        || length == 0
        || length > 2 * 1024 * 1024
        || rows.is_null()
        || capacity > WINDOWS_CAPACITY
    {
        return -1;
    }
    // SAFETY: The host pins its body and initialized output storage until return.
    let input = unsafe { slice::from_raw_parts(bytes, length) };
    let out = unsafe { slice::from_raw_parts_mut(rows, capacity) };
    let mut count = 0;
    let result = project_rows::<true>(input, |row| {
        *out.get_mut(count)? = row;
        count += 1;
        Some(())
    });
    result.map_or(-1, |_| count as isize)
}

#[cfg(target_os = "macos")]
/// # Safety
/// Input spans `length` readable bytes. The callback/context must be valid synchronously
/// and must not retain any row or name pointer after it returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_ollama_quotas(
    bytes: *const u8,
    length: usize,
    accept: Option<Accept>,
    context: *mut c_void,
) -> u8 {
    let Some(accept) = accept else { return 0 };
    if bytes.is_null() || length == 0 || length > 1024 * 1024 || context.is_null() {
        return 0;
    }
    let Some((rows, headline)) = project(unsafe { slice::from_raw_parts(bytes, length) }) else {
        return 0;
    };
    unsafe { accept(context, rows.as_ptr(), rows.len(), headline) }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_keep_wire_model_order_and_swift_headline_precedence() {
        let input = r#"{"limits":{"weekly":{"usage":0.25},"session":{"models":[{"name":"서울","request_count":17},{"name":"a","request_count":1}]},"monthly":{"usage":1.5}}}"#.as_bytes();
        let (rows, head) = project(input).unwrap();
        assert_eq!(head, 3);
        assert_eq!(
            rows.iter().map(|r| r.period).collect::<Vec<_>>(),
            [1, 2, 2, 3]
        );
        assert_eq!((rows[0].fraction, rows[3].fraction), (1.5, 0.25));
        let model = &rows[1];
        assert_eq!(
            &input[model.offset..model.offset + model.length],
            "서울".as_bytes()
        );
        assert_eq!(model.requests, 17);
    }

    #[test]
    fn windows_keep_zero_and_the_first_metered_name_per_period() {
        let data = r#"{"limits":{"weekly":{"models":[{"name":"A"},{"name":"A","request_count":0},{"name":"A","request_count":3},{"name":"a","request_count":2}]},"monthly":{"usage":0},"session":{"usage":1.5,"models":[{"name":"A","request_count":9},{"name":"한","request_count":1}]}}}"#.as_bytes();
        let mut rows: [Row; 6] = std::array::from_fn(|_| Row::default());
        let count = unsafe {
            cr_windows_ollama_quotas_v1(data.as_ptr(), data.len(), rows.as_mut_ptr(), rows.len())
        };
        assert_eq!(count, 6);
        assert_eq!(
            rows.each_ref().map(|r| (r.period, r.requests)),
            [(1, -1), (3, 0), (3, 2), (2, -1), (2, 9), (2, 1)]
        );
        assert_eq!((rows[0].fraction, rows[3].fraction), (0.0, 1.5));
        let last = &rows[5];
        assert_eq!(
            &data[last.offset..last.offset + last.length],
            "한".as_bytes()
        );
        let (mac, headline) = project(data).unwrap();
        assert_eq!(headline, 2);
        assert_eq!(
            mac.iter().map(|r| r.requests).collect::<Vec<_>>(),
            [0, 9, 1, 3, 2]
        );
    }

    #[test]
    fn windows_defers_complete_documents_on_overflow_or_non_integer_spellings() {
        let mut buffer: [Row; WINDOWS_CAPACITY + 1] = std::array::from_fn(|_| Row {
            period: 42,
            ..Row::default()
        });
        let json = br#"{"limits":{"monthly":{"usage":0.4},"weekly":{"usage":0.2}}}"#;
        for capacity in [0, WINDOWS_CAPACITY + 1] {
            assert_eq!(
                unsafe {
                    cr_windows_ollama_quotas_v1(
                        json.as_ptr(),
                        json.len(),
                        buffer.as_mut_ptr(),
                        capacity,
                    )
                },
                -1
            );
            assert_eq!(buffer[0].period, 42);
        }
        let decimal = br#"{"limits":{"weekly":{"models":[{"name":"a","request_count":1.0}]}}}"#;
        for data in [&json[..], &decimal[..]] {
            assert_eq!(
                unsafe {
                    cr_windows_ollama_quotas_v1(data.as_ptr(), data.len(), buffer.as_mut_ptr(), 1)
                },
                -1
            );
        }
    }

    #[test]
    fn unsupported_shapes_defer_the_complete_document() {
        for doc in [
            &br#"["invalid root"]"#[..],
            br#"{"limits":{"weekly":[0.5,[]]}}"#,
            br#"{"limits":{"weekly":{"models":[{"name":"one","request_count":1},false]}}}"#,
            br#"{"limits":{"weekly":{"usage":0.2,"usage":0.4}}}"#,
            br#"{"limits":{"weekly":{"models":[{"name":"escaped\u0020name","request_count":1}]}}}"#,
            br#"{"limits":{"weekly":{"usage":true}}}"#,
        ] {
            assert!(project(doc).is_none());
        }
    }
}
