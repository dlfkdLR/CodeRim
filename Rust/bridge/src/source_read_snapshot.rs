//! Darwin's COW clone pins a single generation while the collector reads it.
use libc::{c_char, c_int, stat};
use std::ffi::{CStr, CString, OsStr};
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;

// From Darwin's <uuid/uuid.h>. Both functions only fill caller-owned arrays.
unsafe extern "C" {
    fn uuid_generate_random(output: *mut u8);
    fn uuid_unparse_upper(uuid: *const u8, output: *mut c_char);
}

fn same_version(a: &stat, b: &stat) -> bool {
    a.st_dev == b.st_dev
        && a.st_ino == b.st_ino
        && a.st_size == b.st_size
        && a.st_mtime == b.st_mtime
        && a.st_mtime_nsec == b.st_mtime_nsec
        && a.st_ctime == b.st_ctime
        && a.st_ctime_nsec == b.st_ctime_nsec
}

/// # Safety
/// Non-null arguments must point to initialized Darwin stat structures for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_source_snapshot_accepts(
    saved: *const stat,
    current: *const stat,
) -> u8 {
    let (Some(saved), Some(current)) = (unsafe { saved.as_ref() }, unsafe { current.as_ref() })
    else {
        return 0;
    };
    let growing = current.st_size > saved.st_size
        && current.st_dev == saved.st_dev
        && current.st_ino == saved.st_ino;
    u8::from(growing || same_version(current, saved))
}

fn metadata(fd: c_int) -> Option<stat> {
    let mut value = MaybeUninit::uninit();
    // SAFETY: fstat initializes the entire output when it succeeds.
    (unsafe { libc::fstat(fd, value.as_mut_ptr()) } == 0).then(|| unsafe { value.assume_init() })
}

struct PrivateDirectory(CString);

impl PrivateDirectory {
    fn create(base: &CStr) -> Option<Self> {
        if base.to_bytes().is_empty() {
            return None;
        }
        let mut uuid = [0; 16];
        let mut label = [0; 37];
        // SAFETY: the arrays have the exact uuid_t and uuid_string_t capacities.
        unsafe {
            uuid_generate_random(uuid.as_mut_ptr());
            uuid_unparse_upper(uuid.as_ptr(), label.as_mut_ptr());
        }
        let mut path = base.to_bytes().to_vec();
        if !path.ends_with(b"/") {
            path.push(b'/');
        }
        path.extend_from_slice(b"CodeRimRead-");
        path.extend_from_slice(unsafe { CStr::from_ptr(label.as_ptr()) }.to_bytes());
        let path = CString::new(path).ok()?;
        // SAFETY: the NUL-terminated path is stable during both calls. Exclusive mkdir
        // rejects collisions; chmod reproduces Foundation's explicit 0700 under any umask.
        if unsafe { libc::mkdir(path.as_ptr(), 0o700) } != 0 {
            return None;
        }
        let owned = Self(path);
        (unsafe { libc::chmod(owned.0.as_ptr(), 0o700) } == 0).then_some(owned)
    }
}

impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        // Usually the clone has already been unlinked, so the empty directory is the only name.
        if unsafe { libc::rmdir(self.0.as_ptr()) } != 0 {
            let _ = std::fs::remove_dir_all(OsStr::from_bytes(self.0.to_bytes()));
        }
    }
}

fn capture(fd: c_int, expected: &stat, base: &CStr) -> Option<OwnedFd> {
    let directory = PrivateDirectory::create(base)?;
    let mut bytes = directory.0.as_bytes().to_vec();
    bytes.extend_from_slice(b"/source");
    let path = CString::new(bytes).ok()?;
    // SAFETY: the caller keeps fd open; path lives in the new private directory.
    if unsafe { libc::fclonefileat(fd, libc::AT_FDCWD, path.as_ptr(), 0) } != 0 {
        return None;
    }
    let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    let copied = unsafe { libc::open(path.as_ptr(), flags) };
    // An exhausted descriptor table can still create the clone. Remove its known
    // name before checking open, without requiring a descriptor for cleanup.
    unsafe { libc::unlink(path.as_ptr()) };
    if copied < 0 {
        return None;
    }
    // SAFETY: a successful open gives the clone an independently owned fd. Its
    // content remains addressable through that fd after the path is removed.
    let copied = unsafe { OwnedFd::from_raw_fd(copied) };
    if same_version(expected, &metadata(fd)?)
        && metadata(copied.as_raw_fd())?.st_size == expected.st_size
    {
        Some(copied)
    } else {
        None
    }
}

/// Returns an owned unlinked read descriptor, or -1 so the collector takes its
/// existing live-verification path. No source bytes are copied in user space.
///
/// # Safety
/// The caller keeps fd open, supplies an initialized stat and a NUL-terminated
/// temporary directory path, and owns the returned descriptor after success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_capture_source_snapshot(
    fd: c_int,
    expected: *const stat,
    base: *const c_char,
) -> c_int {
    let Some(expected) = (unsafe { expected.as_ref() }) else {
        return -1;
    };
    if fd < 0 || base.is_null() {
        return -1;
    }
    capture(fd, expected, unsafe { CStr::from_ptr(base) })
        .map(IntoRawFd::into_raw_fd)
        .unwrap_or(-1)
}
