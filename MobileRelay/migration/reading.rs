//! The focused computer's due dates are evaluated together at one instant.
//! Inputs contain only times and flags, never provider names or session data.
use core::ptr::addr_of_mut;

#[repr(C)]
struct Times {
    offline_at: f64,
    next_reading_change: f64,
}

static mut TIMES: Times = Times {
    offline_at: 0.0,
    next_reading_change: f64::INFINITY,
};

#[unsafe(no_mangle)]
pub extern "C" fn reading_times() -> *mut f64 {
    addr_of_mut!(TIMES).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn focused_reading(
    has_snapshot: bool,
    tracks_reading: bool,
    received: f64,
    window: f64,
    now: f64,
    updated: f64,
    first_reset: f64,
    second_reset: f64,
    reading_age: f64,
) -> u32 {
    let offline_at = if received == 0.0 {
        now
    } else {
        received + window
    };
    let online = has_snapshot && now < offline_at;
    let resets = [first_reset, second_reset];
    let stale = tracks_reading
        && (updated == 0.0
            || now - updated > reading_age
            || resets.iter().any(|&reset| reset != 0.0 && reset <= now));
    let mut next = f64::INFINITY;
    if tracks_reading && !stale {
        // The published alarm is the first whole second after the age limit.
        // Display uses its original strict comparison even for fractional reports.
        for deadline in [updated + reading_age + 1.0, first_reset, second_reset] {
            // Math.min retains negative zero when both zero signs are present.
            if deadline > now
                && (deadline < next || (deadline == next && deadline.is_sign_negative()))
            {
                next = deadline;
            }
        }
    }
    // SAFETY: this module has no imports, threads or reentrant callbacks. The host
    // copies these two numbers before another invocation and retains no borrowed row.
    unsafe {
        addr_of_mut!(TIMES).write(Times {
            offline_at,
            next_reading_change: next,
        });
    }
    u32::from(online) | (u32::from(stale) << 1)
}
