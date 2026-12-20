//! Parse the public quota response. The caller keeps transport, credentials,
//! reset-date interpretation and localized labels. All offsets borrow its input.
use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use std::{fmt, slice};

const LIMIT: usize = 32;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Stamp {
    number: f64,
    offset: usize,
    length: usize,
    kind: u32,
}
#[derive(Default)]
#[repr(C)]
pub struct RootDates {
    utc: Stamp,
    day: Stamp,
}
#[cfg(any(target_os = "macos", test))]
#[derive(Default)]
#[repr(C)]
pub struct Row {
    id_offset: usize,
    id_length: usize,
    amount: i64,
    fraction: f64,
    stamp: Stamp,
    kind: u32,
}

#[derive(Deserialize)]
struct Root<'a> {
    #[serde(borrow)]
    quota_snapshots: Quotas<'a>,
    #[serde(borrow)]
    quota_reset_date_utc: Option<&'a RawValue>,
    #[serde(borrow)]
    quota_reset_date: Option<&'a RawValue>,
}

struct Quotas<'a>(Vec<(&'a str, &'a RawValue)>);
struct QuotaVisitor;
impl<'a> Visitor<'a> for QuotaVisitor {
    type Value = Quotas<'a>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("quota dictionary")
    }
    fn visit_map<M: MapAccess<'a>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut entries = Vec::new();
        while let Some((id, value)) = map.next_entry::<&str, &RawValue>()? {
            if entries.len() == LIMIT || entries.iter().any(|(prior, _)| *prior == id) {
                return Err(M::Error::custom("unsupported quota dictionary"));
            }
            entries.push((id, value));
        }
        Ok(Quotas(entries))
    }
}
impl<'de: 'a, 'a> Deserialize<'de> for Quotas<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_map(QuotaVisitor)
    }
}

// An explicit null occupies reset_date in Swift's dictionary and masks reset_at.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<&'de RawValue>, D::Error> {
    <&RawValue>::deserialize(d).map(Some)
}
#[derive(Deserialize)]
struct Quota<'a> {
    #[serde(borrow)]
    unlimited: Option<&'a RawValue>,
    #[serde(borrow)]
    entitlement: Option<&'a RawValue>,
    #[serde(borrow)]
    remaining: Option<&'a RawValue>,
    #[serde(borrow)]
    used: Option<&'a RawValue>,
    #[serde(borrow, default, deserialize_with = "present")]
    reset_date: Option<&'a RawValue>,
    #[serde(borrow, default, deserialize_with = "present")]
    reset_at: Option<&'a RawValue>,
    #[serde(borrow)]
    resets_at: Option<&'a RawValue>,
}

// Only exact integer measurements and dates enter the projection. Fractional
// statistics in unrelated provider metadata need no conversion.
fn integer(raw: Option<&RawValue>) -> Option<Option<i64>> {
    let Some(text) = raw.map(RawValue::get) else {
        return Some(None);
    };
    if matches!(text.as_bytes().first(), Some(b'-' | b'0'..=b'9')) {
        return text.parse::<i64>().ok().map(Some);
    }
    Some(None)
}
fn stamp(raw: Option<&RawValue>, bytes: &[u8]) -> Option<Stamp> {
    let Some(text) = raw.map(RawValue::get) else {
        return Some(Stamp::default());
    };
    if text.starts_with('"') {
        return Some(Stamp {
            kind: 1,
            offset: text.as_ptr() as usize - bytes.as_ptr() as usize + 1,
            length: text.len() - 2,
            ..Stamp::default()
        });
    }
    Some(integer(raw)?.map_or_else(Stamp::default, |n| Stamp {
        kind: 2,
        number: n as f64,
        ..Stamp::default()
    }))
}

fn rank(id: &str) -> u8 {
    match id {
        "premium_interactions" => 0,
        "chat" => 1,
        "completions" => 2,
        _ => 3,
    }
}
/// Windows shows both counters alongside the percentage. Negative values
/// indicate a missing measurement, never a negative count or consumption.
#[repr(C)]
#[derive(Default)]
pub struct WindowsRow {
    id_offset: usize,
    id_length: usize,
    used: i64,
    remaining: i64,
    percent: f64,
    stamp: Stamp,
}

enum Output<'a> {
    #[cfg(any(target_os = "macos", test))]
    Mac(&'a mut [Row]),
    Windows(&'a mut [WindowsRow]),
}

fn project(bytes: &[u8], mut output: Output<'_>, dates: &mut RootDates) -> Option<usize> {
    let windows = matches!(output, Output::Windows(_));
    // Unescaped UTF-8 can be borrowed on Windows. JsonDocument accepts
    // high-precision metadata even when no measurement uses that number.
    if windows {
        if !crate::json_compat::supported_document::<false, 19>(bytes, |s| {
            std::str::from_utf8(s).is_ok()
        }) {
            return None;
        }
    } else if !crate::json_compat::supported_strings::<false>(bytes, <[u8]>::is_ascii) {
        return None;
    }
    // Reject positional arrays even if their length matches the root struct.
    let crate::json_compat::Object(mut root) =
        serde_json::from_slice::<crate::json_compat::Object<Root<'_>>>(bytes).ok()?;
    let entries = &mut root.quota_snapshots.0;
    if windows {
        // Move the single premium row to the front without reordering the rest.
        if let Some(index) = entries
            .iter()
            .position(|(id, _)| *id == "premium_interactions")
        {
            entries[..=index].rotate_right(1);
        }
    } else {
        entries.sort_unstable_by(|(a, _), (b, _)| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
    }
    dates.utc = stamp(root.quota_reset_date_utc, bytes)?;
    dates.day = stamp(root.quota_reset_date, bytes)?;
    let mut written = 0;
    for (id, value) in root.quota_snapshots.0 {
        if !value.get().starts_with('{') {
            continue;
        }
        let q: Quota<'_> = serde_json::from_str(value.get()).ok()?;
        match q.unlimited.map(RawValue::get) {
            Some("true") => continue,
            None | Some("false") => (),
            _ => return None,
        }
        let ent = integer(q.entitlement)?;
        let used = integer(q.used)?;
        let remaining = integer(q.remaining)?;
        if ent == Some(0) {
            continue;
        }
        // Subtract as doubles like both hosts, including usage above the allowance.
        let fraction = ent.filter(|&e| e > 0).map(|e| {
            let consumed =
                used.map_or_else(|| e as f64 - remaining.unwrap_or(e) as f64, |n| n as f64);
            consumed.max(0.0) / e as f64
        });
        // Decode all spellings on every target so duplicate fields still fall back.
        // Only the Mac projection treats reset_at and resets_at as aliases.
        let reset = if windows {
            q.reset_date
        } else {
            q.reset_date.or(q.reset_at).or(q.resets_at)
        };
        let id_offset = id.as_ptr() as usize - bytes.as_ptr() as usize;
        match &mut output {
            Output::Windows(rows) => {
                if used.is_none() && remaining.is_none() {
                    continue;
                }
                let count = |value: Option<i64>| {
                    value
                        .filter(|n| (0..=1_000_000_000_000_000).contains(n))
                        .unwrap_or(-1)
                };
                *rows.get_mut(written)? = WindowsRow {
                    id_offset,
                    id_length: id.len(),
                    used: count(used),
                    remaining: count(remaining),
                    percent: fraction.map_or(-1.0, |f| f * 100.0),
                    stamp: stamp(reset, bytes)?,
                };
            }
            #[cfg(any(target_os = "macos", test))]
            Output::Mac(rows) => {
                let (kind, amount) = match (fraction, remaining, used) {
                    (Some(_), _, _) => (1, 0),
                    (_, Some(n), None) if n >= 0 => (2, n),
                    (_, _, Some(n)) if n >= 0 => (3, n),
                    _ => continue,
                };
                *rows.get_mut(written)? = Row {
                    id_offset,
                    id_length: id.len(),
                    kind,
                    fraction: fraction.unwrap_or_default(),
                    amount,
                    stamp: stamp(reset, bytes)?,
                };
            }
        }
        written += 1;
    }
    Some(written)
}

#[cfg(any(target_os = "macos", test))]
/// # Safety
/// Input and output are disjoint, borrowed only for this call. The host supplies
/// initialized, aligned storage and disregards every output on a fallback (-1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_copilot_quotas(
    bytes: *const u8,
    length: usize,
    rows: *mut Row,
    capacity: usize,
    dates: *mut RootDates,
) -> isize {
    if bytes.is_null()
        || length == 0
        || length > 1024 * 1024
        || rows.is_null()
        || capacity > LIMIT
        || dates.is_null()
    {
        return -1;
    }
    let (input, out, root) = unsafe {
        (
            slice::from_raw_parts(bytes, length),
            slice::from_raw_parts_mut(rows, capacity),
            &mut *dates,
        )
    };
    project(input, Output::Mac(out), root).map_or(-1, |n| n as isize)
}

/// # Safety
/// The caller pins the input and initialized, disjoint, aligned output buffers
/// until return. A negative count means all outputs must be discarded.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_copilot_quotas_v1(
    bytes: *const u8,
    length: usize,
    rows: *mut WindowsRow,
    capacity: usize,
    dates: *mut RootDates,
) -> isize {
    if bytes.is_null()
        || length == 0
        || length > 2 * 1024 * 1024
        || rows.is_null()
        || capacity > LIMIT
        || dates.is_null()
    {
        return -1;
    }
    // SAFETY: Both lengths are bounded above. The host owns the buffers for this call.
    let (input, out, root) = unsafe {
        (
            slice::from_raw_parts(bytes, length),
            slice::from_raw_parts_mut(rows, capacity),
            &mut *dates,
        )
    };
    project(input, Output::Windows(out), root).map_or(-1, |n| n as isize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrows_sorted_identifiers_and_exact_reset_spellings() {
        let json = br#"{"quota_snapshots":{"z":{"used":0},"chat":{"remaining":4,"reset_date":null,"reset_at":2},"premium_interactions":{"entitlement":8,"used":2}},"quota_reset_date":"2030-01-01","pct":39.1234}"#;
        let mut rows = [Row::default(), Row::default(), Row::default()];
        let mut dates = RootDates::default();
        assert_eq!(project(json, Output::Mac(&mut rows), &mut dates), Some(3));
        let ids = rows
            .each_ref()
            .map(|r| &json[r.id_offset..r.id_offset + r.id_length]);
        assert_eq!(ids, [&b"premium_interactions"[..], &b"chat"[..], &b"z"[..]]);
        assert_eq!(
            (rows[0].fraction, rows[1].amount, rows[2].amount),
            (0.25, 4, 0)
        );
        assert_eq!(rows[1].stamp.kind, 0);
        assert_eq!(
            &json[dates.day.offset..dates.day.offset + dates.day.length],
            b"2030-01-01"
        );
    }

    #[test]
    fn windows_keeps_both_counters_and_stable_order_with_its_own_reset_rule() {
        let json = br#"{"quota_snapshots":{"z":{"used":0,"reset_at":3},"chat":{"entitlement":4},"premium_interactions":{"entitlement":4,"used":7,"remaining":2,"reset_date":12},"a":{"entitlement":10,"remaining":11},"off":{"entitlement":0,"used":0}},"quota_reset_date_utc":55}"#;
        let mut rows = [
            WindowsRow::default(),
            WindowsRow::default(),
            WindowsRow::default(),
        ];
        let mut dates = RootDates::default();
        assert_eq!(
            project(json, Output::Windows(&mut rows), &mut dates),
            Some(3)
        );
        let ids = rows
            .each_ref()
            .map(|r| &json[r.id_offset..r.id_offset + r.id_length]);
        assert_eq!(ids, [&b"premium_interactions"[..], &b"z"[..], &b"a"[..]]);
        assert_eq!(
            (rows[0].used, rows[0].remaining, rows[0].percent),
            (7, 2, 175.0)
        );
        assert_eq!(
            (rows[1].used, rows[1].remaining, rows[1].percent),
            (0, -1, -1.0)
        );
        assert_eq!(
            (rows[2].used, rows[2].remaining, rows[2].percent),
            (-1, 11, 0.0)
        );
        assert_eq!(
            (rows[0].stamp.number, rows[1].stamp.kind, dates.utc.number),
            (12.0, 0, 55.0)
        );
    }

    #[test]
    fn only_mac_selects_reset_aliases_and_explicit_nulls_mask_later_dates() {
        for (fields, mac, windows) in [
            (r#""resets_at":42"#, 42, 0),
            (r#""reset_at":31,"resets_at":42"#, 31, 0),
            (r#""reset_at":null,"resets_at":42"#, 0, 0),
            (r#""reset_date":null,"reset_at":31,"resets_at":42"#, 0, 0),
            (r#""reset_date":12,"reset_at":31,"resets_at":42"#, 12, 12),
        ] {
            let body = format!(r#"{{"quota_snapshots":{{"a":{{"used":1,{fields}}}}}}}"#);
            let input = body.as_bytes();
            let mut dates = RootDates::default();
            let mut m = [Row::default()];
            let mut w = [WindowsRow::default()];
            assert_eq!(project(input, Output::Mac(&mut m), &mut dates), Some(1));
            assert_eq!(project(input, Output::Windows(&mut w), &mut dates), Some(1));
            for (stamp, expected) in [(m[0].stamp, mac), (w[0].stamp, windows)] {
                assert_eq!(stamp.kind, if expected == 0 { 0 } else { 2 });
                assert_eq!(stamp.number, f64::from(expected));
            }
        }
    }

    #[test]
    fn windows_borrows_unicode_and_bounds_counts_independently_of_percent() {
        let json = r#"{"quota_snapshots":{"사용량":{"entitlement":1000000000000000,"used":1000000000000001,"remaining":1000000000000000,"percent_remaining":87.66666666666667}}}"#.as_bytes();
        let mut rows = [WindowsRow::default()];
        assert_eq!(
            project(json, Output::Windows(&mut rows), &mut RootDates::default()),
            Some(1)
        );
        let row = &rows[0];
        assert_eq!(
            &json[row.id_offset..row.id_offset + row.id_length],
            "사용량".as_bytes()
        );
        assert_eq!((row.used, row.remaining), (-1, 1_000_000_000_000_000));
        assert!(row.percent > 100.0);
    }

    #[test]
    fn fallback_preserves_ambiguous_metadata_and_small_output_buffers() {
        for json in [
            &br#"{"quota_snapshots":{"a":{"used":0.5}}}"#[..],
            br#"[{"chat":{"used":3}},null,null]"#,
            br#"{"quota_snapshots":{"q\u0061":{"used":0}}}"#,
            br#"{"quota_snapshots":{"a":{"used":0},"a":{"used":1}}}"#,
            br#"{"quota_snapshots":{"a":{"used":0}},"extra":1e999}"#,
            br#"{"quota_snapshots":{"a":{"used":1,"reset_at":1,"reset_at":2}}}"#,
            br#"{"quota_snapshots":{"a":{"used":1,"resets_at":1,"resets_at":2}}}"#,
            br#"{"quota_snapshots":{"a":{"used":0},"b":{"used":1}}}"#,
        ] {
            let mut dates = RootDates::default();
            assert!(project(json, Output::Mac(&mut [Row::default()]), &mut dates).is_none());
            assert!(
                project(
                    json,
                    Output::Windows(&mut [WindowsRow::default()]),
                    &mut dates
                )
                .is_none()
            );
        }
    }
}
