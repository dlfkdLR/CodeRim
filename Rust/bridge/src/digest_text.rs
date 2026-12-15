//! Lowercase hexadecimal used by desktop identifiers and the mobile relay wire format.
pub(crate) fn lowercase_pair(byte: u8) -> [u8; 2] {
    const ALPHABET: &[u8; 16] = b"0123456789abcdef";
    [
        ALPHABET[usize::from(byte >> 4)],
        ALPHABET[usize::from(byte & 15)],
    ]
}

pub(crate) fn lowercase_sha256(bytes: &[u8; 32]) -> [u8; 64] {
    let mut ascii = [0; 64];
    for (&byte, pair) in bytes.iter().zip(ascii.as_chunks_mut::<2>().0) {
        *pair = lowercase_pair(byte);
    }
    ascii
}
