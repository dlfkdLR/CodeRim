//! Byte ranges in CodeRim's four-line pairing envelope. Foundation validates the relay URL.
const HEADER: &[u8] = b"CODERIM-PAIR-1\n";
const LIMIT: usize = 512;

#[derive(Default)]
#[repr(C)]
pub struct PairingFields {
    relay_start: u16,
    relay_end: u16,
    id_end: u16,
}

fn token(bytes: &[u8]) -> bool {
    (16..=64).contains(&bytes.len())
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn fields(bytes: &[u8]) -> Option<PairingFields> {
    let body = bytes.strip_prefix(HEADER)?;
    // A CRLF pair is one Swift Character. Only a standalone LF separates fields.
    let mut breaks = body
        .iter()
        .enumerate()
        .filter_map(|(i, &b)| (b == b'\n' && (i == 0 || body[i - 1] != b'\r')).then_some(i));
    let relay_end = breaks.next()?;
    let id_end = breaks.next()?;
    if breaks.next().is_some()
        || relay_end == 0
        || !token(&body[relay_end + 1..id_end])
        || !token(&body[id_end + 1..])
        || core::str::from_utf8(&body[..relay_end]).is_err()
    {
        return None;
    }
    Some(PairingFields {
        relay_start: HEADER.len() as u16,
        relay_end: (HEADER.len() + relay_end) as u16,
        id_end: (HEADER.len() + id_end) as u16,
    })
}

/// # Safety
/// A non-null pointer is readable for `length` bytes. No input pointer is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_pairing_fields(data: *const u8, length: usize) -> PairingFields {
    if data.is_null() || length > LIMIT {
        return PairingFields::default();
    }
    let bytes = unsafe { core::slice::from_raw_parts(data, length) };
    fields(bytes).unwrap_or_default()
}
