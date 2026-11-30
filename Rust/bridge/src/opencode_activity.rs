//! OpenCode notch activity on the host's short-lived, read-only SQLite connection.
use crate::apple_sqlite::{
    SQLITE_DONE, SQLITE_INTEGER, SQLITE_ROW, cr_bind_sqlite_text, sqlite3_column_int64,
    sqlite3_column_text, sqlite3_column_type, sqlite3_step,
};
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    ptr,
};

unsafe extern "C" {
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        query: *const c_char,
        bytes: c_int,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
}

struct Statement(*mut c_void);

impl Statement {
    fn bound(db: *mut c_void, query: &CStr, cutoff: &CStr) -> Option<Self> {
        let mut raw = ptr::null_mut();
        if unsafe { sqlite3_prepare_v2(db, query.as_ptr(), -1, &mut raw, ptr::null_mut()) } != 0
            || raw.is_null()
        {
            return None;
        }
        let stmt = Self(raw);
        let bytes = cutoff.to_bytes();
        let rc = unsafe { cr_bind_sqlite_text(raw, 1, bytes.as_ptr(), bytes.len()) };
        (rc == 0).then_some(stmt)
    }

    fn text(&self, index: c_int) -> &CStr {
        let p = unsafe { sqlite3_column_text(self.0, index) };
        if p.is_null() {
            c""
        } else {
            unsafe { CStr::from_ptr(p.cast()) }
        }
    }

    fn number(&self, index: c_int, parse: Parse) -> f64 {
        if unsafe { sqlite3_column_type(self.0, index) } == SQLITE_INTEGER {
            unsafe { sqlite3_column_int64(self.0, index) as f64 }
        } else {
            parse(self.text(index).as_ptr())
        }
    }
}

impl Drop for Statement {
    fn drop(&mut self) {
        unsafe { sqlite3_finalize(self.0) };
    }
}

#[repr(C)]
pub struct Activity {
    id: *const c_char,
    directory: *const c_char,
    title: *const c_char,
    since: f64,
    busy: u8,
    compacting: u8,
}
type Parse = extern "C" fn(*const c_char) -> f64;
type Visit = extern "C" fn(*mut c_void, Activity);

/// # Safety
/// The connection belongs exclusively to this read, the C strings live
/// through the call, and callbacks consume borrowed column text synchronously.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_opencode_activity_read(
    db: *mut c_void,
    query: *const c_char,
    empty_query: *const c_char,
    cutoff: *const c_char,
    now: f64,
    epoch: f64,
    linger: f64,
    context: *mut c_void,
    parse: Option<Parse>,
    visit: Option<Visit>,
) -> i32 {
    let (Some(parse), Some(visit)) = (parse, visit) else {
        return 0;
    };
    if db.is_null()
        || query.is_null()
        || empty_query.is_null()
        || cutoff.is_null()
        || context.is_null()
    {
        return 0;
    }
    let cutoff = unsafe { CStr::from_ptr(cutoff) };
    let empty_query = unsafe { CStr::from_ptr(empty_query) };
    if !empty_query.to_bytes().is_empty() {
        // Avoid preparing the three message subqueries after an empty poll. A
        // fresh statement still sees new commits. Any uncertain result uses the full query.
        if let Some(probe) = Statement::bound(db, empty_query, cutoff)
            && unsafe { sqlite3_step(probe.0) } == SQLITE_DONE
        {
            return 0;
        }
    }
    let Some(stmt) = Statement::bound(db, unsafe { CStr::from_ptr(query) }, cutoff) else {
        return 0;
    };
    let mut count: i32 = 0;
    while unsafe { sqlite3_step(stmt.0) } == SQLITE_ROW {
        count = count.saturating_add(1);
        let compacting = stmt.number(3, parse) > 0.0;
        let role = stmt.text(4).to_bytes();
        let created = stmt.number(5, parse) / 1000.0;
        let completed = stmt.number(6, parse) / 1000.0;
        let busy = role == b"user"
            || (role == b"assistant" && completed == 0.0)
            || completed < created
            || compacting;
        // Date stores a reference-epoch interval; preserve both subtractions
        // at the open ninety-second boundary, including non-finite input.
        let visible = if busy {
            created > 0.0
        } else {
            now - (completed - epoch) < linger
        };
        if !visible {
            continue;
        }
        let since = if busy { created } else { completed };
        visit(
            context,
            Activity {
                id: stmt.text(0).as_ptr(),
                directory: stmt.text(1).as_ptr(),
                title: stmt.text(2).as_ptr(),
                since,
                busy: u8::from(busy),
                compacting: u8::from(compacting),
            },
        );
    }
    count
}
