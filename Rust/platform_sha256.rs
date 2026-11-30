//! SHA-256 supplied by the desktop operating system.
#[cfg(target_os = "windows")]
pub fn sha256(input: &[u8]) -> Option<[u8; 32]> {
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
pub fn sha256(input: &[u8]) -> Option<[u8; 32]> {
    #[link(name = "System")]
    unsafe extern "C" {
        fn CC_SHA256(data: *const u8, length: u32, digest: *mut u8) -> *mut u8;
    }
    let length = u32::try_from(input.len()).ok()?;
    let mut digest = [0; 32];
    // SAFETY: CommonCrypto synchronously reads the bytes and writes the 32-byte digest.
    let result = unsafe { CC_SHA256(input.as_ptr(), length, digest.as_mut_ptr()) };
    (!result.is_null()).then_some(digest)
}
