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

const MAX_PROVIDERS: usize = 100;
const NAME_BYTES: usize = 64;

#[repr(C)]
struct Names {
    keys: [[u8; NAME_BYTES]; MAX_PROVIDERS],
    lengths: [u8; MAX_PROVIDERS],
    order: [u8; MAX_PROVIDERS],
}

static mut NAMES: Names = Names {
    keys: [[0; NAME_BYTES]; MAX_PROVIDERS],
    lengths: [0; MAX_PROVIDERS],
    order: [0; MAX_PROVIDERS],
};

#[unsafe(no_mangle)]
pub extern "C" fn catalog_names_buffer() -> *mut u8 {
    core::ptr::addr_of_mut!(NAMES).cast()
}

fn digits(bytes: &[u8]) -> (&[u8], &[u8]) {
    let length = bytes.iter().take_while(|c| c.is_ascii_digit()).count();
    let (number, tail) = bytes.split_at(length);
    let zeros = number.iter().take_while(|&&c| c == b'0').count();
    (&number[zeros..], tail)
}

fn name_order(mut a: &[u8], mut b: &[u8]) -> core::cmp::Ordering {
    use core::cmp::Ordering::Equal;
    while let (Some((&x, left)), Some((&y, right))) = (a.split_first(), b.split_first()) {
        let order;
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let (first, tail_a) = digits(a);
            let (second, tail_b) = digits(b);
            order = first
                .len()
                .cmp(&second.len())
                .then_with(|| first.cmp(second));
            (a, b) = (tail_a, tail_b);
        } else {
            order = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
            (a, b) = (left, right);
        }
        if order != Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

/// Supply a candidate order for short alphanumeric names. The host certifies
/// adjacent options with its real collator and applies ID and stable-order ties.
#[unsafe(no_mangle)]
pub extern "C" fn catalog_names_order(count: usize) -> u32 {
    if count > MAX_PROVIDERS {
        return 0;
    }
    // Each synchronous invocation exclusively owns the module's scratch buffer.
    let names = unsafe { &mut *core::ptr::addr_of_mut!(NAMES) };
    for (i, length) in names.lengths[..count].iter().enumerate() {
        if *length == 0 || usize::from(*length) > NAME_BYTES {
            return 0;
        }
        names.order[i] = i as u8;
    }
    let key = |i: u8| &names.keys[usize::from(i)][..usize::from(names.lengths[usize::from(i)])];
    // A bounded Shell sort avoids pulling the general-purpose sort machinery
    // into the small Worker module. Input ordinal breaks otherwise equal ties.
    for gap in [57, 23, 10, 4, 1] {
        for i in gap..count {
            let item = names.order[i];
            let mut dest = i;
            while dest >= gap {
                let prior = names.order[dest - gap];
                if !name_order(key(item), key(prior))
                    .then(item.cmp(&prior))
                    .is_lt()
                {
                    break;
                }
                names.order[dest] = prior;
                dest -= gap;
            }
            names.order[dest] = item;
        }
    }
    1
}
