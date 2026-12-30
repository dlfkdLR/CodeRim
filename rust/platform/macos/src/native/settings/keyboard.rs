//! The settings document mixes standard editors and transparent row buttons.
//! Keep keyboard navigation in visual order within General, even when macOS
//! skips buttons. At either boundary AppKit resumes its ordinary key loop.
use super::*;
use objc2_app_kit::{NSControl, NSEvent, NSEventModifierFlags, NSEventType};

define_class!(
    // SAFETY: NSWindow is subclassable. Only a handled Tab key is consumed,
    // and all events are delivered on the main thread.
    #[unsafe(super = NSWindow)]
    #[thread_kind = MainThreadOnly]
    #[name = "CodeRimRustSettingsWindow"]
    pub(super) struct SettingsWindow;

    impl SettingsWindow {
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            let mut moved = false;
            let flags=event.modifierFlags();
            if event.r#type()==NSEventType::KeyDown && event.keyCode()==48
                && !flags.intersects(NSEventModifierFlags::Control | NSEventModifierFlags::Command | NSEventModifierFlags::Option)
                && self.attachedSheet().is_none() {
                super::super::active(|shell| {
                    if let Some(settings) = shell.settings.get()
                        && std::ptr::eq(&*settings.window, self as &NSWindow)
                        && let Ok(model) = shell.model.try_borrow() {
                        moved=settings.general_tab(flags.contains(NSEventModifierFlags::Shift), &model.search);
                    }
                });
            }
            if !moved {
                // SAFETY: Forward unhandled events unchanged to NSWindow.
                unsafe { let _:()=msg_send![super(self),sendEvent:event]; }
            }
        }
    }
);

impl Settings {
    pub(super) fn general_tab(&self, backwards: bool, displayed: &str) -> bool {
        self.tab_on_results.set(false);
        if !self
            .search_context
            .get()
            .is_some_and(|(s, can, _)| s == Section::General && can)
            || self.rendering.get()
            || composing(&self.search)
        {
            return false;
        }
        let editing = self.search.currentEditor().is_some();
        // A key event may arrive before an engine response queued by the
        // preceding keystroke. Keep the editor until the correct page exists.
        // Further typing, a new search or closing the editor cancels the move.
        if editing
            && !backwards
            && coderim_presentation::search_query(&self.search.stringValue().to_string())
                != displayed
        {
            self.tab_on_results.set(true);
            return true;
        }
        let Some(page) = self.scroll.documentView() else {
            return false;
        };
        let controls = page
            .subviews()
            .iter()
            .filter_map(|v| v.downcast::<NSControl>().ok())
            .filter(|c| {
                c.isEnabled()
                    && !c.isHiddenOrHasHiddenAncestor()
                    && (c.downcast_ref::<Button>().is_some()
                        || c.action() == Some(sel!(codeRimSetting:)))
            })
            .collect::<Vec<_>>();
        let next = if editing && !backwards {
            controls.first()
        } else if let Some(current) = self
            .window
            .firstResponder()
            .and_then(|v| v.downcast::<NSControl>().ok())
            && let Some(index) = controls.iter().position(|c| *c == current)
        {
            if backwards && index == 0 {
                self.find();
                return self.search.currentEditor().is_some();
            }
            controls.get(if backwards { index - 1 } else { index + 1 })
        } else {
            None
        };
        let Some(target) = next else {
            return false;
        };
        if editing {
            self.end_search();
        }
        if !self.window.makeFirstResponder(Some(target)) {
            return false;
        }
        target.scrollRectToVisible(target.bounds());
        true
    }
}
