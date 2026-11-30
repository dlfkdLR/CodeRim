//! Read the quota snapshot written by CodeRim's own status-line bridge.
use crate::json_compat::{CodableNumber, Object};
use serde::Deserialize;
use std::{
    ffi::{CStr, OsStr, c_char, c_void},
    fs::{self, OpenOptions},
    io::Read,
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::Path,
};

const MAX_BYTES: usize = 131_072;
const MISSING: u8 = 0;
const NATIVE: u8 = 1;
const DECODED: u8 = 2;
const FOUNDATION_IO: u8 = 3;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Window {
    used_percentage: CodableNumber,
    resets_at: Option<CodableNumber>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Limits {
    five_hour: Option<Object<Window>>,
    seven_day: Option<Object<Window>>,
    fetched_at: CodableNumber,
}

#[repr(C)]
pub struct Reading {
    fetched: f64,
    five_hour_used: f64,
    five_hour_reset: f64,
    seven_day_used: f64,
    seven_day_reset: f64,
}

fn values(window: Option<Object<Window>>) -> (f64, f64) {
    window.map_or((f64::NAN, f64::NAN), |Object(w)| {
        (w.used_percentage.0, w.resets_at.map_or(f64::NAN, |n| n.0))
    })
}

type Decode = unsafe extern "C" fn(*mut c_void, *const u8, usize);

/// # Safety
/// The path is a terminated filesystem representation. The caller supplies
/// writable output and a context valid for the synchronous fallback callback.
/// The callback must finish consuming the borrowed data before returning.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_read_claude_limit_file(
    path: *const c_char,
    output: *mut Reading,
    context: *mut c_void,
    decode: Option<Decode>,
) -> u8 {
    let Some(decode) = decode else {
        return FOUNDATION_IO;
    };
    if path.is_null() || output.is_null() {
        return FOUNDATION_IO;
    }
    let path = Path::new(OsStr::from_bytes(
        unsafe { CStr::from_ptr(path) }.to_bytes(),
    ));
    let Ok(info) = fs::metadata(path) else {
        return MISSING;
    };
    if !info.is_file() {
        return FOUNDATION_IO;
    }
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
    else {
        return MISSING;
    };
    let Ok(opened) = file.metadata() else {
        return MISSING;
    };
    if !opened.is_file() {
        return FOUNDATION_IO;
    }
    if opened.len() > MAX_BYTES as u64 {
        return MISSING;
    }
    let mut bytes = Vec::with_capacity(opened.len() as usize + 1);
    if file
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_BYTES
    {
        return MISSING;
    }
    let Ok(Object(limits)) = serde_json::from_slice::<Object<Limits>>(&bytes) else {
        unsafe { decode(context, bytes.as_ptr(), bytes.len()) };
        return DECODED;
    };
    let (five_hour_used, five_hour_reset) = values(limits.five_hour);
    let (seven_day_used, seven_day_reset) = values(limits.seven_day);
    unsafe {
        output.write(Reading {
            fetched: limits.fetched_at.0,
            five_hour_used,
            five_hour_reset,
            seven_day_used,
            seven_day_reset,
        });
    }
    NATIVE
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_claude_limits_stale(
    now: f64,
    fetched: f64,
    weekly: f64,
    session: f64,
) -> bool {
    let age = now - fetched;
    let too_old = age > 900.0;
    let too_far_ahead = age < -300.0;
    too_old || too_far_ahead || weekly <= now || session <= now
}
