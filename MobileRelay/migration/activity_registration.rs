//! Incoming ActivityKit registration is a sequence of synchronous reads and
//! ordered side effects. Each nibble names the next operation on the host's
//! existing SQLite/JSON models. The low nibble is applied first.
const RESUME: u32 = 1;
const REGISTER: u32 = 2;
const STOP: u32 = 3;
const ROTATE_STARTER: u32 = 4;
const FORGET_STARTER: u32 = 5;

// Which inputs to validate or fetch before deciding. A zero result is a no-op.
const ACTIVITY_ID: u32 = 1;
const TOKEN: u32 = 2;
const ACTIVITIES: u32 = 4;
const STARTER: u32 = 8;
const OWNER_STARTERS: u32 = 16;
const NO_INPUT: u32 = 32;

#[unsafe(no_mangle)]
pub extern "C" fn registration_inputs(command: u32, push: bool) -> u32 {
    match command {
        RESUME if push => STARTER,
        REGISTER if push => ACTIVITY_ID | TOKEN | ACTIVITIES | STARTER,
        STOP => OWNER_STARTERS,
        ROTATE_STARTER if push => TOKEN | STARTER,
        FORGET_STARTER => NO_INPUT,
        _ => 0,
    }
}

const SAVE_MANUAL: i32 = 1;
const EXTEND_LIVE: i32 = 2;
const END_OTHERS: i32 = 3;
const SAVE_ACTIVE: i32 = 4;
const SAVE_ENDING: i32 = 5;
const CLEAR_MANUAL: i32 = 6;
const SUPPRESS: i32 = 7;
const SAVE_STARTER_TOKEN: i32 = 8;
const DELETE_STARTER: i32 = 9;
const WAKE: i32 = 10;

#[unsafe(no_mangle)]
pub extern "C" fn registration_effects(
    command: u32,
    push: bool,
    has_current: bool,
    current_ending: bool,
    count: u32,
    suppressed: bool,
    manual: bool,
    same_token: bool,
) -> i32 {
    match command {
        RESUME => SAVE_MANUAL | (EXTEND_LIVE << 4),
        REGISTER if current_ending => -409,
        REGISTER if !has_current && count >= 16 => -429,
        REGISTER => {
            let save = if suppressed { SAVE_ENDING } else { SAVE_ACTIVE };
            let finish = if manual {
                CLEAR_MANUAL | (WAKE << 4)
            } else {
                WAKE
            };
            END_OTHERS | (save << 4) | (finish << 8)
        }
        STOP => {
            let end = END_OTHERS | (WAKE << 4);
            if push { SUPPRESS | (end << 4) } else { end }
        }
        ROTATE_STARTER if !same_token => SAVE_STARTER_TOKEN | (WAKE << 4),
        FORGET_STARTER => DELETE_STARTER,
        _ => 0,
    }
}

// The numeric bridge supplies finite values. Math.min keeps the negative
// sign when an existing zero ties a calculated positive zero.
fn earlier(left: f64, right: f64) -> f64 {
    if left < right || (left == right && left.is_sign_negative()) {
        left
    } else {
        right
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn registration_manual_until(now: f64, created: f64, lifetime: f64) -> f64 {
    earlier(now + lifetime - 360.0, created + lifetime - 360.0)
}

#[unsafe(no_mangle)]
pub extern "C" fn registration_start_retry(
    previous: f64,
    now: f64,
    cooldown: f64,
    retry: f64,
) -> f64 {
    earlier(previous, now - cooldown + retry)
}

#[unsafe(no_mangle)]
pub extern "C" fn registration_inherit_manual(starter_until: f64, now: f64) -> bool {
    starter_until > now
}
