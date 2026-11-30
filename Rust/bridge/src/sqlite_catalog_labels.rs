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
    fn sqlite3_bind_text(
        statement: *mut c_void,
        index: c_int,
        text: *const c_char,
        length: c_int,
        destructor: *const c_void,
    ) -> c_int;
    fn sqlite3_finalize(statement: *mut c_void) -> c_int;
}

pub(super) struct Statement(*mut c_void);
impl Statement {
    pub(super) fn prepare(db: *mut c_void, sql: &CStr) -> Option<Self> {
        let mut stmt = ptr::null_mut();
        (unsafe { sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut stmt, ptr::null_mut()) } == 0
            && !stmt.is_null())
        .then_some(Self(stmt))
    }
    pub(super) fn bind_text(&mut self, index: c_int, text: &CStr) {
        // SQLITE_TRANSIENT and a null default on bind failure match the Swift reader.
        unsafe {
            sqlite3_bind_text(
                self.0,
                index,
                text.as_ptr(),
                -1,
                (-1_isize) as *const c_void,
            )
        };
    }
    pub(super) fn next(&mut self) -> bool {
        unsafe { sqlite3_step(self.0) == SQLITE_ROW }
    }
    pub(super) fn text(&self, column: c_int) -> &CStr {
        // A released String(cString:) stops at the first embedded NUL. NULL is
        // the empty string, including when a BLOB cannot be converted to text.
        let bytes = unsafe { sqlite3_column_text(self.0, column) };
        if bytes.is_null() {
            c""
        } else {
            unsafe { CStr::from_ptr(bytes.cast()) }
        }
    }
}
impl Drop for Statement {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}

type Visit = extern "C" fn(*mut c_void, *const c_char, *const u8, usize, u8);

fn trim_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

pub(super) fn label(bytes: &[u8]) -> Option<(&[u8], u8)> {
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
    let Some(mut stmt) = Statement::prepare(db, query) else {
        return;
    };
    // Keep the rows produced before a possible SQLite step error.
    while stmt.next() {
        let id = stmt.text(0);
        if let Some((value, ready)) = label(stmt.text(1).to_bytes()) {
            visit(context, id.as_ptr(), value.as_ptr(), value.len(), ready);
        }
    }
}
