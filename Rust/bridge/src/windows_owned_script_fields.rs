//! Settings from the pinned scripts used by official Windows connectors.
//! Each projection is tied to the complete bundled source. A changed script
//! returns no match and the caller reads its current definition with Jint.
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{ptr, sync::LazyLock};

#[derive(Deserialize)]
struct Definition<'a> {
    sha256: &'a str,
    #[serde(borrow)]
    settings: &'a RawValue,
}

fn settings(digest: &[u8]) -> Option<&'static [u8]> {
    static DEFINITIONS: LazyLock<Vec<Definition<'static>>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("windows_owned_script_fields.json")).unwrap_or_default()
    });
    let entry = DEFINITIONS
        .iter()
        .find(|entry| entry.sha256.as_bytes() == digest)?;
    Some(entry.settings.get().as_bytes())
}

/// # Safety
/// The caller lends 32 bytes of SHA-256 and a writable
/// length. A successful result borrows immutable data for the library lifetime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_owned_script_fields(
    digest: *const u8,
    count: usize,
    length: *mut usize,
) -> *const u8 {
    if length.is_null() {
        return ptr::null();
    }
    unsafe { *length = 0 };
    if digest.is_null() || count != 32 {
        return ptr::null();
    }
    let digest = unsafe { &*digest.cast::<[u8; 32]>() };
    let Some(bytes) = settings(&crate::digest_text::lowercase_sha256(digest)) else {
        return ptr::null();
    };
    unsafe { *length = bytes.len() };
    bytes.as_ptr()
}
