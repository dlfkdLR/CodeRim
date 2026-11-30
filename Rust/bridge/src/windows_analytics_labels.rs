//! Derive the ordered opaque dashboard keys for a stored thread identifier.
use std::slice;

#[cfg(target_os = "windows")]
fn sha256(input: &[u8]) -> Option<[u8; 32]> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptHash(
            algorithm: usize,
            secret: *const u8,
            secret_length: u32,
            input: *const u8,
            length: u32,
            output: *mut u8,
            output_length: u32,
        ) -> i32;
    }
    // BCRYPT_SHA256_ALG_HANDLE from the Windows SDK. This fixed pseudo-handle
    // needs no open/close and selects the same platform algorithm as .NET SHA256.
    const SHA256_ALGORITHM: usize = 0x41;
    let mut digest = [0; 32];
    // SAFETY: the short input and the fixed SHA256 output are valid for this synchronous call.
    let status = unsafe {
        BCryptHash(
            SHA256_ALGORITHM,
            std::ptr::null(),
            0,
            input.as_ptr(),
            input.len() as u32,
            digest.as_mut_ptr(),
            32,
        )
    };
    (status >= 0).then_some(digest)
}

#[cfg(target_os = "macos")]
use crate::storage_identity::sha256_digest as sha256;

/// # Safety
/// The caller lends `length` UTF-16 units, a 4096-bit requested-prefix set and three
/// writable SHA256 digests for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_analytics_label_keys(
    id: *const u16,
    length: usize,
    prefixes: *const [u64; 64],
    output: *mut [u8; 32],
) -> i32 {
    if id.is_null() || prefixes.is_null() || output.is_null() || !(1..=37).contains(&length) {
        return -1;
    }
    // SAFETY: the caller lends this initialized UTF-16 span for the call.
    let utf16 = unsafe { slice::from_raw_parts(id, length) };
    // SAFETY: this fixed-size table remains initialized throughout the call.
    let prefixes = unsafe { &*prefixes };
    let mut original = [0; 37];
    for (byte, &unit) in original.iter_mut().zip(utf16) {
        if unit > 127 {
            return -1;
        }
        *byte = unit as u8;
    }
    let mut lower = original;
    let mut upper = original;
    lower[..length].make_ascii_lowercase();
    upper[..length].make_ascii_uppercase();
    let mut digests = [[0; 32]; 3];
    let mut count = 0;
    for (i, variant) in [&original, &lower, &upper].into_iter().enumerate() {
        if (i > 0 && variant == &original) || (i == 2 && variant == &lower) {
            continue;
        }
        let Some(digest) = sha256(&variant[..length]) else {
            return -1;
        };
        let prefix = (usize::from(digest[0]) << 4) | usize::from(digest[1] >> 4);
        if prefixes[prefix / 64] & (1 << (prefix % 64)) != 0 {
            digests[count] = digest;
            count += 1;
        }
    }
    // SAFETY: output has three slots and never aliases the local digest array.
    unsafe { std::ptr::copy_nonoverlapping(digests.as_ptr(), output, count) };
    count as i32
}
