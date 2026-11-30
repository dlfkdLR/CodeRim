//! Operating-system SHA-256 for the Windows desktop collector and its macOS test host.
#[cfg(target_os = "windows")]
pub(super) fn sha256(input: &[u8]) -> Option<[u8; 32]> {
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
    let length = u32::try_from(input.len()).ok()?;
    let mut digest = [0; 32];
    // SAFETY: the short input and the fixed SHA256 output are valid for this synchronous call.
    let status = unsafe {
        BCryptHash(
            SHA256_ALGORITHM,
            std::ptr::null(),
            0,
            input.as_ptr(),
            length,
            digest.as_mut_ptr(),
            32,
        )
    };
    (status >= 0).then_some(digest)
}

#[cfg(target_os = "macos")]
pub(super) use crate::storage_identity::sha256_digest as sha256;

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
