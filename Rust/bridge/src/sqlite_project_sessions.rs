//! Select the stored session memberships needed to resolve generic project titles.
use crate::apple_sqlite::{SQLITE_ROW, sqlite3_column_bytes, sqlite3_column_text, sqlite3_step};
use std::{collections::HashSet, ffi::c_void, slice};

const KEY_SIZE: usize = 64;
type Visitor = extern "C" fn(*mut c_void, *const u8, usize, *const u8, usize, bool);

/// # Safety
/// The caller lends a prepared, bound two-column SQLite statement, `count` packed
/// 64-byte project IDs, and a synchronous visitor. Both row spans expire when
/// the visitor returns. The caller retains and finalizes the statement.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_read_matching_project_sessions(
    stmt: *mut c_void,
    keys: *const u8,
    count: usize,
    context: *mut c_void,
    visit: Option<Visitor>,
) -> i32 {
    let Some(visit) = visit else { return -1 };
    if stmt.is_null() || count > 4096 || (count != 0 && keys.is_null()) {
        return -1;
    }
    let packed = if count == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(keys, count * KEY_SIZE) }
    };
    if !packed
        .iter()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return -1;
    }
    // With one requested project the packed bytes already are the lookup key.
    let wanted = (count > 1).then(|| {
        packed
            .as_chunks::<KEY_SIZE>()
            .0
            .iter()
            .map(|key| key.as_slice())
            .collect::<HashSet<_>>()
    });
    loop {
        let rc = unsafe { sqlite3_step(stmt) };
        if rc != SQLITE_ROW {
            return rc;
        }
        if count == 0 {
            continue;
        }
        let project = unsafe { sqlite3_column_text(stmt, 0) };
        if project.is_null() {
            continue;
        }
        let length = unsafe { sqlite3_column_bytes(stmt, 0) } as usize;
        let id = unsafe { slice::from_raw_parts(project, length) };
        // Restored values may contain a different Unicode spelling. Swift owns
        // canonical equivalence and repairs malformed UTF-8 for those rows.
        let check_spelling = match &wanted {
            Some(keys) => !keys.contains(id),
            None => id != packed,
        };
        if check_spelling && id.is_ascii() {
            continue;
        }
        let session = unsafe { sqlite3_column_text(stmt, 1) };
        if !session.is_null() {
            let bytes = unsafe { sqlite3_column_bytes(stmt, 1) } as usize;
            visit(context, project, length, session, bytes, check_spelling);
        }
    }
}
