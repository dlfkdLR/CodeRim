//! Decide when a Relay session can be retired and whether the account must
//! retain the removed desktop's content sequence.
const OFFER: u32 = 1;
const SESSION: u32 = 2;
const ORPHAN: u32 = 3;

const KEEP: u32 = 0;
const REMOVE: u32 = 1;
const READ_OWNER: u32 = 2;
const SAVE_FLOOR: u32 = 3;
const PRESERVE_DEVICE: u32 = 4;

#[unsafe(no_mangle)]
pub extern "C" fn retirement_action(
    reason: u32,
    conflict: bool,
    device: bool,
    reported: bool,
    sequence: f64,
    owner_loaded: bool,
    floor: f64,
) -> u32 {
    if conflict {
        match reason {
            OFFER | ORPHAN => return KEEP,
            SESSION => return PRESERVE_DEVICE,
            _ => {}
        }
    }
    if reason == OFFER && (!device || reported) {
        return KEEP;
    }
    if device && sequence > 0.0 {
        if !owner_loaded {
            return READ_OWNER;
        }
        if sequence > floor {
            return SAVE_FLOOR;
        }
    }
    REMOVE
}

// SQLite's UNION visits offers before sessions; keep the first equal value.
#[unsafe(no_mangle)]
pub extern "C" fn next_retirement(pair: f64, session: f64) -> f64 {
    if session < pair { session } else { pair }
}
