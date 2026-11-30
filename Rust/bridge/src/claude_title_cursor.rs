//! Resolve title-bearing records without copying unrelated transcript lines into Swift.
use super::filter::{Cancelled, LineState, read_lines};
use crate::claude_title_record::{MARKER, project};
use memchr::memmem::Finder;
use std::{ffi::c_void, slice};

const LIMIT: usize = 1024 * 1024;
type Field = extern "C" fn(*mut c_void, u8, *const u8, usize);

#[repr(C)]
pub struct Cursor {
    offset: u64,
    discarding: bool,
}

/// # Safety
/// The host exclusively lends its cursor, a readable descriptor, a valid carry
/// slice, and synchronous callbacks. No borrowed data is retained after return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_title_read(
    fd: i32,
    end: u64,
    cursor: *mut Cursor,
    carry: *const u8,
    count: usize,
    context: *mut c_void,
    cancelled: Option<Cancelled>,
    field: Option<Field>,
) {
    let (Some(cursor), Some(cancelled), Some(field)) =
        (unsafe { cursor.as_mut() }, cancelled, field)
    else {
        return;
    };
    if fd < 0
        || context.is_null()
        || end > i64::MAX as u64
        || end <= cursor.offset
        || count > LIMIT
        || count as u64 > cursor.offset
        || (count != 0 && (carry.is_null() || cursor.discarding))
    {
        return;
    }
    let prefix = if count == 0 {
        &[]
    } else {
        // SAFETY: the caller owns the count bytes for the duration of this read.
        unsafe { slice::from_raw_parts(carry, count) }
    };
    let mut state = LineState {
        offset: cursor.offset,
        prefix,
        carry: Vec::new(),
        discarding: cursor.discarding,
    };
    let marker = Finder::new(MARKER);
    read_lines(fd, end, LIMIT, &mut state, cancelled, |line| {
        if marker.find(line).is_some()
            && let Some((kind, bytes)) = project(line)
        {
            field(context, kind, bytes.as_ptr(), bytes.len());
        }
    });
    if state.offset != cursor.offset {
        cursor.offset = state.offset;
        cursor.discarding = state.discarding;
        let action = if state.prefix.is_empty() { 3 } else { 4 };
        field(context, action, state.carry.as_ptr(), state.carry.len());
    }
}
