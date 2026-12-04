//! Local Sparkle configuration.
use objc2::{msg_send, runtime::AnyObject};
use objc2_foundation::{NSString, ns_string};
use std::ffi::c_void;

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
