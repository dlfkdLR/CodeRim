//! Policy functions shared by the Xcode iOS static library and host contract tests.
extern crate alloc;

#[path = "mobile_catalog_decode.rs"]
mod catalog_decode;
#[path = "mobile_dashboard.rs"]
mod dashboard;
#[path = "mobile_follow.rs"]
mod follow;
#[path = "mobile_pairing.rs"]
mod pairing;
#[path = "mobile_preferences_wire.rs"]
mod preferences_wire;
#[path = "mobile_reading.rs"]
mod reading;
#[path = "mobile_selection.rs"]
mod selection;
#[path = "mobile_snapshot_body.rs"]
mod snapshot_body;

/// The dashboard shows "just now", whole seconds, then whole minutes. Return
/// the displayed age in seconds so equal labels share one numeric value.
#[unsafe(no_mangle)]
pub extern "C" fn cr_mobile_dashboard_display_seconds(elapsed_seconds: f64) -> u64 {
    let seconds = elapsed_seconds as u64;
    match seconds {
        0..5 => 0,
        5..60 => seconds,
        _ => seconds - seconds % 60,
    }
}

/// # Safety
/// The caller lends 32 readable digest bytes and at least 64 writable output bytes.
/// No input is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_digest_hex(
    digest: *const u8,
    length: usize,
    output: *mut u8,
    capacity: usize,
) -> bool {
    if digest.is_null() || length != 32 || output.is_null() || capacity < 64 {
        return false;
    }
    // SAFETY: byte arrays are byte-aligned. Compute the complete value before writing.
    let text = crate::digest_text::lowercase_sha256(unsafe { &*digest.cast::<[u8; 32]>() });
    unsafe { output.cast::<[u8; 64]>().write(text) };
    true
}

/// Encodes the bytes supplied by ActivityKit without assuming a fixed token length.
///
/// # Safety
/// For a nonempty successful call the caller lends `length` readable input bytes and
/// `2 * length` writable, possibly uninitialized output bytes. The regions must be disjoint.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_push_token_hex(
    input: *const u8,
    length: usize,
    output: *mut u8,
    capacity: usize,
) -> bool {
    if length == 0 {
        return true;
    }
    if input.is_null() || output.is_null() || length > capacity.min(isize::MAX as usize) / 2 {
        return false;
    }
    // SAFETY: the input is initialized and disjoint from the Swift string buffer.
    let bytes = unsafe { core::slice::from_raw_parts(input, length) };
    let pairs = output.cast::<[u8; 2]>();
    for (index, &byte) in bytes.iter().enumerate() {
        // SAFETY: each byte-aligned pair fits in the checked capacity. Swift
        // lends uninitialized storage, so write without forming a u8 reference.
        unsafe {
            pairs
                .add(index)
                .write(crate::digest_text::lowercase_pair(byte))
        };
    }
    true
}

#[cfg(test)]
mod token_tests {
    use super::cr_mobile_push_token_hex;
    use core::{mem::MaybeUninit, ptr};

    #[test]
    fn initializes_only_the_token_bytes_in_caller_storage() {
        let token = [0x00, 0x0f, 0x1a, 0xc0, 0xff];
        let mut text = [MaybeUninit::<u8>::uninit(); 11];
        text[10].write(b'!');
        // SAFETY: the disjoint buffer has room for ten digits and a sentinel.
        assert!(unsafe {
            cr_mobile_push_token_hex(
                token.as_ptr(),
                token.len(),
                text.as_mut_ptr().cast(),
                text.len(),
            )
        });
        // SAFETY: success initializes the first ten bytes. The last was set above.
        assert_eq!(
            text.map(|byte| unsafe { byte.assume_init() }),
            *b"000f1ac0ff!"
        );
    }

    #[test]
    fn empty_and_rejected_tokens_do_not_write() {
        let input = [0xab, 0xcd];
        let mut output = [0x55; 4];
        // SAFETY: empty input needs no storage. Partial and missing buffers
        // must be rejected before any reads or writes.
        unsafe {
            assert!(cr_mobile_push_token_hex(ptr::null(), 0, ptr::null_mut(), 0));
            assert!(!cr_mobile_push_token_hex(
                input.as_ptr(),
                2,
                output.as_mut_ptr(),
                3
            ));
            assert!(!cr_mobile_push_token_hex(
                ptr::null(),
                2,
                output.as_mut_ptr(),
                4
            ));
            assert!(!cr_mobile_push_token_hex(
                input.as_ptr(),
                2,
                ptr::null_mut(),
                4
            ));
        }
        assert_eq!(output, [0x55; 4]);
    }
}
