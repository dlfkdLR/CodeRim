//! Local notch token totals use the collector's persisted session identities.
use crate::apple_sqlite::{
    SQLITE_INTEGER, SQLITE_ROW, sqlite3_column_int64, sqlite3_column_type, sqlite3_step,
};
use crate::storage_identity::sha256_hex;
use std::ffi::{CString, c_char, c_int, c_void};
use std::{ptr, slice, sync::OnceLock};

const BATCH: usize = 128;
const PREFIX: &[u8] = b"claude-session|";
type Entry = ([u8; 64], usize);

unsafe extern "C" {
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        n: c_int,
        statement: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_text(
        statement: *mut c_void,
        index: c_int,
        text: *const c_char,
        n: c_int,
        destructor: *const c_void,
    ) -> c_int;
    fn sqlite3_finalize(statement: *mut c_void) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
}

const SINGLE: &std::ffi::CStr = c"WITH RECURSIVE family(session_id) AS (
    SELECT ?1 WHERE NOT EXISTS (SELECT 1 FROM session_metadata m WHERE m.session_id=?1
        AND m.parent_session_id IS NOT NULL AND m.parent_session_id!='')
    UNION SELECT m.session_id FROM family f JOIN session_metadata m ON m.parent_session_id=f.session_id
) SELECT 0, SUM(e.input_tokens), SUM(e.output_tokens)
  FROM family f JOIN usage_events e ON e.session_id=f.session_id";

fn batch_sql(count: usize) -> CString {
    use std::fmt::Write as _;
    let mut sql = String::from(
        "WITH RECURSIVE family(root_index, session_id) AS (
        SELECT column2,column1 FROM (VALUES ",
    );
    for index in 0..count {
        if index != 0 {
            sql.push(',');
        }
        write!(&mut sql, "(?,{index})").expect("writing to a String");
    }
    sql.push_str(
        ") WHERE NOT EXISTS (SELECT 1 FROM session_metadata m
        WHERE m.session_id=column1 AND m.parent_session_id IS NOT NULL AND m.parent_session_id!='')
        UNION SELECT f.root_index, m.session_id FROM family f
        JOIN session_metadata m ON m.parent_session_id=f.session_id
    ) SELECT f.root_index, SUM(e.input_tokens), SUM(e.output_tokens)
      FROM family f JOIN usage_events e ON e.session_id=f.session_id GROUP BY f.root_index",
    );
    CString::new(sql).expect("fixed SQL contains no NUL")
}

fn read_batch(db: *mut c_void, groups: &[&[Entry]], totals: &mut [i64]) {
    let mut stmt = ptr::null_mut();
    // Keep only the common full-batch text across calls. A short final batch is
    // prepared separately so each 128-root group keeps its own SQLite snapshot.
    static FULL: OnceLock<CString> = OnceLock::new();
    let short;
    let sql: &std::ffi::CStr = match groups.len() {
        1 => SINGLE,
        BATCH => FULL.get_or_init(|| batch_sql(BATCH)),
        n => {
            short = batch_sql(n);
            &short
        }
    };
    if unsafe { sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut stmt, ptr::null_mut()) } != 0 {
        return;
    }
    for (i, group) in groups.iter().enumerate() {
        // Each immutable digest stays live until the statement is finalized.
        unsafe {
            sqlite3_bind_text(
                stmt,
                (i + 1) as i32,
                group[0].0.as_ptr().cast(),
                64,
                ptr::null(),
            )
        };
    }
    // On an error SQLite can already have delivered earlier groups. Keep those
    // rows and continue with the next 128 distinct roots, as the Swift reader does.
    while unsafe { sqlite3_step(stmt) } == SQLITE_ROW {
        // SUM returns INTEGER, REAL or NULL. The released Int64(text) accepts
        // only INTEGER SUMs; SQLite renders REALs with a decimal or exponent.
        if unsafe { sqlite3_column_type(stmt, 1) } != SQLITE_INTEGER
            || unsafe { sqlite3_column_type(stmt, 2) } != SQLITE_INTEGER
        {
            continue;
        }
        let input = unsafe { sqlite3_column_int64(stmt, 1) };
        let output = unsafe { sqlite3_column_int64(stmt, 2) };
        let Some(total) = input.checked_add(output) else {
            continue;
        };
        if input < 0 || output < 0 {
            continue;
        }
        // The group ordinal is the sort position of the original digest. This
        // preserves the rows delivered before a later group's SQLite error.
        let index = unsafe { sqlite3_column_int64(stmt, 0) } as usize;
        if let Some(group) = groups.get(index) {
            for &(_, row) in *group {
                totals[row] = total;
            }
        }
    }
    unsafe { sqlite3_finalize(stmt) };
}

/// # Safety
/// All spans must be live, initialized and nonoverlapping. The host opener
/// transfers an exclusively owned SQLite connection or returns null. No span,
/// SQLite object or context is retained after the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_read_session_family_totals(
    raw: *const u8,
    raw_len: usize,
    lengths: *const u16,
    count: usize,
    claude: u8,
    context: *mut c_void,
    open: Option<unsafe extern "C" fn(*mut c_void) -> *mut c_void>,
    output: *mut i64,
) -> i32 {
    let Some(open) = open else { return 0 };
    if count == 0
        || count > isize::MAX as usize / size_of::<Entry>()
        || raw_len > isize::MAX as usize
        || raw.is_null()
        || lengths.is_null()
        || output.is_null()
        || claude > 1
    {
        return 0;
    }
    let raw = unsafe { slice::from_raw_parts(raw, raw_len) };
    let lengths = unsafe { slice::from_raw_parts(lengths, count) };
    let mut remaining = raw;
    let mut entries = Vec::with_capacity(count);
    let mut material = [0u8; PREFIX.len() + 256];
    material[..PREFIX.len()].copy_from_slice(PREFIX);
    for (index, &length) in lengths.iter().enumerate() {
        let n = usize::from(length);
        if !(1..=256).contains(&n) {
            return 0;
        }
        let Some((id, tail)) = remaining.split_at_checked(n) else {
            return 0;
        };
        remaining = tail;
        let bytes = if claude == 1 {
            material[PREFIX.len()..PREFIX.len() + n].copy_from_slice(id);
            &material[..PREFIX.len() + n]
        } else {
            id
        };
        let Some(hash) = sha256_hex(bytes) else {
            return 0;
        };
        entries.push((hash, index));
    }
    if !remaining.is_empty() {
        return 0;
    }
    let totals = unsafe { slice::from_raw_parts_mut(output, count) };
    totals.fill(-1);
    let db = unsafe { open(context) };
    if db.is_null() {
        return 1;
    }
    entries.sort_unstable();
    let mut batch = Vec::with_capacity(BATCH.min(entries.len()));
    for group in entries.chunk_by(|a, b| a.0 == b.0) {
        batch.push(group);
        if batch.len() == BATCH {
            read_batch(db, &batch, totals);
            batch.clear();
        }
    }
    if !batch.is_empty() {
        read_batch(db, &batch, totals);
    }
    unsafe { sqlite3_close(db) };
    1
}
