//! The first occurrence of an ID establishes its slot. The last occurrence
//! supplies the displayed label. Only numeric ordinals and lengths cross Wasm.
use core::ptr::addr_of_mut;

const DEVICES: usize = 16;
const CAPACITY: usize = 1600;
const ROW_BITS: usize = 11;

#[repr(C)]
struct Union {
    lengths: [u16; DEVICES],
    ids: [u16; CAPACITY],
    winners: [u16; CAPACITY],
}

static mut BUFFER: Union = Union {
    lengths: [0; DEVICES],
    ids: [0; CAPACITY],
    winners: [0; CAPACITY],
};

impl Union {
    fn collect(&mut self, devices: usize) -> Option<usize> {
        let mut offset = 0;
        let mut unique = 0;
        for (device, &length) in self.lengths.get(..devices)?.iter().enumerate() {
            let end = offset + usize::from(length);
            for (row, &id) in self.ids.get(offset..end)?.iter().enumerate() {
                let id = usize::from(id);
                if id > unique {
                    return None;
                }
                if id == unique {
                    unique += 1;
                }
                self.winners[id] = ((device << ROW_BITS) | row) as u16;
            }
            offset = end;
        }
        Some(unique)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn provider_union_buffer() -> *mut u16 {
    addr_of_mut!(BUFFER).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn provider_union(devices: usize) -> i32 {
    // The single-threaded Worker populates this buffer immediately before its
    // synchronous call, with no host callback or nested access while borrowed.
    unsafe { &mut *addr_of_mut!(BUFFER) }
        .collect(devices)
        .map_or(-1, |n| n as i32)
}
