//! Construct the real AppKit status menu. Swift owns the status item and action
//! target; AppKit owns native key handling, accessibility and tracking.
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSMenu, NSMenuItem};
use objc2_foundation::{NSString, ns_string};

type ReadState = unsafe extern "C" fn(&AnyObject) -> bool;

/// # Safety
/// The main-actor caller accepts a +1 NSMenu and transfers it to ARC.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_status_menu_create() -> *mut NSMenu {
    // SAFETY: the Swift call site is main-actor isolated.
    let main = unsafe { MainThreadMarker::new_unchecked() };
    Retained::into_raw(NSMenu::new(main))
}

/// # Safety
/// menu and target are live AppKit objects on the main thread. Each selector
/// is implemented by its target (or the responder chain for Quit). The state
/// callbacks are synchronous and the controller outlives its weak menu targets.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_status_menu_update(
    menu: &NSMenu,
    target: &AnyObject,
    usage: Sel,
    toggle: Sel,
    settings: Sel,
    updates: Sel,
    quit: Sel,
    notch_visible: ReadState,
    updates_available: ReadState,
) {
    let main = menu.mtm();
    menu.setAutoenablesItems(false);
    menu.removeAllItems();
    let item = |title: &NSString, action, key: &NSString, receiver| {
        // SAFETY: Swift supplies typechecked selectors for the corresponding
        // target. A nil target leaves Quit on AppKit's responder chain.
        unsafe {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(main),
                title,
                Some(action),
                key,
            );
            item.setTarget(receiver);
            item
        }
    };
    menu.addItem(&item(
        ns_string!("Token Usage…"),
        usage,
        ns_string!("u"),
        Some(target),
    ));
    menu.addItem(&NSMenuItem::separatorItem(main));
    let notch = item(
        ns_string!("Show Notch"),
        toggle,
        ns_string!(""),
        Some(target),
    );
    notch.setState(isize::from(unsafe { notch_visible(target) }));
    menu.addItem(&notch);
    menu.addItem(&item(
        ns_string!("Settings…"),
        settings,
        ns_string!(","),
        Some(target),
    ));
    let updater = item(
        ns_string!("Check for Updates…"),
        updates,
        ns_string!(""),
        Some(target),
    );
    updater.setEnabled(unsafe { updates_available(target) });
    menu.addItem(&updater);
    menu.addItem(&NSMenuItem::separatorItem(main));
    menu.addItem(&item(
        ns_string!("Quit CodeRim"),
        quit,
        ns_string!("q"),
        None,
    ));
}
