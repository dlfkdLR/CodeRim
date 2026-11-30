//! Decode the positioned event row using the SQLite library that owns the statement.
use super::windows_history::cr_restore_windows_history;
use super::windows_sqlite_api::{Api, Statement};
use std::{ffi::c_int, ptr, slice};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    bytes: *const u8,
    length: i32,
    cache_slot: i32,
}

#[repr(C)]
pub struct Row {
    key: Text,
    labels: [Text; 4],
    ticks: i64,
    input: i64,
    cached: i64,
    output: i64,
    written: i64,
    context: i32,
    has_written: i32,
    repaired: i32,
}

pub struct Reader {
    api: Api,
    // Each label column has eight bounded slots. Only byte equality permits reuse.
    labels: [[Option<Vec<u8>>; 8]; 4],
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_windows_event_reader_open(
    version: *const u8,
    source: *const u8,
) -> *mut Reader {
    Api::acquire(version, source).map_or(ptr::null_mut(), |api| {
        Box::into_raw(Box::new(Reader {
            api,
            labels: Default::default(),
        }))
    })
}

/// # Safety
/// Release the unique handle returned by open after its last synchronous read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_event_reader_close(reader: *mut Reader) {
    if !reader.is_null() {
        drop(unsafe { Box::from_raw(reader) });
    }
}

impl Reader {
    fn row(&mut self, stmt: Statement) -> Option<Row> {
        let kind = |index| unsafe { (self.api.column_type)(stmt, index) };
        let integer = |index| unsafe { (self.api.column_integer)(stmt, index) };
        // A restored table can lack its NOT NULL constraints. Leave the cursor on
        // this row so the provider can report its first field-specific diagnostic.
        if [0, 1, 2, 3, 4, 6, 7, 8, 9]
            .into_iter()
            .any(|i| kind(i) == 5)
        {
            return None;
        }
        let cached = integer(3);
        let has_written = kind(5) != 5;
        let written = if has_written { integer(5) } else { 0 };
        let context = if kind(10) == 5 { -1 } else { integer(10) };
        let usage = cr_restore_windows_history(integer(1), integer(2), cached, written, context);
        if usage.ticks < 0 {
            return None;
        }
        let text = |index: c_int| {
            // Request UTF-8 before its byte count, including for UTF-16 databases.
            let bytes = unsafe { (self.api.column_text)(stmt, index) };
            if bytes.is_null() {
                return None;
            }
            let length = unsafe { (self.api.column_bytes)(stmt, index) };
            (length >= 0).then_some(Text {
                bytes,
                length,
                cache_slot: -1,
            })
        };
        let key = text(0)?;
        let mut labels = [text(6)?, text(7)?, text(8)?, text(9)?];
        for (column, field) in labels.iter_mut().enumerate() {
            if field.length > 4096 {
                continue;
            }
            // Each distinct column's pointer remains valid until that column is
            // converted again or the host steps, resets or finalizes its statement.
            let input = unsafe { slice::from_raw_parts(field.bytes, field.length as usize) };
            // The ends vary for both ordinary labels and hex session IDs. Collisions
            // replace just this slot and never identify different text as equal.
            let slot = (input.len()
                ^ usize::from(*input.first().unwrap_or(&0))
                ^ usize::from(*input.last().unwrap_or(&0)))
                % 8;
            let last = &mut self.labels[column][slot];
            field.cache_slot = (8 * column + slot) as i32;
            if last.as_deref() == Some(input) {
                field.length = -1;
            } else {
                let owned = last.get_or_insert_with(Vec::new);
                owned.clear();
                owned.extend_from_slice(input);
            }
        }
        Some(Row {
            key,
            labels,
            ticks: usage.ticks,
            input: usage.input,
            cached,
            output: integer(4),
            written,
            context: usage.context,
            has_written: i32::from(has_written),
            repaired: i32::from(integer(11) != 0),
        })
    }
}

/// # Safety
/// The host exclusively borrows the reader and its positioned 12-column history
/// statement from the verified SQLite module. Output must be writable. Copy the
/// returned strings before the statement is changed, stepped or released.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_event_reader_row(
    reader: *mut Reader,
    stmt: Statement,
    out: *mut Row,
) -> bool {
    if stmt.is_null() || out.is_null() {
        return false;
    }
    let Some(reader) = (unsafe { reader.as_mut() }) else {
        return false;
    };
    let Some(row) = reader.row(stmt) else {
        return false;
    };
    unsafe { out.write(row) };
    true
}
