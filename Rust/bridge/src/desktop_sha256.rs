//! Operating-system SHA-256 for the Windows desktop collector and its macOS test host.
#[path = "../../platform_sha256.rs"]
mod platform;
pub(super) use platform::sha256;

/// # Safety
/// The input and 32-byte output are borrowed for this call. The spans do not overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_activity_sha256(
    input: *const u8,
    len: usize,
    output: *mut [u8; 32],
) -> i32 {
    if output.is_null() || len > 65536 || (input.is_null() && len != 0) {
        return 0;
    }
    let bytes = if len == 0 {
        &[]
    } else {
        // SAFETY: the caller lends a valid input of this bounded length.
        unsafe { std::slice::from_raw_parts(input, len) }
    };
    let Some(digest) = sha256(bytes) else {
        return 0;
    };
    // SAFETY: the caller supplies a writable digest distinct from the input.
    unsafe {
        output.write(digest);
    }
    1
}
