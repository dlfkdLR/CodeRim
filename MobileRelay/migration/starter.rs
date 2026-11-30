//! Decide whether a registered phone needs a new Live Activity or a later alarm.
//! Ownership and expiration are checked by the caller before this policy runs.
const SKIP: u32 = 0;
const READ_STATE: u32 = 1;
const CLEAR_SUPPRESSION: u32 = 2;
const WAIT: u32 = 3;
const START: u32 = 4;

#[unsafe(no_mangle)]
pub extern "C" fn starter_plan(
    suppressed: bool,
    registered: bool,
    live: bool,
    state: u32,
    now: f64,
    earliest: f64,
) -> u32 {
    // A suppressed phone still needs a connected, idle snapshot to release Stop.
    if !suppressed && (!registered || live) {
        return SKIP;
    }
    match state {
        0 => READ_STATE,
        2 if suppressed => CLEAR_SUPPRESSION,
        3 if !suppressed && now < earliest => WAIT,
        3 if !suppressed => START,
        _ => SKIP,
    }
}

/// A completion applies only to the registration and attempt that sent it.
/// The host has already finished a successful or removed registration.
#[unsafe(no_mangle)]
pub extern "C" fn starter_result(
    status: u32,
    refused: bool,
    same_token: bool,
    same_attempt: bool,
) -> u32 {
    if !same_token {
        1 // Schedule the replacement.
    } else if status == 410 || (status == 400 && refused) {
        2 // Conditionally delete the refused registration.
    } else if same_attempt {
        3 // Rearm this attempt.
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn starter_time(
    action: u32,
    now: f64,
    started: f64,
    cooldown: f64,
    retry: f64,
) -> f64 {
    match action {
        0 => now - cooldown + retry,
        1 => now + retry,
        _ => {
            let earliest = now + 1.0;
            let replacement = started + cooldown;
            if earliest.is_nan() || replacement.is_nan() {
                f64::NAN
            } else {
                earliest.max(replacement)
            }
        }
    }
}
