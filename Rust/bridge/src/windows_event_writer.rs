//! Ordered event UPSERT on the importing connection's prepared statement.
use super::{SQLITE_MISUSE, SQLITE_OK, SQLITE_ROW, Statement, Text, Writer, check};

const SQLITE_NULL: i32 = 5;

#[repr(C)]
pub struct EventRow {
    id: Text,
    model: Text,
    project: Text,
    session: Text,
    project_id: Text,
    parent: Text,
    milliseconds: i64,
    exclusive: i64,
    cached: i64,
    output: i64,
    written: i64, // -1 is the nullable SQL value after counter normalization
    context: i32, // -1, standard or high
}

impl Writer {
    fn event(&mut self, stmt: Statement, row: &EventRow, timeout_ms: i64) -> Result<i32, i32> {
        for field in [
            row.id,
            row.model,
            row.project,
            row.session,
            row.project_id,
            row.parent,
        ] {
            field.validate()?;
        }
        self.bind_bytes(stmt, 1, &self.provider)?;
        self.text(stmt, 2, row.id)?;
        for (index, value) in [
            (3, row.milliseconds),
            (4, row.exclusive),
            (5, row.cached),
            (6, row.output),
        ] {
            check(unsafe { (self.api.integer)(stmt, index, value) })?;
        }
        let nullable = |index, value| {
            check(if value < 0 {
                unsafe { (self.api.null)(stmt, index) }
            } else {
                unsafe { (self.api.integer)(stmt, index, value) }
            })
        };
        nullable(7, row.written)?;
        nullable(12, i64::from(row.context))?;
        for (index, value) in [
            (8, row.model),
            (9, row.project),
            (10, row.session),
            (11, row.project_id),
            (13, row.parent),
        ] {
            self.text(stmt, index, value)?;
        }
        let rc = self.first_step(stmt, timeout_ms)?;
        let mut status = 0;
        if rc == SQLITE_ROW {
            for column in 0..4 {
                if unsafe { (self.api.column_type)(stmt, column) } == SQLITE_NULL {
                    if column < 3 {
                        status = 2 + column;
                        break;
                    }
                } else if unsafe { (self.api.column_integer)(stmt, column) } < 0 {
                    status = 1;
                }
            }
        }
        self.finish(stmt, rc)?;
        Ok(status)
    }
}

/// # Safety
/// The caller exclusively owns the live writer and its connection's event UPSERT
/// statement. Text contains pinned UTF-16 units until return. The output integer is
/// aligned, writable and disjoint from the inputs. Zero means valid or excluded,
/// one means repair, and 2 through 4 identify a required NULL column in a restored DB.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_write_windows_event_row(
    writer: *mut Writer,
    stmt: Statement,
    row: *const EventRow,
    timeout_ms: i64,
    status: *mut i32,
) -> i32 {
    if writer.is_null()
        || !writer.is_aligned()
        || stmt.is_null()
        || row.is_null()
        || !row.is_aligned()
        || status.is_null()
        || !status.is_aligned()
    {
        return SQLITE_MISUSE;
    }
    match unsafe { &mut *writer }.event(stmt, unsafe { &*row }, timeout_ms) {
        Ok(value) => {
            unsafe { status.write(value) };
            SQLITE_OK
        }
        Err(rc) => rc,
    }
}
