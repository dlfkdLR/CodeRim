//! Encode the ordinary iPhone display preferences body from an ordered list of relay IDs.
//! The host delegates other Codable values and nonstandard identifiers to Foundation.
use core::slice;

const PREFIX: &[u8] = b"{\"providerIDs\":[";
const MAX_IDS: usize = 100;
const MAX_ID: usize = 48;

/// # Safety
/// Input and output are disjoint, live for this call, and each contains its stated
/// number of bytes. Zero means the caller must discard the scratch output and use Codable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_preferences_json(
    input: *const u8,
    length: usize,
    count: usize,
    output: *mut u8,
    capacity: usize,
) -> usize {
    if !(1..=MAX_IDS).contains(&count)
        || length > count * (MAX_ID + 1) - 1
        || input.is_null()
        || output.is_null()
    {
        return 0;
    }
    // Commas in the original identifiers would add separators. Count both the
    // fields and their bytes so restored arbitrary text always falls back intact.
    let total = PREFIX.len() + length + count * 2 + 2;
    if total > capacity {
        return 0;
    }
    let ids = unsafe { slice::from_raw_parts(input, length) };
    let out = unsafe { slice::from_raw_parts_mut(output, total) };
    out[..PREFIX.len()].copy_from_slice(PREFIX);
    let mut at = PREFIX.len();
    let mut written = 0;
    for id in ids.split(|&c| c == b',') {
        if written == count
            || id.is_empty()
            || id.len() > MAX_ID
            || !id
                .iter()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        {
            return 0;
        }
        if written > 0 {
            out[at] = b',';
            at += 1;
        }
        out[at] = b'"';
        at += 1;
        out[at..at + id.len()].copy_from_slice(id);
        at += id.len();
        out[at] = b'"';
        at += 1;
        written += 1;
    }
    if written != count {
        return 0;
    }
    out[at..].copy_from_slice(b"]}");
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_order_and_rejects_an_ambiguous_join() {
        let mut scratch = [0xcc; 64];
        let mut encode = |text: &[u8], count, cap| unsafe {
            cr_mobile_preferences_json(text.as_ptr(), text.len(), count, scratch.as_mut_ptr(), cap)
        };
        assert_eq!(encode(b"a,b,c", 2, 64), 0);
        assert_eq!(encode(b"a,,b", 3, 64), 0);
        assert_eq!(encode(b"a-b,0", 2, 9), 0);
        assert_eq!(encode(b"1,b-2,1", 3, 64), 31);
        assert_eq!(&scratch[..31], br#"{"providerIDs":["1","b-2","1"]}"#);
        assert_eq!(scratch[31], 0xcc);
    }
}
