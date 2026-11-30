//! Notification-area menu and lifecycle policy. WinForms owns the native
//! controls, shell registration, keyboard routing and accessible objects.
use std::ffi::{CStr, c_char};
use std::ptr;

const CTRL: u32 = 0x20000;
const FIXED: u32 = 0;
const NOTCH_VISIBILITY: u32 = 1;
const UPDATE_AVAILABILITY: u32 = 2;

// Command IDs and VK values also identify the host callbacks and Windows shortcuts.
const MENU: [(u32, &CStr, u32, Option<&CStr>, u32); 7] = [
    (1, c"Token Usage…", CTRL | 0x55, None, FIXED),
    (0, c"", 0, None, FIXED),
    (2, c"Show Notch", 0, None, NOTCH_VISIBILITY),
    (3, c"Settings…", CTRL | 0xbc, Some(c"Ctrl+,"), FIXED),
    (4, c"Check for Updates…", 0, None, UPDATE_AVAILABILITY),
    (0, c"", 0, None, FIXED),
    (5, c"Quit CodeRim", CTRL | 0x51, None, FIXED),
];

#[repr(C)]
pub struct TrayCommand {
    title: *const c_char,
    display: *const c_char,
    id: u32,
    shortcut: u32,
    state_binding: u32,
}

/// Text pointers refer to static immutable UTF-8 for the lifetime of the bridge.
/// A null title terminates the menu; separators have an empty, non-null title.
#[unsafe(no_mangle)]
pub extern "C" fn cr_windows_tray_command(index: u32) -> TrayCommand {
    match MENU.get(index as usize) {
        Some(&(id, title, shortcut, display, state_binding)) => TrayCommand {
            id,
            shortcut,
            state_binding,
            title: title.as_ptr(),
            display: display.map_or(ptr::null(), CStr::as_ptr),
        },
        None => TrayCommand {
            id: 0,
            shortcut: 0,
            state_binding: FIXED,
            title: ptr::null(),
            display: ptr::null(),
        },
    }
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
        assert_eq!(MENU.map(|e| e.0), [1, 0, 2, 3, 4, 0, 5]);
        assert_eq!(MENU[3].3, Some(c"Ctrl+,"));
        assert_eq!(MENU[6].2, CTRL | 0x51);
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
