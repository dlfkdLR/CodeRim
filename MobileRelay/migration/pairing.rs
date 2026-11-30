// Only state and the host's verification result cross this boundary.
#[unsafe(no_mangle)]
pub extern "C" fn pairing_offer(
    command: u32,
    verified: u32,
    expires: f64,
    now: f64,
    owned: u32,
) -> u32 {
    if verified == 0 || expires <= now {
        return 0;
    }
    match (command, owned != 0) {
        (2, true) => 5,     // Already claimed.
        (2, false) => 4,    // Check the owner's live device slots.
        (0 | 1, true) => 3, // Re-deliver the same grant until acknowledged.
        (0, false) => 1,    // Wait for an approval.
        (1, false) => 2,    // Timed out pending.
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pairing_grant(
    verified: u32,
    sealed: u32,
    has_plain: u32,
    same_plain: u32,
) -> u32 {
    if verified == 0 || (sealed != 0 && has_plain != 0 && same_plain == 0) {
        return 0;
    }
    match (sealed != 0, has_plain != 0) {
        (false, _) => 2,    // Seal the existing grant.
        (true, true) => 3,  // Remove the redundant legacy field.
        (true, false) => 1, // Deliver without a write.
    }
}

// Each possible conflict is one active SQL row whose original payload still
// needs inspection. Stop once even all remaining rows cannot change the answer.
#[unsafe(no_mangle)]
pub extern "C" fn pairing_slots(usable: f64, possible: f64, limit: f64) -> u32 {
    if usable < limit {
        0
    } else if usable - possible >= limit {
        1
    } else {
        2
    }
}
