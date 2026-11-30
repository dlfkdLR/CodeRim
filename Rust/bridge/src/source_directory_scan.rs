//! Select local Codex rollout files using Darwin's URL and package rules.
//! Foundation prefetches these resource keys for the recursive directory walk.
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
    fn CFRelease(object: Ref);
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
    const RECURSE: usize = 1;
    const SKIP_INVISIBLE: usize = 2;
    const SKIP_PACKAGE_CONTENTS: usize = 8;
    const PREORDER: usize = 16;
    unsafe {
        CFURLEnumeratorCreateForDirectoryURL(
            ptr::null(),
            root,
            RECURSE | SKIP_INVISIBLE | SKIP_PACKAGE_CONTENTS | PREORDER,
            keys,
        )
    }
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
    loop {
        let mut url = ptr::null();
        let mut failure = ptr::null();
        match unsafe { CFURLEnumeratorGetNextURL(enumerator, &mut url, &mut failure) } {
            1 => {}
            3 => {
                // FileManager's nil error handler skips entries it cannot enumerate.
                drop(Owned::new(failure));
                continue;
            }
            _ => return 0,
        }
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
            && Owned::new(unsafe { CFURLCopyPathExtension(url) })
                .is_some_and(|ext| unsafe { CFEqual(ext.get(), extension) != 0 })
        {
            *out = url;
            return 1;
        }
    }
}
