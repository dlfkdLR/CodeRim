//! The Swift caller supplies canonical String equality and appends the chosen name.
//! Labels and session titles never cross the language boundary.
use core::ffi::c_void;

const EMPTY: u8 = 0;
const ASLEEP: u8 = 1;
const WAITING: u8 = 2;
const WORKING: u8 = 3;
const QUIET: u8 = 4;

type Resolve = extern "C" fn(*mut c_void, usize, u8) -> bool;
const REPEAT: u8 = 0;
const CATALOG: u8 = 1;
const FOCUS: u8 = 2;
const ID: u8 = 3;

#[repr(C)]
pub struct Presentation {
    headline: u8,
    usage: bool,
    tokens: bool,
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_mobile_dashboard_projection(
    devices: usize,
    online: usize,
    working: i64,
    waiting: i64,
    windows: bool,
    token_count: bool,
    readable_tokens: bool,
    session_count: usize,
    context: *mut c_void,
    resolve: Option<Resolve>,
) -> Presentation {
    let headline = if devices == 0 {
        EMPTY
    } else if online == 0 {
        ASLEEP
    } else if waiting > 0 {
        WAITING
    } else if working > 0 {
        WORKING
    } else {
        QUIET
    };
    if devices > 0
        && let Some(resolve) = resolve
    {
        for row in 0..session_count {
            if (row != 0 && resolve(context, row, REPEAT))
                || resolve(context, row, CATALOG)
                || resolve(context, row, FOCUS)
            {
                continue;
            }
            resolve(context, row, ID);
        }
    }
    Presentation {
        headline,
        usage: windows || token_count,
        tokens: token_count && readable_tokens,
    }
}
