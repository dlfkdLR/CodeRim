//! Lifetimes and role decisions for CodeRim's own paired sessions. The host
//! owns the token, digest, SQLite row and transaction ordering.
const DAY: f64 = 86_400.0;
const MOBILE: u32 = 1;
const DESKTOP: u32 = 2;

#[unsafe(no_mangle)]
pub extern "C" fn session_expires_at(now: f64) -> f64 {
    now + 365.0 * DAY
}

// 0 sign in, 1 wrong role, 2 current, 3 renew, 4 validate pairing before renewal.
// A zero requirement permits any stored role. All other public requests require
// the named role. Check expiry before role and role before considering renewal.
#[unsafe(no_mangle)]
pub extern "C" fn session_access(expires: f64, now: f64, role: u32, required: u32) -> u32 {
    if expires <= now {
        return 0;
    }
    if required != 0 && (required != role || !matches!(required, MOBILE | DESKTOP)) {
        return 1;
    }
    if expires - now < 30.0 * DAY {
        if role == DESKTOP { 4 } else { 3 }
    } else {
        2
    }
}
