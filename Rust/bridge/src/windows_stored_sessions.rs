//! Exact binary keys for the uppercase SHA-256 identifiers stored by Windows importers.
//! A differently spelled or malformed identifier keeps its original .NET ordinal semantics.

fn key(bytes: &[u8]) -> Option<[u8; 32]> {
    // Compute all independent pairs together so the optimizer can vectorize
    // validation as well as packing. Rejected bytes never leave this function.
    let mut result = [0; 32];
    let mut valid = true;
    let nibble = |ch: u8| (ch & 15).wrapping_add((ch >> 6) * 9);
    let is_hex = |ch: u8| ch.is_ascii_digit() | (b'A'..=b'F').contains(&ch);
    for (dst, &[high, low]) in result.iter_mut().zip(bytes.as_chunks::<2>().0) {
        valid &= is_hex(high) & is_hex(low);
        *dst = (nibble(high) << 4) | nibble(low);
    }
    valid.then_some(result)
}

/// Returns one for an uppercase 64-character SHA-256 key. The stored UTF-8 key
/// and the UTF-16 link already returned by the SQLite reader share the same bytes.
/// # Safety
/// For supported lengths, input is readable for length bytes and output is writable
/// for 32. They may overlap. No pointers survive this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_stored_session_key(
    input: *const u8,
    length: usize,
    output: *mut [u8; 32],
) -> i32 {
    if !matches!(length, 64 | 128) || input.is_null() || output.is_null() {
        return 0;
    }
    // SAFETY: checked length and a caller-owned input for this call.
    let source = unsafe { std::slice::from_raw_parts(input, length) };
    let mut ascii = [0; 64];
    let source = if length == 128 {
        let mut fits = true;
        for (ch, &pair) in ascii.iter_mut().zip(source.as_chunks::<2>().0) {
            let unit = u16::from_ne_bytes(pair);
            fits &= unit <= 127;
            *ch = unit as u8;
        }
        if !fits {
            return 0;
        }
        &ascii[..]
    } else {
        source
    };
    let Some(result) = key(source) else {
        return 0;
    };
    // SAFETY: a full local copy exists before writing the caller's result.
    unsafe { output.write(result) };
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_spelling_and_width_are_required() {
        let digits = b"0123456789ABCDEF".repeat(4);
        let wide: Vec<u8> = digits
            .iter()
            .flat_map(|&ch| u16::from(ch).to_ne_bytes())
            .collect();
        let mut result = [0; 32];
        for valid in [&digits, &wide] {
            assert_eq!(
                unsafe { cr_windows_stored_session_key(valid.as_ptr(), valid.len(), &mut result) },
                1
            );
            assert_eq!(
                result,
                [1, 35, 69, 103, 137, 171, 205, 239].repeat(4).as_slice()
            );
        }
        for i in 0..64 {
            for invalid in [0, b':', b'a', b'G', 0xff] {
                let mut bad = digits.clone();
                bad[i] = invalid;
                let saved = result;
                assert_eq!(
                    unsafe { cr_windows_stored_session_key(bad.as_ptr(), bad.len(), &mut result) },
                    0
                );
                assert_eq!(saved, result);
            }
        }
    }
}
