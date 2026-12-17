//! Ordered event UPSERT on the importing connection's prepared statement.
use super::{SQLITE_MISUSE, SQLITE_OK, SQLITE_ROW, Statement, Text, Writer, check};

const SQLITE_NULL: i32 = 5;

// Negative counters are always repaired. A split that overflows only when
// combined needs a separate decision before publishing a usage snapshot.
const INPUT_OVERFLOW: i32 = 5;

fn count_status([uncached, cached, output, written]: [i64; 4]) -> i32 {
    if uncached < 0 || cached < 0 || output < 0 || written < 0 {
        1
    } else if uncached > i64::MAX - cached - written {
        INPUT_OVERFLOW
    } else {
        0
    }
}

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
            let mut counts = [0; 4]; // A NULL cache write contributes zero to input.
            for (column, count) in (0..).zip(&mut counts) {
                if unsafe { (self.api.column_type)(stmt, column) } == SQLITE_NULL {
                    if column < 3 {
                        status = 2 + column;
                        break;
                    }
                } else {
                    *count = unsafe { (self.api.column_integer)(stmt, column) };
                }
            }
            if status == 0 {
                status = count_status(counts);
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
/// one means a negative counter, 2 through 4 identify a required NULL column
/// in a restored DB, and 5 means the non-negative input split exceeds i64.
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

#[cfg(test)]
mod tests {
    use super::{INPUT_OVERFLOW, count_status};

    #[test]
    fn requires_a_representable_input_split_after_upsert() {
        let max = i64::MAX;
        assert_eq!(count_status([max, 0, max, 0]), 0);
        assert_eq!(count_status([max - 2, 1, 5, 1]), 0);
        assert_eq!(count_status([max, 1, 5, 0]), INPUT_OVERFLOW);
        assert_eq!(count_status([max, 0, 5, 1]), INPUT_OVERFLOW);
        assert_eq!(count_status([max, max, 5, max]), INPUT_OVERFLOW);
        assert_eq!(count_status([max, 1, -1, 0]), 1);
        for index in 0..4 {
            let mut counts = [0; 4];
            counts[index] = i64::MIN;
            assert_eq!(count_status(counts), 1);
        }
    }
}
