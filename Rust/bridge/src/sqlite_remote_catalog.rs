//! Project the six most recent remote desktop catalog rows into unavailable sessions.
use crate::apple_sqlite::{SQLITE_ROW, sqlite3_column_text, sqlite3_step};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;

unsafe extern "C" {
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        len: c_int,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    fn sqlite3_bind_text(
        stmt: *mut c_void,
        index: c_int,
        text: *const c_char,
        length: c_int,
        destructor: *const c_void,
    ) -> c_int;
}

const QUERY: &CStr = c"SELECT c.host_id, c.thread_id, substr(c.display_title, 1, 161),
       substr(c.cwd, 1, 4097), c.source_updated_at
FROM local_thread_catalog c
JOIN local_thread_catalog_hosts h ON h.host_id = c.host_id
WHERE h.host_kind IN ('remote-control', 'ssh', 'wsl')
  AND c.missing_candidate = 0
  AND c.source_kind != 'subagent'
  AND c.source_updated_at >= CAST(? AS REAL)
  AND c.source_updated_at <= CAST(? AS REAL)
ORDER BY c.source_updated_at DESC, c.host_id, c.thread_id
LIMIT 6";

struct Statement(*mut c_void);

impl Statement {
    fn text(&self, column: c_int) -> &CStr {
        // SQLite keeps each column alive until its next conversion or step. The
        // released reader interprets both NULL and the first C NUL as the end.
        let value = unsafe { sqlite3_column_text(self.0, column) };
        if value.is_null() {
            c""
        } else {
            unsafe { CStr::from_ptr(value.cast()) }
        }
    }
}

impl Drop for Statement {
    fn drop(&mut self) {
        unsafe { sqlite3_finalize(self.0) };
    }
}

#[repr(C)]
pub struct Text {
    bytes: *const u8,
    count: usize,
}

impl From<&[u8]> for Text {
    fn from(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.as_ptr(),
            count: bytes.len(),
        }
    }
}

#[repr(C)]
pub struct Row {
    host: *const c_char,
    thread: *const c_char,
    timestamp: *const c_char,
    title: Text,
    project: Text,
    formatted: u8,
}

fn uuid(bytes: &[u8]) -> bool {
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn fast_text(raw: &[u8]) -> Option<&str> {
    let s = str::from_utf8(raw).ok()?;
    // Each allowed scalar is exactly one Swift Character, except CRLF. Leave
    // ICU whitespace, regular expressions on line endings and extended clusters
    // to the existing Foundation display projection.
    (s.chars().all(|c| {
        (c.is_ascii() && !matches!(c, '\r' | '\n')) || matches!(c, '가'..='힣' | '一'..='鿿')
    }))
    .then_some(s)
}

fn label(s: &str) -> Option<&str> {
    let s = s.trim_matches(|c| matches!(c, ' ' | '\t'..='\r'));
    (!s.is_empty() && s.chars().count() <= 160 && !s.bytes().any(|b| b.is_ascii_control()))
        .then_some(s)
}

fn project_name(path: &str) -> &str {
    let mut parts = path.rsplit(['/', '\\']).filter(|s| !s.is_empty());
    let folder = parts.next().unwrap_or_default();
    if let (Some(date), Some(parent), Some(grandparent)) =
        (parts.next(), parts.next(), parts.next())
    {
        let valid_date = date.len() == 10
            && date.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 4 | 7) {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            });
        if valid_date
            && parent.eq_ignore_ascii_case("codex")
            && grandparent.eq_ignore_ascii_case("documents")
        {
            return "";
        }
    }
    label(folder)
        .filter(|name| {
            !["codex", ".codex", "unknown project", "/"]
                .iter()
                .any(|v| name.eq_ignore_ascii_case(v))
        })
        .unwrap_or("Remote task")
}

/// # Safety
/// The caller lends an open SQLite connection and two NUL-terminated UTC
/// immutable bound strings until this function returns. The synchronous visitor must copy all borrowed row slices
/// before returning. No transaction or caller-owned file is modified.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_read_remote_session_catalog(
    db: *mut c_void,
    lower: *const c_char,
    upper: *const c_char,
    context: *mut c_void,
    visit: Option<extern "C" fn(*mut c_void, Row)>,
) {
    let Some(visit) = visit else { return };
    if db.is_null() || lower.is_null() || upper.is_null() {
        return;
    }
    let mut stmt = ptr::null_mut();
    if unsafe { sqlite3_prepare_v2(db, QUERY.as_ptr(), -1, &mut stmt, ptr::null_mut()) } != 0 {
        return;
    }
    let stmt = Statement(stmt);
    for (i, bound) in [lower, upper].into_iter().enumerate() {
        // Swift lends both C strings until this entire query returns; the
        // local statement is finalized before that borrow ends (SQLITE_STATIC).
        unsafe { sqlite3_bind_text(stmt.0, i as c_int + 1, bound, -1, ptr::null()) };
    }
    while unsafe { sqlite3_step(stmt.0) } == SQLITE_ROW {
        let host = stmt.text(0);
        let thread = stmt.text(1);
        if host.to_bytes().is_empty() || host.to_bytes() == b"local" || !uuid(thread.to_bytes()) {
            continue;
        }
        let raw_title = stmt.text(2).to_bytes();
        let cwd = stmt.text(3).to_bytes();
        let (title, project, formatted) = match (fast_text(raw_title), fast_text(cwd)) {
            (Some(t), Some(p)) => (
                label(t).unwrap_or_default().as_bytes(),
                project_name(p).as_bytes(),
                1,
            ),
            _ => (raw_title, cwd, 0),
        };
        visit(
            context,
            Row {
                host: host.as_ptr(),
                thread: thread.as_ptr(),
                timestamp: stmt.text(4).as_ptr(),
                title: title.into(),
                project: project.into(),
                formatted,
            },
        );
    }
}
