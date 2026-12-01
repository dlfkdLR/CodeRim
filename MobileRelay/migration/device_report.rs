//! Decide what a desktop report commits and whether phones need to be updated.
const CONTENT: u32 = 1;
const DEADLINE: u32 = 2;
const TICK: u32 = 4;

#[unsafe(no_mangle)]
pub extern "C" fn device_report(
    changed: bool,
    received: f64,
    seen: f64,
    previous_window: f64,
    next_window: f64,
    now: f64,
) -> u32 {
    if changed {
        return CONTENT | TICK;
    }
    let mut actions = 0;
    if previous_window != next_window {
        actions |= DEADLINE;
    }
    // A steady heartbeat can revive a quiet computer without writing its snapshot.
    if !received.is_nan() && !seen.is_nan() && now >= received.max(seen) + previous_window {
        actions |= TICK;
    }
    actions
}

// Explicit renames must exceed every live or removed computer's content revision.
// Only the numeric revisions cross from the owner-scoped SQLite query.
const RENAMED_SIBLINGS: usize = 32;
static mut REVISIONS: [f64; RENAMED_SIBLINGS] = [0.0; RENAMED_SIBLINGS];

#[unsafe(no_mangle)]
pub extern "C" fn device_revision_buffer() -> *mut f64 {
    core::ptr::addr_of_mut!(REVISIONS).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn device_rename_revision(floor: f64, own: f64, count: u32) -> f64 {
    if count as usize > RENAMED_SIBLINGS || !floor.is_finite() || !own.is_finite() {
        return f64::NAN;
    }
    let mut revision = 0.0_f64.max(own).max(floor);
    // The standalone synchronous Worker fills this fixed buffer before calling.
    let values = unsafe { &*core::ptr::addr_of!(REVISIONS) };
    for &value in &values[..count as usize] {
        if !value.is_finite() {
            return f64::NAN;
        }
        revision = revision.max(value);
    }
    revision + 1.0
}
