//! Incremental body for the snapshot and view endpoints. Foundation supplies decoded HTTP
//! chunks. The limit applies to delivered bytes regardless of the advertised content length.
use super::alloc::{boxed::Box, vec::Vec};
use core::{mem, ptr, slice};

const LIMIT: usize = 512 * 1024;
const OK: u8 = 0;
const INVALID: u8 = 1;
const REJECTED: u8 = 2;
const TOO_LARGE: u8 = 3;

#[derive(PartialEq)]
enum Phase {
    Headers,
    Body,
    Finished,
}

pub struct SnapshotBody {
    phase: Phase,
    bytes: Vec<u8>,
}

#[repr(C)]
pub struct SnapshotBytes {
    data: *mut u8,
    length: usize,
    capacity: usize,
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_mobile_snapshot_body_new() -> *mut SnapshotBody {
    Box::into_raw(Box::new(SnapshotBody {
        phase: Phase::Headers,
        bytes: Vec::new(),
    }))
}

/// # Safety
/// The caller serializes use of a live handle. A non-HTTP response has no status code.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_snapshot_body_header(
    body: *mut SnapshotBody,
    http: bool,
    status: i64,
) -> u8 {
    let Some(body) = (unsafe { body.as_mut() }) else {
        return INVALID;
    };
    if body.phase != Phase::Headers || !http {
        body.phase = Phase::Finished;
        return INVALID;
    }
    if status != 200 {
        body.phase = Phase::Finished;
        return REJECTED;
    }
    body.phase = Phase::Body;
    OK
}

/// # Safety
/// The handle is exclusively borrowed. The chunk is readable for `count` bytes for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_snapshot_body_append(
    body: *mut SnapshotBody,
    chunk: *const u8,
    count: usize,
) -> u8 {
    let Some(body) = (unsafe { body.as_mut() }) else {
        return INVALID;
    };
    if body.phase != Phase::Body {
        return INVALID;
    }
    if count > LIMIT - body.bytes.len() {
        body.phase = Phase::Finished;
        return TOO_LARGE;
    }
    if count == 0 {
        return OK;
    }
    if chunk.is_null() {
        body.phase = Phase::Finished;
        return INVALID;
    }
    let required = body.bytes.len() + count;
    if required > body.bytes.capacity() {
        let capacity = required.max(body.bytes.capacity() * 2).min(LIMIT);
        if body
            .bytes
            .try_reserve_exact(capacity - body.bytes.len())
            .is_err()
        {
            body.phase = Phase::Finished;
            return INVALID;
        }
    }
    body.bytes
        .extend_from_slice(unsafe { slice::from_raw_parts(chunk, count) });
    OK
}

/// # Safety
/// The handle is exclusively borrowed. The returned allocation is owned by the caller, who
/// must return its original pointer and capacity to `cr_mobile_snapshot_bytes_free` once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_snapshot_body_take(body: *mut SnapshotBody) -> SnapshotBytes {
    let empty = SnapshotBytes {
        data: ptr::null_mut(),
        length: 0,
        capacity: 0,
    };
    let Some(body) = (unsafe { body.as_mut() }) else {
        return empty;
    };
    if body.phase != Phase::Body {
        return empty;
    }
    body.phase = Phase::Finished;
    if body.bytes.is_empty() {
        return empty;
    }
    let mut bytes = mem::ManuallyDrop::new(mem::take(&mut body.bytes));
    SnapshotBytes {
        data: bytes.as_mut_ptr(),
        length: bytes.len(),
        capacity: bytes.capacity(),
    }
}

/// # Safety
/// Drop the live handle once, after its last borrow. A previously taken allocation stays valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_snapshot_body_drop(body: *mut SnapshotBody) {
    if !body.is_null() {
        drop(unsafe { Box::from_raw(body) })
    }
}

/// # Safety
/// `data` and `capacity` come from the same take operation and have not previously been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_snapshot_bytes_free(data: *mut u8, capacity: usize) {
    if !data.is_null() {
        drop(unsafe { Vec::from_raw_parts(data, 0, capacity) })
    }
}
