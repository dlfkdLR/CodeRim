//! Independent, latest-pending writers for the two companion destinations. The
//! host supplies immutable Swift values, their equality and filesystem errors.
use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    sync::{Mutex, OnceLock},
};

type Release = extern "C" fn(*mut c_void);
type Encode = extern "C" fn(*mut c_void) -> *mut c_void;

struct Owned {
    value: NonNull<c_void>,
    release: Release,
}

// The host lends one independently retained, thread-safe object. Drop releases
// that ownership exactly once. Callbacks never receive a pointer into Rust.
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        (self.release)(self.value.as_ptr())
    }
}

#[derive(Default)]
struct State {
    running: bool,
    pending: Option<Owned>,
    last_success: Option<Owned>,
}

pub struct Queue {
    state: Mutex<State>,
    release: Release,
}

#[repr(C)]
#[derive(Default)]
pub struct Work {
    submission: *mut c_void,
    last_success: *mut c_void,
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_companion_queue_new(release: Option<Release>) -> *mut Queue {
    release.map_or(ptr::null_mut(), |release| {
        Box::into_raw(Box::new(Queue {
            state: Mutex::default(),
            release,
        }))
    })
}

/// # Safety
/// The queue must come from new and there must be no outstanding calls or consumer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_companion_queue_free(queue: *mut Queue) {
    if !queue.is_null() {
        drop(unsafe { Box::from_raw(queue) });
    }
}

/// # Safety
/// The queue is live. A nonnull submission transfers one owning host reference.
/// A true result requires scheduling one serial drain of this destination.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_companion_queue_submit(
    queue: *const Queue,
    submission: *mut c_void,
) -> bool {
    let (Some(queue), Some(value)) = (unsafe { queue.as_ref() }, NonNull::new(submission)) else {
        return false;
    };
    let (old, start) = {
        let mut state = queue.state.lock().unwrap();
        let start = !std::mem::replace(&mut state.running, true);
        (
            state.pending.replace(Owned {
                value,
                release: queue.release,
            }),
            start,
        )
    };
    // ARC destruction may reenter the application. Release outside the state lock.
    drop(old);
    start
}

/// # Safety
/// Only the one serial consumer may take work. The returned submission transfers
/// an owning reference; last_success is borrowed until this consumer commits.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_companion_queue_take(queue: *const Queue) -> Work {
    let Some(queue) = (unsafe { queue.as_ref() }) else {
        return Work::default();
    };
    let mut state = queue.state.lock().unwrap();
    let Some(item) = state.pending.take() else {
        state.running = false;
        return Work::default();
    };
    let submission = item.value.as_ptr();
    std::mem::forget(item);
    Work {
        submission,
        last_success: state
            .last_success
            .as_ref()
            .map_or(ptr::null_mut(), |s| s.value.as_ptr()),
    }
}

/// # Safety
/// After a successful write the serial consumer transfers a retained model. Its
/// owner must exclude the cached encoded bytes from this longer-lived reference.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_companion_queue_commit(queue: *const Queue, model: *mut c_void) {
    let (Some(queue), Some(value)) = (unsafe { queue.as_ref() }, NonNull::new(model)) else {
        return;
    };
    let old = queue.state.lock().unwrap().last_success.replace(Owned {
        value,
        release: queue.release,
    });
    drop(old);
}

pub struct Encoding {
    result: OnceLock<Option<Owned>>,
    release: Release,
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_companion_encoding_new(release: Option<Release>) -> *mut Encoding {
    release.map_or(ptr::null_mut(), |release| {
        Box::into_raw(Box::new(Encoding {
            result: OnceLock::new(),
            release,
        }))
    })
}

/// # Safety
/// The encoding handle must be live until both consumers finish. The synchronous
/// callback returns one retained immutable Result object, including encoding errors.
/// It must not reenter this function on the same handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_companion_encode_once(
    cache: *const Encoding,
    context: *mut c_void,
    encode: Option<Encode>,
) -> *mut c_void {
    let (Some(cache), Some(encode)) = (unsafe { cache.as_ref() }, encode) else {
        return ptr::null_mut();
    };
    cache
        .result
        .get_or_init(|| {
            NonNull::new(encode(context)).map(|value| Owned {
                value,
                release: cache.release,
            })
        })
        .as_ref()
        .map_or(ptr::null_mut(), |s| s.value.as_ptr())
}

/// # Safety
/// Free once, after all users of the borrowed result release their handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_companion_encoding_free(cache: *mut Encoding) {
    if !cache.is_null() {
        drop(unsafe { Box::from_raw(cache) });
    }
}
