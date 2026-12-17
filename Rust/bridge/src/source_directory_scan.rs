//! Select local Codex rollout files using Darwin's URL and package rules.
//! Foundation prefetches these resource keys for the recursive directory walk.
use std::cmp::Ordering;
use std::ffi::c_void;
use std::ptr::{self, NonNull};

type Ref = *const c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLEnumeratorCreateForDirectoryURL(
        allocator: Ref,
        root: Ref,
        options: usize,
        keys: Ref,
    ) -> Ref;
    fn CFURLEnumeratorGetNextURL(enumerator: Ref, url: *mut Ref, error: *mut Ref) -> isize;
    fn CFURLEnumeratorSkipDescendents(enumerator: Ref);
    fn CFURLCopyResourcePropertiesForKeys(url: Ref, keys: Ref, error: *mut Ref) -> Ref;
    fn CFDictionaryGetValue(properties: Ref, key: Ref) -> Ref;
    fn CFURLCopyPathExtension(url: Ref) -> Ref;
    fn CFEqual(lhs: Ref, rhs: Ref) -> u8;
    fn CFStringGetLength(value: Ref) -> isize;
    fn CFRelease(object: Ref);
    fn CFGetTypeID(object: Ref) -> usize;
    fn CFDateGetTypeID() -> usize;
    fn CFDateGetAbsoluteTime(date: Ref) -> f64;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(number: Ref, kind: isize, value: *mut i64) -> u8;
    static kCFURLContentModificationDateKey: Ref;
    static kCFURLFileSizeKey: Ref;
    static kCFURLIsDirectoryKey: Ref;
    static kCFURLIsRegularFileKey: Ref;
    static kCFURLIsSymbolicLinkKey: Ref;
    static kCFBooleanTrue: Ref;
}

/// Own a non-null object returned by a CF create/copy function.
struct Owned(NonNull<c_void>);
impl Owned {
    fn new(value: Ref) -> Option<Self> {
        NonNull::new(value.cast_mut()).map(Self)
    }
    fn get(&self) -> Ref {
        self.0.as_ptr()
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.get()) }
    }
}

/// # Safety
/// The root and resource-key array must be live Core Foundation objects. The caller
/// owns the returned enumerator and may use it from only one task at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_create_source_directory(root: Ref, keys: Ref) -> Ref {
    if root.is_null() || keys.is_null() {
        return ptr::null();
    }
    unsafe { directory(root, keys, true) }
}

unsafe fn directory(root: Ref, keys: Ref, skip_packages: bool) -> Ref {
    const RECURSE: usize = 1;
    const SKIP_INVISIBLE: usize = 2;
    const SKIP_PACKAGE_CONTENTS: usize = 8;
    const PREORDER: usize = 16;
    let flags = RECURSE
        | SKIP_INVISIBLE
        | PREORDER
        | if skip_packages {
            SKIP_PACKAGE_CONTENTS
        } else {
            0
        };
    unsafe { CFURLEnumeratorCreateForDirectoryURL(ptr::null(), root, flags, keys) }
}

unsafe fn next_url(enumerator: Ref, strict: bool) -> Result<Option<Ref>, ()> {
    loop {
        let mut url = ptr::null();
        let mut failure = ptr::null();
        match unsafe { CFURLEnumeratorGetNextURL(enumerator, &mut url, &mut failure) } {
            1 => return Ok(Some(url)),
            2 => return Ok(None),
            3 => {
                // Only rebuilds require a complete walk. Release the retained CFError.
                drop(Owned::new(failure));
                if strict {
                    return Err(());
                }
            }
            _ => return Err(()),
        }
    }
}

unsafe fn matches_extension(url: Ref, extension: Ref, match_missing: bool) -> bool {
    // Swift URL.pathExtension supplies an empty string when Core Foundation
    // supplies no extension, including for a trailing dot.
    Owned::new(unsafe { CFURLCopyPathExtension(url) }).map_or(match_missing, |ext| unsafe {
        CFEqual(ext.get(), extension) != 0
    })
}

/// # Safety
/// The enumerator is exclusively borrowed, the property keys and extension are live
/// CF objects, and both output slots are writable. The cancellation callback must not
/// advance this enumerator. A returned URL is borrowed until the next advance.
/// An error from a resource-property lookup transfers its retained CFError to the caller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_next_source_url(
    enumerator: Ref,
    keys: Ref,
    extension: Ref,
    cancelled: Option<extern "C" fn() -> u8>,
    url: *mut Ref,
    error: *mut Ref,
) -> i8 {
    unsafe { next_source_url(enumerator, keys, extension, cancelled, url, error, false) }
}

/// # Safety
/// Same as `cr_next_source_url`. Returns -3 if the directory walk is incomplete.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_next_rebuild_source_url(
    enumerator: Ref,
    keys: Ref,
    extension: Ref,
    cancelled: Option<extern "C" fn() -> u8>,
    url: *mut Ref,
    error: *mut Ref,
) -> i8 {
    unsafe { next_source_url(enumerator, keys, extension, cancelled, url, error, true) }
}

unsafe fn next_source_url(
    enumerator: Ref,
    keys: Ref,
    extension: Ref,
    cancelled: Option<extern "C" fn() -> u8>,
    url: *mut Ref,
    error: *mut Ref,
    strict: bool,
) -> i8 {
    let (Some(out), Some(error), Some(cancelled)) = (
        unsafe { url.as_mut() },
        unsafe { error.as_mut() },
        cancelled,
    ) else {
        return 0;
    };
    *out = ptr::null();
    *error = ptr::null();
    if enumerator.is_null() || keys.is_null() || extension.is_null() {
        return 0;
    }
    let match_missing = unsafe { CFStringGetLength(extension) == 0 };
    loop {
        let url = match unsafe { next_url(enumerator, strict) } {
            Ok(Some(url)) => url,
            Ok(None) => return 0,
            Err(()) => return -3,
        };
        if cancelled() != 0 {
            return -1;
        }
        let Some(values) =
            Owned::new(unsafe { CFURLCopyResourcePropertiesForKeys(url, keys, error) })
        else {
            return -2;
        };
        let yes = |key| unsafe { CFDictionaryGetValue(values.get(), key) == kCFBooleanTrue };
        if yes(unsafe { kCFURLIsSymbolicLinkKey }) {
            if yes(unsafe { kCFURLIsDirectoryKey }) {
                unsafe { CFURLEnumeratorSkipDescendents(enumerator) }
            }
            continue;
        }
        if yes(unsafe { kCFURLIsRegularFileKey })
            && unsafe { matches_extension(url, extension, match_missing) }
        {
            *out = url;
            return 1;
        }
    }
}

type VisitLog = extern "C" fn(*mut c_void, Ref, u64, f64);

/// # Safety
/// The root is a live CFURL, keys are the modification date and file size keys,
/// and extension is a CFString. The callback borrows its URL for one invocation.
/// Context must remain live throughout this synchronous walk.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_visit_activity_logs(
    root: Ref,
    keys: Ref,
    extension: Ref,
    since: f64,
    maximum_size: u64,
    context: *mut c_void,
    visit: Option<VisitLog>,
) {
    let Some(visit) = visit else { return };
    if root.is_null() || keys.is_null() || extension.is_null() {
        return;
    }
    let Some(enumerator) = Owned::new(unsafe { directory(root, keys, false) }) else {
        return;
    };
    let match_missing = unsafe { CFStringGetLength(extension) == 0 };
    while let Ok(Some(url)) = unsafe { next_url(enumerator.get(), false) } {
        if !unsafe { matches_extension(url, extension, match_missing) } {
            continue;
        }
        // The dashboard skips a failed metadata read and preserves enumeration order.
        let Some(properties) =
            Owned::new(unsafe { CFURLCopyResourcePropertiesForKeys(url, keys, ptr::null_mut()) })
        else {
            continue;
        };
        let date =
            unsafe { CFDictionaryGetValue(properties.get(), kCFURLContentModificationDateKey) };
        if date.is_null() || unsafe { CFGetTypeID(date) != CFDateGetTypeID() } {
            continue;
        }
        let modified = unsafe { CFDateGetAbsoluteTime(date) };
        if matches!(modified.partial_cmp(&since), None | Some(Ordering::Less)) {
            continue;
        }
        let bytes = unsafe { CFDictionaryGetValue(properties.get(), kCFURLFileSizeKey) };
        if bytes.is_null() || unsafe { CFGetTypeID(bytes) != CFNumberGetTypeID() } {
            continue;
        }
        let mut size: i64 = 0;
        const SIGNED_64: isize = 4; // kCFNumberSInt64Type
        if unsafe { CFNumberGetValue(bytes, SIGNED_64, &mut size) } != 0
            && let Ok(size) = u64::try_from(size)
            && size <= maximum_size
        {
            visit(context, url, size, modified);
        }
    }
}
