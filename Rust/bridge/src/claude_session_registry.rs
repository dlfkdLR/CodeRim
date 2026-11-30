//! Project a session registry record while the caller owns its JSON bytes.
use super::Text;
use crate::json_compat::{Object, supported_strings};
use serde::Deserialize;
use std::slice;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row<'a> {
    pid: Option<i64>,
    cwd: Option<&'a str>,
    session_id: Option<&'a str>,
    name: Option<&'a str>,
    status: Option<&'a str>,
    tempo: Option<&'a str>,
    entrypoint: Option<&'a str>,
    waiting_for: Option<&'a str>,
    needs: Option<&'a str>,
    status_updated_at: Option<i64>,
    updated_at: Option<i64>,
    started_at: Option<i64>,
    proc_start: Option<&'a str>,
}

#[repr(C)]
pub struct RegistryRecord {
    cwd: Text,
    session_id: Text,
    name: Text,
    waiting_for: Text,
    started_at: f64,
    updated_at: f64,
    pid: i32,
    state: u8,
    surface: u8,
}

fn timestamp(ms: Option<i64>) -> Option<f64> {
    ms.filter(|ms| (0..=253_402_300_799_000).contains(ms))
        .map(|ms| ms as f64 / 1000.0)
}

fn process_start(text: &str) -> Option<f64> {
    const WEEK: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTH: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut fields = text.split(' ').filter(|s| !s.is_empty());
    let weekday_name = fields.next()?;
    let weekday = WEEK.iter().position(|&s| s == weekday_name)?;
    let month_name = fields.next()?;
    let month = MONTH.iter().position(|&s| s == month_name)? + 1;
    let day = fields.next()?.as_bytes();
    let time = fields.next()?.as_bytes();
    let year = fields.next()?.as_bytes();
    if fields.next().is_some()
        || !(1..=2).contains(&day.len())
        || time.len() != 8
        || year.len() != 4
    {
        return None;
    }
    let mut iso = *b"0000-00-00T00:00:00Z";
    iso[..4].copy_from_slice(year);
    iso[5] += (month / 10) as u8;
    iso[6] += (month % 10) as u8;
    iso[10 - day.len()..10].copy_from_slice(day);
    iso[11..19].copy_from_slice(time);
    let epoch = crate::log_timestamp::parse(&iso, false)? + 978_307_200.0;
    // DateFormatter also accepts other weekday and localized spellings; let it
    // decide when this does not describe the same Gregorian date.
    ((epoch as u64 / 86_400 + 4) % 7 == weekday as u64).then_some(epoch)
}

/// # Safety
/// The input is readable for its length. Output is writable and disjoint from input.
/// Optional text offsets borrow the input until the host copies them. No buffers are retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_registry_record(
    data: *const u8,
    length: usize,
    out: *mut RegistryRecord,
) -> u8 {
    if data.is_null() || out.is_null() || !(2..=1_048_576).contains(&length) {
        return 0;
    }
    // SAFETY: the caller keeps this bounded buffer alive.
    let source = unsafe { slice::from_raw_parts(data, length) };
    if !supported_strings::<true>(source, |part| std::str::from_utf8(part).is_ok()) {
        return 0;
    }
    let Ok(Object(row)) = serde_json::from_slice::<Object<Row<'_>>>(source) else {
        return 0;
    };
    let Some(pid) = row
        .pid
        .and_then(|n| i32::try_from(n).ok())
        .filter(|n| *n > 0)
    else {
        return 1;
    };
    let Some(cwd) = row
        .cwd
        .filter(|s| !s.is_empty() && s.len() <= 4096 && !s.as_bytes().contains(&0))
    else {
        return 1;
    };
    let mut started_at = timestamp(row.started_at);
    if started_at.is_none()
        && let Some(text) = row.proc_start
    {
        let Some(date) = process_start(text) else {
            return 0;
        };
        started_at = Some(date);
    }
    let state = match (row.tempo, row.status) {
        (Some("blocked"), _) | (_, Some("waiting")) => 3,
        (Some("active"), _) | (_, Some("busy")) => 2,
        (Some("idle"), _) | (_, Some("idle")) => 1,
        _ => 0,
    };
    let surface = match row.entrypoint {
        Some("claude-desktop" | "claude-desktop-3p") => 1,
        Some("claude-vscode") => 2,
        Some("local-agent") => 3,
        _ => 0,
    };
    let result = RegistryRecord {
        pid,
        state,
        surface,
        cwd: Text::new(source, Some(cwd)),
        session_id: Text::new(source, row.session_id),
        name: Text::new(source, row.name),
        waiting_for: Text::new(source, row.waiting_for.or(row.needs)),
        started_at: started_at.unwrap_or(f64::NAN),
        updated_at: timestamp(row.status_updated_at)
            .or_else(|| timestamp(row.updated_at))
            .unwrap_or(f64::NAN),
    };
    // SAFETY: only a successful projection writes the disjoint output slot.
    unsafe { out.write(result) };
    2
}
