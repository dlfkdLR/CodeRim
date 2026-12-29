//! Bounded, synchronous C ABI for SwiftUI and WidgetKit. The input buffers are
//! borrowed for one call. Rust owns a successful response until its request
//! handle is released. No caller-provided address is ever freed by Rust.
#![deny(unsafe_op_in_unsafe_fn)]

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

mod live;
mod mobile;
mod widget;

const MAX_HANDLES: usize = 64;
const MAX_OPTIONS: usize = 16 * 1024;
const MAX_BODY: usize = 1_048_576;
const MAX_RESULT: usize = 1_048_576;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Status {
    Ok = 0,
    InvalidRequest = 1,
    Unsupported = 2,
    Cancelled = 3,
    InvalidHandle = 4,
    TooLarge = 5,
    Failed = 6,
}

#[repr(C)]
pub struct Response {
    pub data: *const u8,
    pub len: usize,
    pub status: Status,
}

impl Response {
    fn error(status: Status) -> Self {
        Self {
            status,
            len: 0,
            data: std::ptr::null(),
        }
    }
}

#[derive(Default)]
struct Slot {
    used: bool,
    cancelled: Arc<AtomicBool>,
    result: Option<Box<[u8]>>,
}

static NEXT: AtomicU64 = AtomicU64::new(1);
static HANDLES: LazyLock<Mutex<HashMap<u64, Slot>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn handles() -> MutexGuard<'static, HashMap<u64, Slot>> {
    HANDLES.lock().unwrap_or_else(|err| err.into_inner())
}

#[unsafe(no_mangle)]
pub extern "C" fn coderim_apple_v1_version() -> u32 {
    1
}

/// Returns zero when the caller already has too many outstanding requests.
#[unsafe(no_mangle)]
pub extern "C" fn coderim_apple_v1_begin() -> u64 {
    catch_unwind(|| {
        let mut slots = handles();
        if slots.len() >= MAX_HANDLES {
            return 0;
        }
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        if id == 0 || slots.contains_key(&id) {
            return 0;
        }
        slots.insert(id, Slot::default());
        id
    })
    .unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "C" fn coderim_apple_v1_cancel(id: u64) -> Status {
    let slots = handles();
    let Some(slot) = slots.get(&id) else {
        return Status::InvalidHandle;
    };
    // A completed result remains readable. Only release invalidates its bytes.
    slot.cancelled.store(true, Ordering::Release);
    Status::Ok
}

/// Release once, after copying the response into caller-owned memory.
#[unsafe(no_mangle)]
pub extern "C" fn coderim_apple_v1_release(id: u64) -> Status {
    let Some(slot) = handles().remove(&id) else {
        return Status::InvalidHandle;
    };
    slot.cancelled.store(true, Ordering::Release);
    Status::Ok
}

fn cancelled(flag: &AtomicBool) -> Result<(), Status> {
    if flag.load(Ordering::Acquire) {
        Err(Status::Cancelled)
    } else {
        Ok(())
    }
}

unsafe fn borrowed<'a>(data: *const u8, len: usize, maximum: usize) -> Result<&'a [u8], Status> {
    if len > maximum {
        return Err(Status::TooLarge);
    }
    if len == 0 {
        return Ok(&[]);
    }
    if data.is_null() {
        return Err(Status::InvalidRequest);
    }
    // SAFETY: The call contract guarantees initialized, immutable input for
    // the duration of this invocation. The length was bounded above.
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}

fn run(id: u64, operation: u32, options: &[u8], body: &[u8]) -> Result<Response, Status> {
    let token = {
        let mut slots = handles();
        let slot = slots.get_mut(&id).ok_or(Status::InvalidHandle)?;
        if slot.used {
            return Err(Status::InvalidHandle);
        }
        slot.used = true;
        slot.cancelled.clone()
    };
    cancelled(&token)?;
    let result = match operation {
        1 => widget::timeline(options, body, &token),
        2 => mobile::controller(options, body),
        3 => mobile::direct(options, body),
        _ => Err(Status::Unsupported),
    }?;
    if result.len() > MAX_RESULT {
        return Err(Status::TooLarge);
    }
    let mut slots = handles();
    cancelled(&token)?;
    let slot = slots.get_mut(&id).ok_or(Status::Cancelled)?;
    let bytes = slot.result.insert(result.into_boxed_slice());
    Ok(Response {
        status: Status::Ok,
        data: bytes.as_ptr(),
        len: bytes.len(),
    })
}

/// Perform one operation using a handle from coderim_apple_v1_begin.
///
/// # Safety
/// Nonempty inputs must be initialized readable byte ranges valid for this
/// call, without concurrent mutation. Copy the result before releasing the
/// handle. Do not use its data concurrently with release. Cancellation can
/// safely run on a different thread, even after the operation has completed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn coderim_apple_v1_call(
    id: u64,
    operation: u32,
    options: *const u8,
    options_len: usize,
    body: *const u8,
    body_len: usize,
) -> Response {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: See the input lifetime contract above. No borrowed bytes
        // escape run(). The result is a newly allocated, immutable encoding.
        let request = unsafe { borrowed(options, options_len, MAX_OPTIONS)? };
        let payload = unsafe { borrowed(body, body_len, MAX_BODY)? };
        run(id, operation, request, payload)
    }))
    .unwrap_or(Err(Status::Failed))
    .unwrap_or_else(Response::error)
}

#[cfg(test)]
mod tests;
