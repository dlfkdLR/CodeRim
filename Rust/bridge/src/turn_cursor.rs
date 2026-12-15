//! Incremental state for one Codex rollout. The host owns the file descriptor and
//! decodes matching JSON records into reference-epoch dates.
#[path = "codex_attachment_title.rs"]
mod attachment_title;

use super::{Scan, read_at, scan};
use std::{ffi::c_void, io};

const WINDOW: usize = 256;
const NONE: u64 = u64::MAX;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Event {
    since: f64,
    kind: u8, // 0 absent, 1 running, 2 ended
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Cursor {
    device: u64,
    inode: u64,
    size: u64,
    offset: u64,
    boundary_start: u64,
    boundary_end: u64,
    modified: f64,
    event: Event,
    valid: u8,
    prefix: [u8; WINDOW],
    anchor: [u8; WINDOW],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Metadata {
    device: u64,
    inode: u64,
    size: u64,
    modified: f64,
}

type Decode = unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut Event) -> bool;

fn width(size: u64) -> usize {
    size.min(WINDOW as u64) as usize
}

impl Cursor {
    fn reusable(
        &self,
        fd: i32,
        decode: &mut impl FnMut(&[u8]) -> Option<Event>,
    ) -> io::Result<bool> {
        let prefix = &self.prefix[..width(self.size)];
        let anchor = &self.anchor[..width(self.offset)];
        let anchor_start = self.offset - anchor.len() as u64;
        let mut window = [0; WINDOW];
        read_at(fd, 0, &mut window[..prefix.len()])?;
        if &window[..prefix.len()] != prefix {
            return Ok(false);
        }
        if self.offset > prefix.len() as u64 {
            read_at(fd, anchor_start, &mut window[..anchor.len()])?;
            if &window[..anchor.len()] != anchor {
                return Ok(false);
            }
        }
        if self.boundary_start == NONE {
            return Ok(true);
        }
        // The file can change between decoding an event and recording its
        // prefix/anchor. Even an overlapping window cannot attest that the
        // saved event still describes those bytes. Decode its boundary again.
        let mut bytes = vec![0; (self.boundary_end - self.boundary_start) as usize];
        read_at(fd, self.boundary_start, &mut bytes)?;
        Ok(decode(&bytes) == Some(self.event))
    }

    fn capture(
        fd: i32,
        meta: Metadata,
        scan: Scan,
        event: Event,
        previous: Option<&Self>,
    ) -> io::Result<Self> {
        let offset = if scan.completed_offset != NONE {
            scan.completed_offset
        } else {
            previous.map_or(0, |p| p.offset)
        };
        let (start, end) = if scan.boundary_start != NONE {
            (scan.boundary_start, scan.boundary_end)
        } else {
            previous.map_or((NONE, NONE), |p| (p.boundary_start, p.boundary_end))
        };
        let mut next = Self {
            device: meta.device,
            inode: meta.inode,
            size: meta.size,
            offset,
            boundary_start: start,
            boundary_end: end,
            modified: meta.modified,
            event,
            valid: 1,
            prefix: [0; WINDOW],
            anchor: [0; WINDOW],
        };
        let p = width(meta.size);
        let a = width(offset);
        read_at(fd, 0, &mut next.prefix[..p])?;
        if offset <= p as u64 {
            next.anchor[..a].copy_from_slice(&next.prefix[offset as usize - a..offset as usize]);
        } else {
            read_at(fd, offset - a as u64, &mut next.anchor[..a])?;
        }
        Ok(next)
    }
}

/// # Safety
/// The cursor is zero-initialized or a bytewise copy of a previously returned
/// cursor. The caller exclusively lends it, the live descriptor, context and
/// output for this call. The decoder consumes its borrowed bytes synchronously.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_turn_cursor_read(
    cursor: *mut Cursor,
    fd: i32,
    meta: Metadata,
    record_limit: usize,
    context: *mut c_void,
    decode: Option<Decode>,
    out: *mut Event,
) -> bool {
    let (Some(state), Some(callback)) = (unsafe { cursor.as_mut() }, decode) else {
        return false;
    };
    if fd < 0 || out.is_null() || meta.size > i64::MAX as u64 || record_limit > 4 * 1024 * 1024 {
        return false;
    }
    if state.valid != 0
        && (state.offset > state.size
            || (state.boundary_start != NONE
                && (state.boundary_end > state.offset
                    || state.boundary_start > state.boundary_end
                    || state.boundary_end - state.boundary_start > 4 * 1024 * 1024)))
    {
        return false;
    }
    let mut decode = |bytes: &[u8]| {
        let mut event = Event::default();
        let ok = unsafe { callback(context, bytes.as_ptr(), bytes.len(), &mut event) };
        (ok && matches!(event.kind, 1 | 2)).then_some(event)
    };
    let mut prior = None;
    if state.valid != 0
        && state.device == meta.device
        && state.inode == meta.inode
        && meta.size >= state.size
    {
        if meta.size == state.size && meta.modified == state.modified {
            unsafe { out.write(state.event) };
            return true;
        }
        if meta.size > state.size {
            match state.reusable(fd, &mut decode) {
                Ok(true) => prior = Some(&*state),
                Ok(false) => {}
                Err(_) => return false,
            }
        }
    }
    let mut event = prior.map_or(Event::default(), |p| p.event);
    let Ok(result) = scan(
        fd,
        prior.map_or(0, |p| p.offset),
        meta.size,
        true,
        record_limit,
        |bytes| {
            if let Some(found) = decode(bytes) {
                event = found;
                true
            } else {
                false
            }
        },
    ) else {
        return false;
    };
    let Ok(next) = Cursor::capture(fd, meta, result, event, prior) else {
        return false;
    };
    *state = next;
    unsafe { out.write(event) };
    true
}

fn file_stat(path: *const std::ffi::c_char) -> Option<libc::stat> {
    let mut out = std::mem::MaybeUninit::uninit();
    // SAFETY: the caller lends a NUL-terminated path and lstat initializes out on success.
    (!path.is_null() && unsafe { libc::lstat(path, out.as_mut_ptr()) } == 0)
        .then(|| unsafe { out.assume_init() })
}

fn reference_mtime(value: &libc::stat) -> f64 {
    // Foundation constructs its Date relative to 2001 before adding the fractional
    // second. Subtracting this after adding nanoseconds can shift the final bit.
    (i128::from(value.st_mtime) - 978_307_200) as f64 + value.st_mtime_nsec as f64 / 1e9
}

// A rollout can be replaced after lstat. Keep alias handling with the
// native reader and never wait for a writer or read a special file here.
fn open_regular_rollout(path: &std::ffi::CStr) -> Option<std::fs::File> {
    use std::os::fd::FromRawFd;

    let flags =
        libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_NOFOLLOW;
    // SAFETY: path is NUL-terminated and borrowed through open. No file creation.
    let fd = unsafe { libc::open(path.as_ptr(), flags) };
    if fd < 0 {
        return None;
    }
    // SAFETY: open returned a new descriptor. File takes sole ownership.
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    file.metadata().ok()?.is_file().then_some(file)
}

/// # Safety
/// The NUL-terminated filesystem path is borrowed for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_turn_recent_rollout(path: *const std::ffi::c_char, now: f64) -> bool {
    file_stat(path).is_some_and(|s| now - reference_mtime(&s) < 6.0 * 3600.0)
}

/// # Safety
/// The caller lends a path and initialized output storage, then owns a successful descriptor.
/// -1 means unavailable; -2 delegates special files and aliases to FileHandle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_open_turn_rollout(
    path: *const std::ffi::c_char,
    out: *mut Metadata,
) -> i32 {
    use std::os::fd::IntoRawFd;
    if out.is_null() {
        return -1;
    }
    let Some(s) = file_stat(path) else { return -1 };
    if s.st_mode & libc::S_IFMT != libc::S_IFREG {
        return -2;
    }
    // The monitor's earlier eligibility check and this metadata observation are
    // intentionally independent. The older cursor accepts the pathname metadata
    // preceding open, including if a writer replaces the file between these calls.
    // SAFETY: file_stat rejected null. The caller lends a NUL-terminated path.
    let path = unsafe { std::ffi::CStr::from_ptr(path) };
    let Some(file) = open_regular_rollout(path) else {
        return -1;
    };
    unsafe {
        out.write(Metadata {
            device: s.st_dev as u64,
            inode: s.st_ino,
            size: s.st_size as u64,
            modified: reference_mtime(&s),
        })
    };
    file.into_raw_fd()
}

/// # Safety
/// Same exclusive descriptor/cursor/output and callback requirements as cr_turn_cursor_read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_observe_turn_cursor(
    cursor: *mut Cursor,
    fd: i32,
    meta: Metadata,
    record_limit: usize,
    context: *mut c_void,
    decode: Option<Decode>,
    filter_ended: bool,
    now: f64,
    out: *mut Event,
) -> bool {
    if !unsafe { cr_turn_cursor_read(cursor, fd, meta, record_limit, context, decode, out) } {
        return false;
    }
    // Keep the underlying event even when it is hidden: moving the clock back
    // or toggling an unfiltered read must return the same completion.
    let event = unsafe { &mut *out };
    if filter_ended
        && event.kind == 2
        && (now - event.since).partial_cmp(&90.0) != Some(std::cmp::Ordering::Less)
    {
        *event = Event::default();
    }
    true
}
