/// Decode a BOM-selected or inferred wide representation. Each reader chooses
/// when to reserve memory for the UTF-8 result.
pub(super) fn decode(
    bytes: &[u8],
    width: usize,
    little: bool,
    make_buffer: impl FnOnce(usize) -> String,
) -> Option<Vec<u8>> {
    if !matches!(width, 2 | 4) || !bytes.len().is_multiple_of(width) {
        return None;
    }
    let mut text = make_buffer(bytes.len() / width);
    if width == 2 {
        let units = bytes.as_chunks::<2>().0.iter().map(|&pair| {
            if little {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            }
        });
        for scalar in char::decode_utf16(units) {
            text.push(scalar.ok()?);
        }
    } else {
        for &word in bytes.as_chunks::<4>().0 {
            let scalar = if little {
                u32::from_le_bytes(word)
            } else {
                u32::from_be_bytes(word)
            };
            text.push(char::from_u32(scalar)?);
        }
    }
    Some(text.into_bytes())
}
