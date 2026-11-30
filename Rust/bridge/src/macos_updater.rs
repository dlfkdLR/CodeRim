//! Local Sparkle configuration, executable identity and user-initiated recovery state.
use objc2::{msg_send, runtime::AnyObject};
use objc2_foundation::{NSString, ns_string};
use std::{
    ffi::{c_char, c_void},
    mem::MaybeUninit,
};

#[repr(C)]
#[derive(Default)]
pub struct Runtime {
    user_check: bool,
    prompting: bool,
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_updater_request(state: &mut Runtime, replaced: bool) -> bool {
    if !replaced {
        state.user_check = true;
    }
    replaced
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_updater_end_check(state: &mut Runtime) -> bool {
    std::mem::take(&mut state.user_check)
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_updater_begin_prompt(state: &mut Runtime) -> bool {
    !std::mem::replace(&mut state.prompting, true)
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_updater_end_prompt(state: &mut Runtime) {
    state.prompting = false;
}

#[repr(C)]
pub struct FileIdentity {
    device: u64,
    inode: u64,
    modified: i64,
    size: i64,
}

/// # Safety
/// The caller lends a NUL-terminated path and a writable output through this
/// call. Only a successful read of a regular file writes the output.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_updater_file(path: *const c_char, output: *mut FileIdentity) -> bool {
    if path.is_null() || output.is_null() {
        return false;
    }
    let mut stat = MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::stat(path, stat.as_mut_ptr()) } != 0 {
        return false;
    }
    let stat = unsafe { stat.assume_init() };
    if stat.st_mode & libc::S_IFMT != libc::S_IFREG {
        return false;
    }
    unsafe {
        output.write(FileIdentity {
            device: u64::from(stat.st_dev as u32),
            inode: stat.st_ino,
            modified: stat.st_mtime,
            size: stat.st_size,
        });
    }
    true
}

type Object = *const c_void;
type FeedCheck = extern "C" fn(Object) -> bool;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDictionaryGetValue(info: Object, key: Object) -> Object;
    fn CFGetTypeID(value: Object) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFStringGetLength(value: Object) -> isize;
    static kCFBooleanTrue: Object;
}

/// # Safety
/// The caller lends an NSBundle for this synchronous call. Its infoDictionary
/// is read directly to avoid copying unrelated plist entries into Swift.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_updater_allows_bundle(
    bundle: Option<&AnyObject>,
    validate_feed: Option<FeedCheck>,
) -> bool {
    let Some(bundle) = bundle else { return false };
    let info: Object = unsafe { msg_send![bundle, infoDictionary] };
    unsafe { cr_updater_allows_dictionary(info, validate_feed) }
}

/// # Safety
/// `info` is a live NSDictionary of bridged Foundation objects. The callback
/// must consume the provided NSString before returning. Nothing is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_updater_allows_dictionary(
    info: Object,
    validate_feed: Option<FeedCheck>,
) -> bool {
    let Some(validate) = validate_feed else {
        return false;
    };
    if info.is_null() {
        return false;
    }
    let value =
        |key: &NSString| unsafe { CFDictionaryGetValue(info, (key as *const NSString).cast()) };
    let feed = value(ns_string!("SUFeedURL"));
    let key = value(ns_string!("SUPublicEDKey"));
    let string_id = unsafe { CFStringGetTypeID() };
    let is_string =
        |object: Object| !object.is_null() && unsafe { CFGetTypeID(object) } == string_id;
    if !is_string(feed) || !is_string(key) || unsafe { CFStringGetLength(key) } == 0 {
        return false;
    }
    if value(ns_string!("SURequireSignedFeed")) != unsafe { kCFBooleanTrue }
        || value(ns_string!("SUVerifyUpdateBeforeExtraction")) != unsafe { kCFBooleanTrue }
    {
        return false;
    }
    let expiry = value(ns_string!("SUSignedFeedFailureExpirationInterval"));
    if expiry.is_null() || unsafe { CFGetTypeID(expiry) != CFNumberGetTypeID() } {
        return false;
    }
    // NSNumber.doubleValue includes NSDecimalNumber and signed zero.
    let number = unsafe { &*expiry.cast::<AnyObject>() };
    let interval: f64 = unsafe { msg_send![number, doubleValue] };
    interval == 0.0 && validate(feed)
}
