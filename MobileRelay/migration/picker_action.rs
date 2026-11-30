//! Decisions for a tap in the iPhone service picker. The host retains the
//! strings, ordered histories and current view, and applies the decision only
//! after this synchronous call succeeds.
const TOGGLE: i32 = 0;
const PAGE: i32 = 1;
const ALL: i32 = 2;
const BACK: i32 = 3;
const GROUP: i32 = 4;
const PIN: i32 = 5;

// JS applies these edits to its original strings and arrays. Bits 4 and up
// hold the page for transitions that reset or advance the legacy pager.
const OPEN_QUICK: i32 = 0;
const CLOSE_QUICK: i32 = 1;
const LEGACY_PAGE: i32 = 2;
const CATALOG_ROOT: i32 = 3;
const CATALOG_PARENT: i32 = 4;
const QUICK_PARENT: i32 = 5;
const CHILD_GROUP: i32 = 6;
const ADD_PIN: i32 = 7;
const REMOVE_PIN: i32 = 8;

#[unsafe(no_mangle)]
pub extern "C" fn picker_action(
    action: i32,
    access: i32,
    position: i32,
    count: i32,
    direction: i32,
) -> i32 {
    match action {
        TOGGLE => {
            let page = position.saturating_sub(1).max(0) / 3;
            page * 16 + if access == 0 { OPEN_QUICK } else { CLOSE_QUICK }
        }
        PAGE if access != 0 => (position + direction).max(0).min(count - 1) * 16 + LEGACY_PAGE,
        _ if access < 2 => -1, // picker_closed
        ALL => CATALOG_ROOT,
        BACK if position == 0 => QUICK_PARENT,
        BACK => CATALOG_PARENT,
        GROUP if position != 0 => CHILD_GROUP,
        GROUP => -2, // group_unavailable
        PIN if position == 0 => -3, // provider_unavailable
        PIN if position == 2 => REMOVE_PIN,
        PIN if count < 3 => ADD_PIN,
        PIN => -4, // pin_limit
        _ => -1,
    }
}
