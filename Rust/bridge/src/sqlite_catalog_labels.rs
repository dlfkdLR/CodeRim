//! Stream the two optional title catalogs used by CodexStore.threads.
use crate::apple_sqlite::{SQLITE_ROW, sqlite3_column_text, sqlite3_step};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;

unsafe extern "C" {
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        length: c_int,
        output: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(statement: *mut c_void) -> c_int;
}

type Visit = extern "C" fn(*mut c_void, *const c_char, *const u8, usize, u8);

fn trim_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

fn label(bytes: &[u8]) -> Option<(&[u8], u8)> {
    let start = bytes.iter().position(|&b| !trim_space(b))?;
    let end = bytes.iter().rposition(|&b| !trim_space(b))?;
    let s = &bytes[start..=end];
    // Foundation preserves the original treatment of CRLF as one Swift Character.
    if s.contains(&b'\n') {
        return Some((bytes, 0));
    }
    if !s.is_ascii() {
        // Precomposed Hangul syllables and unified Han ideographs each form one
        // grapheme among ASCII and these same characters. They cannot fold to a
        // generic ASCII title. Other scripts and combining marks stay in Swift.
        let Ok(text) = str::from_utf8(s) else {
            return Some((bytes, 0));
        };
        let mut count = 0;
        for ch in text.chars() {
            if !ch.is_ascii() && !matches!(ch, '가'..='힣' | '一'..='鿿') {
                return Some((bytes, 0));
            }
            count += 1;
        }
        return (count <= 160).then_some((s, 1));
    }
    if s.len() > 160
        || s == b"/"
        || s.eq_ignore_ascii_case(b"codex")
        || s.eq_ignore_ascii_case(b".codex")
        || s.eq_ignore_ascii_case(b"unknown project")
    {
        return None;
    }
    Some((s, 1))
}

/// # Safety
/// The caller lends an open SQLite connection for this synchronous read, and the
/// visitor copies its borrowed ID and title bytes before SQLite steps again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_read_codex_catalog_labels(
    db: *mut c_void,
    desktop: u8,
    context: *mut c_void,
    visit: Option<Visit>,
) {
    let Some(visit) = visit else { return };
    if db.is_null() {
        return;
    }
    let query = match desktop {
        0 => c"SELECT id, name FROM projects",
        1 => c"SELECT thread_id, display_title FROM local_thread_catalog ORDER BY source_updated_at DESC",
        _ => return,
    };
    let mut stmt = ptr::null_mut();
    if unsafe { sqlite3_prepare_v2(db, query.as_ptr(), -1, &mut stmt, ptr::null_mut()) } != 0 {
        return;
    }
    while unsafe { sqlite3_step(stmt) } == SQLITE_ROW {
        let id = unsafe { sqlite3_column_text(stmt, 0) }.cast::<c_char>();
        let raw = unsafe { sqlite3_column_text(stmt, 1) };
        if raw.is_null() {
            continue;
        }
        // String(cString:) in the released reader ends at the first NUL, including for BLOBs.
        let name = unsafe { CStr::from_ptr(raw.cast()) }.to_bytes();
        if let Some((value, ready)) = label(name) {
            let id = if id.is_null() { c"".as_ptr() } else { id };
            visit(context, id, value.as_ptr(), value.len(), ready);
        }
    }
    // The original catalog retains the rows received before a step error.
    unsafe { sqlite3_finalize(stmt) };
}
