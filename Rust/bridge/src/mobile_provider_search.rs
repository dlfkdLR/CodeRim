//! Localized search for the two iPhone provider lists. Use Darwin's string
//! matching and preserve the input order, including duplicate provider IDs.
use core::ffi::c_void;

type Object = *const c_void;

#[repr(C)]
struct Range {
    location: isize,
    length: isize,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(array: Object) -> isize;
    fn CFArrayGetValueAtIndex(array: Object, index: isize) -> Object;
    fn CFStringGetLength(string: Object) -> isize;
    fn CFStringFindWithOptionsAndLocale(
        source: Object,
        query: Object,
        range: Range,
        options: usize,
        locale: Object,
        result: *mut Range,
    ) -> u8;
}

/// # Safety
/// `pairs` is a live CFArray of alternating CFString names and IDs. `query` is
/// a nonempty CFString and `locale` is the current CFLocale. The host lends a
/// disjoint output array of at least one index per pair. No object is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_search_providers(
    pairs: Object,
    query: Object,
    locale: Object,
    output: *mut usize,
    capacity: usize,
) -> usize {
    if pairs.is_null() || query.is_null() || locale.is_null() {
        return usize::MAX;
    }
    // SAFETY: the host supplies a CFArray with a nonnegative count.
    let length = unsafe { CFArrayGetCount(pairs) };
    if length % 2 != 0 || (length / 2) as usize > capacity || (length > 0 && output.is_null()) {
        return usize::MAX;
    }
    let matches = |i| {
        // SAFETY: each index is in the array, whose elements are live CFStrings.
        unsafe {
            let string = CFArrayGetValueAtIndex(pairs, i);
            let range = Range {
                location: 0,
                length: CFStringGetLength(string),
            };
            // kCFCompareCaseInsensitive | kCFCompareNonliteral preserves canonical
            // Unicode equivalence. The explicit locale supplies localized casing.
            CFStringFindWithOptionsAndLocale(
                string,
                query,
                range,
                1 | 16,
                locale,
                core::ptr::null_mut(),
            ) != 0
        }
    };
    let mut written = 0;
    for i in 0..length / 2 {
        if matches(2 * i) || matches(2 * i + 1) {
            // SAFETY: at most one result is written per pair.
            unsafe { output.add(written).write(i as usize) };
            written += 1;
        }
    }
    written
}
