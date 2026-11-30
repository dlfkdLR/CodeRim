//! The v2 identity is serialized data shared with pre-migration databases.
use crate::codex_event_identity::Event;
use std::{ffi::c_void, slice};

unsafe extern "C" {
    fn CCHmac(
        algorithm: u32,
        key: *const c_void,
        key_length: usize,
        data: *const c_void,
        data_length: usize,
        output: *mut c_void,
    );
}

#[repr(C)]
pub struct DigestText {
    pub(crate) ascii: [u8; 64],
    pub(crate) valid: u8,
}

fn hex(bytes: &[u8; 32]) -> DigestText {
    let ascii = crate::digest_text::lowercase_sha256(bytes);
    DigestText { ascii, valid: 1 }
}

const INVALID: DigestText = DigestText {
    ascii: [0; 64],
    valid: 0,
};

/// # Safety
/// A non-null pointer with length 32 must remain readable for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_digest_hex(digest: *const u8, length: usize) -> DigestText {
    if length != 32 || digest.is_null() {
        return INVALID;
    }
    // SAFETY: [u8; 32] has byte alignment; length and lifetime satisfy the caller contract.
    hex(unsafe { &*digest.cast::<[u8; 32]>() })
}

const PROJECT_DOMAIN: &[u8] = b"CodexMeter.project.v1|";
const PROJECT_PATH_LIMIT: usize = 4096;

/// # Safety
/// Nonempty input buffers must remain readable until return. Neither buffer is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_usage_project_identity(
    path: *const u8,
    path_length: usize,
    key: *const u8,
    key_length: usize,
) -> DigestText {
    // CodeRim creates a 32-byte project key. Swift retains its original formatter for
    // unusually large keys and paths produced by expanding relative user input.
    if path_length > PROJECT_PATH_LIMIT
        || key_length > PROJECT_PATH_LIMIT
        || (path_length != 0 && path.is_null())
        || (key_length != 0 && key.is_null())
    {
        return INVALID;
    }
    let mut material = [0u8; PROJECT_DOMAIN.len() + PROJECT_PATH_LIMIT];
    material[..PROJECT_DOMAIN.len()].copy_from_slice(PROJECT_DOMAIN);
    let length = PROJECT_DOMAIN.len() + path_length;
    if path_length != 0 {
        // SAFETY: the host lends these checked bytes for the duration of the call.
        material[PROJECT_DOMAIN.len()..length]
            .copy_from_slice(unsafe { slice::from_raw_parts(path, path_length) });
    }
    const HMAC_SHA256: u32 = 2; // CommonCrypto kCCHmacAlgSHA256.
    let mut digest = [0u8; 32];
    // SAFETY: all inputs and the complete output storage are live for this synchronous call.
    unsafe {
        CCHmac(
            HMAC_SHA256,
            key.cast(),
            key_length,
            material.as_ptr().cast(),
            length,
            digest.as_mut_ptr().cast(),
        );
    }
    hex(&digest)
}

// The importer admits message and session IDs of at most 128 bytes. A filename
// supplies a possible agent ID. Unusually long inputs use the original host formatter.
const CLAUDE_MATERIAL_LIMIT: usize = 512;

unsafe fn identity_bytes<'a>(ptr: *const u8, length: usize) -> Option<&'a [u8]> {
    if length == 0 {
        return Some(&[]);
    }
    if length > CLAUDE_MATERIAL_LIMIT || ptr.is_null() {
        return None;
    }
    Some(unsafe { slice::from_raw_parts(ptr, length) })
}

fn claude_digest(prefix: &[u8], id: &[u8], agent: Option<&[u8]>) -> DigestText {
    let end = prefix.len() + id.len();
    let length = end + agent.map_or(0, |suffix| 1 + suffix.len());
    if length > CLAUDE_MATERIAL_LIMIT {
        return INVALID;
    }
    let mut material = [0; CLAUDE_MATERIAL_LIMIT];
    material[..prefix.len()].copy_from_slice(prefix);
    material[prefix.len()..end].copy_from_slice(id);
    if let Some(agent) = agent {
        material[end] = b'|';
        material[end + 1..length].copy_from_slice(agent);
    }
    sha256_hex(&material[..length]).map_or(INVALID, |ascii| DigestText { ascii, valid: 1 })
}

/// # Safety
/// A nonempty ID must remain readable for the call. The lowercase digest is returned by value.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_message_identity(id: *const u8, length: usize) -> DigestText {
    let Some(id) = (unsafe { identity_bytes(id, length) }) else {
        return INVALID;
    };
    claude_digest(b"claude-message|", id, None)
}

#[repr(C)]
pub struct ClaudeLineage {
    session: DigestText,
    parent: DigestText,
}

/// # Safety
/// Both nonempty buffers must remain readable until return. has_agent distinguishes absent and empty values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_lineage_identity(
    id: *const u8,
    length: usize,
    agent: *const u8,
    agent_length: usize,
    has_agent: bool,
) -> ClaudeLineage {
    let (Some(id), Some(agent)) = (unsafe { identity_bytes(id, length) }, unsafe {
        identity_bytes(agent, agent_length)
    }) else {
        return ClaudeLineage {
            session: INVALID,
            parent: INVALID,
        };
    };
    let parent = claude_digest(b"claude-session|", id, None);
    if !has_agent {
        return ClaudeLineage {
            session: parent,
            parent: INVALID,
        };
    }
    let session = claude_digest(b"claude-agent|", id, Some(agent));
    ClaudeLineage { session, parent }
}

/// # Safety
/// The input must provide `length` readable bytes for the call, or may be null when empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_codex_event_identity(
    session: *const u8,
    length: usize,
    event: Event,
) -> DigestText {
    if length > 4096 || (length != 0 && session.is_null()) {
        return INVALID;
    }
    let mut material = Vec::with_capacity(length + 240);
    let session = if length == 0 {
        &[][..]
    } else {
        // SAFETY: the host lends these checked bytes until return.
        unsafe { slice::from_raw_parts(session, length) }
    };
    if crate::codex_event_identity::encode(&mut material, session, event).is_err() {
        return INVALID;
    }
    sha256_hex(&material).map_or(INVALID, |ascii| DigestText { ascii, valid: 1 })
}

pub(super) fn sha256_digest(bytes: &[u8]) -> Option<[u8; 32]> {
    crate::desktop_sha256::sha256(bytes)
}

pub(super) fn sha256_hex(bytes: &[u8]) -> Option<[u8; 64]> {
    sha256_digest(bytes).map(|digest| hex(&digest).ascii)
}
