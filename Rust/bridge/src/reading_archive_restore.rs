//! Decode the native last-good archive into borrowed rows. Future or uncommon
//! Foundation encodings go through the app's Codable reader as a whole.
use crate::json_compat::Object;
use serde::{Deserialize, Deserializer, de::Error};
use serde_json::value::RawValue;
use std::{borrow::Cow, ffi::c_void, ptr, slice};

struct Finite(f64);

impl<'de> Deserialize<'de> for Finite {
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        let number = <&RawValue>::deserialize(source)?.get();
        // Foundation rejects underflow that Rust's parser can round to zero.
        // A zero mantissa with an exponent can be resolved by Foundation itself.
        if number.len() <= 32
            && let Ok(n) = number.parse::<f64>()
            && n.is_finite()
            && (n != 0.0 || number.bytes().all(|b| matches!(b, b'-' | b'.' | b'0')))
        {
            Ok(Self(n))
        } else {
            Err(D::Error::custom("Foundation number"))
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Reading<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
    #[serde(borrow)]
    display_name: Cow<'a, str>,
    #[serde(borrow)]
    glyph: Cow<'a, str>,
    #[serde(borrow)]
    fidelity: Cow<'a, str>,
    #[serde(borrow, rename = "headlineID")]
    headline: Option<Cow<'a, str>>,
    #[serde(borrow)]
    account_identity: Option<Cow<'a, str>>,
    fetched_at: Finite,
    #[serde(borrow)]
    windows: Vec<Object<Window<'a>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Window<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
    #[serde(borrow)]
    group: Option<Cow<'a, str>>,
    #[serde(borrow)]
    label: Cow<'a, str>,
    #[serde(borrow)]
    display_value: Option<Cow<'a, str>>,
    used_fraction: Option<Finite>,
    resets_at: Option<Finite>,
    duration: Option<Finite>,
    remaining: Option<i64>,
    used: Option<i64>,
}

#[repr(C)]
pub struct Text {
    bytes: *const u8,
    count: usize,
}

impl From<&str> for Text {
    fn from(s: &str) -> Self {
        Self {
            bytes: s.as_ptr(),
            count: s.len(),
        }
    }
}

impl From<Option<&str>> for Text {
    fn from(s: Option<&str>) -> Self {
        s.map(Self::from).unwrap_or(Self {
            bytes: ptr::null(),
            count: 0,
        })
    }
}

#[repr(C)]
pub struct ArchiveWindow {
    id: Text,
    group: Text,
    label: Text,
    display_value: Text,
    fraction: f64,
    resets_at: f64,
    duration: f64,
    remaining: i64,
    used: i64,
    has_remaining: u8,
    has_used: u8,
}

impl From<&Window<'_>> for ArchiveWindow {
    fn from(w: &Window<'_>) -> Self {
        Self {
            id: w.id.as_ref().into(),
            group: w.group.as_deref().into(),
            label: w.label.as_ref().into(),
            display_value: w.display_value.as_deref().into(),
            fraction: w.used_fraction.as_ref().map_or(f64::NAN, |v| v.0),
            resets_at: w.resets_at.as_ref().map_or(f64::NAN, |v| v.0),
            duration: w.duration.as_ref().map_or(f64::NAN, |v| v.0),
            remaining: w.remaining.unwrap_or_default(),
            used: w.used.unwrap_or_default(),
            has_remaining: w.remaining.is_some().into(),
            has_used: w.used.is_some().into(),
        }
    }
}

#[repr(C)]
pub struct ArchiveReading {
    id: Text,
    name: Text,
    glyph: Text,
    fidelity: Text,
    headline: Text,
    owner: Text,
    fetched_at: f64,
    windows: *const ArchiveWindow,
    count: usize,
}

type Receive = unsafe extern "C" fn(*mut c_void, *const ArchiveReading) -> u8;

/// # Safety
/// The caller lends the input for this call and a context accessible to the
/// callback. It must consume the row, its windows, and their UTF-8 during the
/// callback and discard the complete projection if this call returns zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_restore_reading_archive(
    data: *const u8,
    count: usize,
    context: *mut c_void,
    receive: Option<Receive>,
) -> u8 {
    let Some(receive) = receive else { return 0 };
    // Extremely large imported archives use the existing Foundation decoder,
    // bounding the extra typed representations produced by this projection.
    if data.is_null() || count > 1024 * 1024 {
        return 0;
    }
    let data = unsafe { slice::from_raw_parts(data, count) };
    let Ok(readings) = serde_json::from_slice::<Vec<Object<Reading>>>(data) else {
        return 0;
    };
    let mut windows = Vec::new();
    for Object(reading) in readings {
        windows.clear();
        windows.extend(
            reading
                .windows
                .iter()
                .map(|Object(w)| ArchiveWindow::from(w)),
        );
        let row = ArchiveReading {
            id: reading.id.as_ref().into(),
            name: reading.display_name.as_ref().into(),
            glyph: reading.glyph.as_ref().into(),
            fidelity: reading.fidelity.as_ref().into(),
            headline: reading.headline.as_deref().into(),
            owner: reading.account_identity.as_deref().into(),
            fetched_at: reading.fetched_at.0,
            windows: windows.as_ptr(),
            count: windows.len(),
        };
        if unsafe { receive(context, &row) } == 0 {
            return 0;
        }
    }
    1
}
