//! C ABI for older Windows migration hosts that read tray commands and submit UI events.
//! Current WinForms hosts own their menu descriptors and lifecycle state.
use std::ffi::{CStr, c_char};
use std::ptr;

const CTRL: u32 = 0x20000;
const FIXED: u32 = 0;
const NOTCH_VISIBILITY: u32 = 1;
const UPDATE_AVAILABILITY: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrayCommand {
    // Nullable pointers to the first UTF-8 byte of static NUL-terminated labels.
    title: *const c_char,
    display: *const c_char,
    id: u32,
    shortcut: u32,
    state_binding: u32,
}

const fn command(
    id: u32,
    title: &'static CStr,
    shortcut: u32,
    display: Option<&'static CStr>,
    binding: u32,
) -> TrayCommand {
    TrayCommand {
        id,
        title: title.as_ptr(),
        shortcut,
        display: match display {
            Some(text) => text.as_ptr(),
            None => ptr::null(),
        },
        state_binding: binding,
    }
}

// The private table contains only nulls and pointers to immutable static C strings.
struct Menu([TrayCommand; 7]);
unsafe impl Sync for Menu {}

// Command IDs and VK values also identify the host callbacks and Windows shortcuts.
static MENU: Menu = Menu([
    command(1, c"Token Usage…", CTRL | 0x55, None, FIXED),
    command(0, c"", 0, None, FIXED),
    command(2, c"Show Notch", 0, None, NOTCH_VISIBILITY),
    command(3, c"Settings…", CTRL | 0xbc, Some(c"Ctrl+,"), FIXED),
    command(4, c"Check for Updates…", 0, None, UPDATE_AVAILABILITY),
    command(0, c"", 0, None, FIXED),
    command(5, c"Quit CodeRim", CTRL | 0x51, None, FIXED),
]);

/// Both the descriptor array and all label bytes are immutable for the lifetime of the bridge.
#[unsafe(no_mangle)]
pub extern "C" fn cr_windows_tray_commands(count: Option<&mut usize>) -> *const TrayCommand {
    if let Some(count) = count {
        *count = MENU.0.len();
    }
    MENU.0.as_ptr()
}

/// Existing hosts use a null title sentinel after the last command.
#[unsafe(no_mangle)]
pub extern "C" fn cr_windows_tray_command(index: u32) -> TrayCommand {
    MENU.0.get(index as usize).copied().unwrap_or(TrayCommand {
        title: ptr::null(),
        display: ptr::null(),
        id: 0,
        shortcut: 0,
        state_binding: FIXED,
    })
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TrayState {
    icon_size: i32,
    argb: i32,
    disposed: i32,
}

const POPUP_CLOSED: u32 = 0;
const POPUP_VISIBLE: u32 = 1;
const APPEARANCE: u32 = 2;
const DISPOSE: u32 = 3;

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrayEffect {
    None,
    Show,
    Close,
    ReplaceIcon,
    Dispose,
}

/// The host supplies a single mutable state value owned by its UI thread.
#[unsafe(no_mangle)]
pub extern "C" fn cr_windows_tray_advance(
    state: &mut TrayState,
    request: u32,
    icon_size: i32,
    argb: i32,
) -> TrayEffect {
    if state.disposed != 0 {
        return TrayEffect::None;
    }
    match request {
        POPUP_CLOSED => TrayEffect::Show,
        POPUP_VISIBLE => TrayEffect::Close,
        APPEARANCE => {
            let size = icon_size.clamp(16, 256);
            if state.icon_size == size && state.argb == argb {
                return TrayEffect::None;
            }
            state.icon_size = size;
            state.argb = argb;
            TrayEffect::ReplaceIcon
        }
        DISPOSE => {
            state.disposed = 1;
            TrayEffect::Dispose
        }
        _ => TrayEffect::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_shortcuts_use_windows_order() {
        assert_eq!(MENU.0.map(|e| e.id), [1, 0, 2, 3, 4, 0, 5]);
        assert_eq!(unsafe { CStr::from_ptr(MENU.0[3].display) }, c"Ctrl+,");
        assert_eq!(MENU.0[6].shortcut, CTRL | 0x51);
        assert!(cr_windows_tray_command(7).title.is_null());
    }

    #[test]
    fn repeated_notifications_keep_the_handle_until_the_rendered_inputs_change() {
        let mut state = TrayState::default();
        for (request, size, color, effect) in [
            (0, 0, 0, 1),
            (1, 0, 0, 2),
            (2, 0, -1, 3),
            (2, 16, -1, 0),
            (2, 16, -2, 3),
            (2, 400, -2, 3),
            (2, 256, -2, 0),
            (3, 0, 0, 4),
            (2, 16, 0, 0),
            (1, 0, 0, 0),
            (0, 0, 0, 0),
            (3, 0, 0, 0),
        ] {
            assert_eq!(
                cr_windows_tray_advance(&mut state, request, size, color) as u32,
                effect
            );
        }
    }
}
