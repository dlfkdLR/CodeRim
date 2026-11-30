//! Locate a mobile provider group in the catalog sorted by the host's ICU collator.
//! The catalog has at most 100 providers. Three seven-bit fields carry start,
//! length and subgroup width, so this policy needs no shared mutable memory.
#[unsafe(no_mangle)]
pub extern "C" fn catalog_range(count: u32, mut path: u32) -> u32 {
    if count > 100 {
        return u32::MAX;
    }
    let (mut start, mut length) = (0, count);
    while path != 0 && length > 3 {
        let choice = path & 3;
        if choice == 0 {
            return u32::MAX;
        }
        let width = length.div_ceil(3);
        let skip = (choice - 1) * width;
        if skip >= length {
            length = 0;
            break;
        }
        start += skip;
        length = width.min(length - skip);
        path >>= 2;
    }
    let width = if length > 3 { length.div_ceil(3) } else { 0 };
    start | (length << 7) | (width << 14)
}
