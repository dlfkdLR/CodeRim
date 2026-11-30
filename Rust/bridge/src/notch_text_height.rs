//! Reuse exact AppKit line heights for short status and quota messages.
use std::{slice, sync::Mutex};

const MAX_BYTES: usize = 1024;
const SLOTS: usize = 16;

struct LineHeights {
    generation: u64,
    next: usize,
    rows: Vec<(Vec<u8>, f64)>,
}

static HEIGHTS: Mutex<LineHeights> = Mutex::new(LineHeights {
    generation: 1,
    next: 0,
    rows: Vec::new(),
});

impl LineHeights {
    fn get(&self, text: &[u8]) -> f64 {
        self.rows
            .iter()
            .find(|(key, _)| key == text)
            .map_or(0.0, |(_, h)| *h)
    }

    fn store(&mut self, text: &[u8], generation: u64, height: f64) {
        if self.generation != generation
            || !height.is_finite()
            || height <= 0.0
            || self.get(text) != 0.0
        {
            return;
        }
        if self.rows.len() < SLOTS {
            self.rows.push((text.to_vec(), height));
        } else {
            let (key, h) = &mut self.rows[self.next];
            key.clear();
            key.extend_from_slice(text);
            *h = height;
            self.next = (self.next + 1) % SLOTS;
        }
    }
}

/// # Safety
/// For supported lengths the caller supplies that many readable bytes and a
/// writable generation number. No input is retained by reference.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_notch_text_height(
    text: *const u8,
    len: usize,
    generation: *mut u64,
) -> f64 {
    if text.is_null() || generation.is_null() || !(1..=MAX_BYTES).contains(&len) {
        return 0.0;
    }
    let heights = HEIGHTS.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { generation.write(heights.generation) };
    heights.get(unsafe { slice::from_raw_parts(text, len) })
}

/// # Safety
/// For supported lengths the caller supplies the same readable text as its
/// preceding lookup. AppKit measures outside the lock and can reenter safely.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_notch_store_text_height(
    text: *const u8,
    len: usize,
    generation: u64,
    height: f64,
) {
    if text.is_null() || !(1..=MAX_BYTES).contains(&len) {
        return;
    }
    HEIGHTS.lock().unwrap_or_else(|e| e.into_inner()).store(
        unsafe { slice::from_raw_parts(text, len) },
        generation,
        height,
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_notch_clear_text_heights() {
    let mut heights = HEIGHTS.lock().unwrap_or_else(|e| e.into_inner());
    heights.rows.clear();
    heights.next = 0;
    heights.generation = heights.generation.wrapping_add(1);
}
