//! An object's opaque keys stay in JS. Its private Wasm instance owns the counters,
//! expiry schedule and compaction. The other relay policies use their own shared instance.
const MAX_WINDOWS: usize = 10_000;
const NEW: u32 = u32::MAX;
const ALLOWED: u32 = 0;
const DENIED: u32 = 1;
const BUSY: u32 = 2;

#[derive(Clone, Copy)]
#[repr(C)]
struct Window {
    count: f64,
    until: f64,
}

struct Windows {
    len: usize,
    earliest: f64,
}

impl Windows {
    const fn new() -> Self {
        Self {
            len: 0,
            earliest: f64::INFINITY,
        }
    }

    fn assign(&mut self, records: &mut [Window], slot: u32, count: f64, until: f64) {
        let index = if slot == NEW {
            let index = self.len;
            self.len += 1;
            index
        } else {
            slot as usize
        };
        records[index] = Window { count, until };
        self.earliest = self.earliest.min(until);
    }

    fn admit(
        &mut self,
        records: &mut [Window],
        slot: u32,
        now: f64,
        maximum: f64,
        period: f64,
    ) -> u32 {
        if slot == NEW || now >= records[slot as usize].until {
            self.assign(records, slot, 1.0, now + period);
        } else {
            let window = &mut records[slot as usize];
            window.count += 1.0;
            if window.count > maximum {
                return DENIED;
            }
        }
        if self.len <= MAX_WINDOWS {
            return ALLOWED;
        }
        let old_len = self.len;
        if self.earliest <= now {
            self.earliest = f64::INFINITY;
            for index in (0..old_len).rev() {
                let until = records[index].until;
                if until <= now {
                    self.len -= 1;
                    records[index] = records[self.len];
                    // Reuse each vacated slot to return one swap to the host, in reverse index
                    // order. A synchronous caller consumes these before the next admission.
                    records[self.len].count = index as f64;
                } else {
                    self.earliest = self.earliest.min(until);
                }
            }
        }
        let status = if self.len > MAX_WINDOWS {
            BUSY
        } else {
            ALLOWED
        };
        ((old_len - self.len) as u32 * 4) | status
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::*;
    use core::{arch::wasm32, mem, ptr, slice};

    unsafe extern "C" {
        static __heap_base: u8;
    }
    static mut WINDOWS: Windows = Windows::new();

    #[unsafe(no_mangle)]
    pub extern "C" fn admission_base() -> *const u8 {
        ptr::addr_of!(__heap_base)
    }

    fn with_records<T>(slot: u32, f: impl FnOnce(&mut Windows, &mut [Window]) -> T) -> T {
        // This no-allocator module reserves its linear memory above the linker's heap base
        // exclusively for this table. No imports/callbacks, threads or live borrows across calls.
        let windows = unsafe { &mut *ptr::addr_of_mut!(WINDOWS) };
        assert!(slot == NEW || (slot as usize) < windows.len);
        let count = windows.len + usize::from(slot == NEW);
        let base = admission_base() as usize;
        if slot == NEW {
            let bytes = count.checked_mul(mem::size_of::<Window>()).unwrap();
            assert!(bytes <= isize::MAX as usize);
            let pages = base.checked_add(bytes).unwrap().div_ceil(65536);
            let allocated = wasm32::memory_size::<0>();
            if pages > allocated {
                assert!(wasm32::memory_grow::<0>(pages - allocated) != usize::MAX);
            }
        }
        // The linker aligns __heap_base to 16 bytes. The pages above are zero-initialized,
        // and every bit pattern is valid for Window's two f64 fields.
        let records = unsafe { slice::from_raw_parts_mut(base as *mut Window, count) };
        f(windows, records)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn assign_window(slot: u32, count: f64, until: f64) {
        with_records(slot, |w, records| w.assign(records, slot, count, until));
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn admit(slot: u32, now: f64, maximum: f64, period: f64) -> u32 {
        with_records(slot, |w, records| {
            w.admit(records, slot, now, maximum, period)
        })
    }
}

// Unlike the live counter, a durable rejection leaves its SQLite row untouched.
#[unsafe(no_mangle)]
pub extern "C" fn durable_window(
    present: bool,
    now: f64,
    until: f64,
    count: f64,
    maximum: f64,
) -> u32 {
    if present && now < until {
        if count >= maximum { DENIED } else { ALLOWED }
    } else {
        2
    }
}
