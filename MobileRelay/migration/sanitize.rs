//! Validate the allowlisted fields of a desktop report. The host retains the
//! parsed JSON objects and normalizes user-visible strings with its Unicode tables.
fn timestamp(value: f64) -> bool {
    (0.0..=4_102_444_800.0).contains(&value)
}

fn percent(value: f64) -> bool {
    (0.0..=100.0).contains(&value)
}

fn tokens(value: f64) -> bool {
    (0.0..=9_007_199_254_740_991.0).contains(&value) && value == (value as u64) as f64
}

#[unsafe(no_mangle)]
pub extern "C" fn sanitize_header(version_one: bool, count: i32, generated: f64, now: f64) -> u32 {
    if !version_one || !(0..=100).contains(&count) {
        return 0;
    }
    if timestamp(generated) && (now - generated).abs() <= 120.0 {
        2
    } else {
        1
    }
}

// Zero rejects the record. Set bits identify optional values that survive
// normalization, so the host can retain their original JS number (including -0).
#[unsafe(no_mangle)]
pub extern "C" fn sanitize_provider(
    valid_id: bool,
    known_state: bool,
    windows: i32,
    today: f64,
    updated: f64,
    percent_a: f64,
    reset_a: f64,
    percent_b: f64,
    reset_b: f64,
) -> u32 {
    if !valid_id || !known_state || !(0..=2).contains(&windows) {
        return 0;
    }
    1 | (u32::from(tokens(today)) << 1)
        | (u32::from(timestamp(updated)) << 2)
        | (u32::from(percent(percent_a)) << 3)
        | (u32::from(timestamp(reset_a)) << 4)
        | (u32::from(percent(percent_b)) << 5)
        | (u32::from(timestamp(reset_b)) << 6)
}

#[unsafe(no_mangle)]
pub extern "C" fn sanitize_session(known_provider: bool, known_phase: bool, since: f64) -> u32 {
    if known_provider && known_phase {
        1 | (u32::from(timestamp(since)) << 1)
    } else {
        0
    }
}
