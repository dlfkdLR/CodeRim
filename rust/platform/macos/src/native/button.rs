use coderim_presentation::DesktopAction;
use objc2::rc::Retained;
use objc2::{AnyThread, DefinedClass, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSButton, NSCellImagePosition, NSColor, NSControl, NSEvent,
    NSEventModifierFlags, NSImage, NSTrackingArea, NSTrackingAreaOptions, NSWorkspace,
};
use objc2_foundation::{MainThreadMarker, NSRect, NSString};
use objc2_quartz_core::{CALayer, CATransaction};
use std::cell::{Cell, OnceCell};

use super::active;

pub(super) enum Click {
    Send(DesktopAction),
    Notch(super::notch::Area, super::notch::Intent),
}

pub(super) type IntervalKey = (
    u64,
    coderim_presentation::usage::PlotStyle,
    coderim_presentation::usage::Unit,
);
struct Interval {
    plot: objc2::rc::Weak<super::chart::Plot>,
    key: IntervalKey,
}
pub(super) struct ButtonIvars {
    interval: OnceCell<Interval>,
    disclosure: Cell<Option<bool>>,
    action: Click,
    draggable: bool,
    highlight: OnceCell<Retained<CALayer>>,
    focused: Cell<bool>,
    pressed: Cell<bool>,
}

define_class!(
    // SAFETY: NSButton is subclassable. It owns a Rust action by value and
    // AppKit invokes all event handlers synchronously on the main thread.
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[name = "CodeRimRustButton"]
    #[ivars = ButtonIvars]
    pub(super) struct Button;

    impl Button {
        #[unsafe(method(accessibilityPerformPress))]
        fn accessibility_press(&self) -> bool {
            let enabled = self.can_activate();
            if enabled {
                let _sender = self.retain();
                // SAFETY: Route an AX press through the same target/action as
                // keyboard and pointer presses. Transparent buttons lack a cell
                // presentation on which AppKit's default AX action can operate.
                unsafe { self.performClick(None); }
            }
            enabled
        }

        #[unsafe(method(codeRimPress:))]
        fn press(&self, _: &NSControl) {
            if !self.can_activate() {
                return;
            }
            // A synchronous redraw can remove this sender.
            let _sender = self.retain();
            active(|shell| match &self.ivars().action {
                Click::Send(action) => shell.dispatch(action.clone()),
                Click::Notch(area,intent) => shell.notch.activate_button(self,*area,intent,shell),
            });
        }

        #[unsafe(method(mouseEntered:))]
        fn entered(&self,_:&NSEvent){self.hover_fill(true);}
        #[unsafe(method(mouseExited:))]
        fn exited(&self,_:&NSEvent){self.hover_fill(false);}

        #[unsafe(method(becomeFirstResponder))]
        fn focus(&self)->bool {
            // SAFETY: Preserve AppKit's focus choice for this button.
            let accepted:bool=unsafe {msg_send![super(self),becomeFirstResponder]};
            if accepted && (self.card_link() || self.ivars().disclosure.get().is_some()) {
                self.ivars().focused.set(true);
                self.hover_fill(true);
            }
            accepted
        }
        #[unsafe(method(resignFirstResponder))]
        fn blur(&self)->bool {
            // SAFETY: Forward to the matching NSResponder method.
            let accepted:bool=unsafe {msg_send![super(self),resignFirstResponder]};
            if accepted && (self.card_link() || self.ivars().disclosure.get().is_some()) {
                self.ivars().focused.set(false);
                self.hover_fill(false);
            }
            accepted
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if !event.modifierFlags().intersects(NSEventModifierFlags::Command
                    | NSEventModifierFlags::Control | NSEventModifierFlags::Option) {
                if matches!(event.keyCode(),36|76) && self.picker_return(event.isARepeat()) { return; }
                if event.keyCode()==48 && self.account_tab(event.modifierFlags().contains(NSEventModifierFlags::Shift)) { return; }
                if self.disclosure_key(event) {return;}
                if let Some(plot)=self.plot()
                    && matches!(event.keyCode(),123|124)
                    && plot.move_interval(event.keyCode()==124) {
                    return;
                }
                if (self.ivars().interval.get().is_some() || self.ivars().draggable)
                    && matches!(event.keyCode(),36|76|49) {
                    if !event.isARepeat() {self.accessibilityPerformPress();}
                    return;
                }
            }
            // Space moves the provider once. A synchronous reorder may replace
            // this button and give the next row the same keyboard focus.
            if matches!(&self.ivars().action, Click::Send(DesktopAction::Command(key)) if key.starts_with("reorder/"))
                && event.keyCode() == 49
                && !event.modifierFlags().intersects(NSEventModifierFlags::Command
                    | NSEventModifierFlags::Control | NSEventModifierFlags::Option | NSEventModifierFlags::Shift)
            {
                if !event.isARepeat() && self.window().is_some() {
                    self.accessibilityPerformPress();
                }
                return;
            }
            // SAFETY: Pass the unchanged key event to NSButton.
            unsafe { let _: () = msg_send![super(self), keyDown: event]; }
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, event: Option<&NSEvent>) -> bool {
            // SAFETY: Call the same NSView selector with its original argument.
            self.ivars().draggable || unsafe { msg_send![super(self), acceptsFirstMouse: event] }
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor(&self) {
            // Notch controls can have round or clipped targets. Its surface
            // owns the hand cursor for the current pointer and frame.
            if !self.ivars().draggable {
                // SAFETY: Ask the superclass for its normal cursor policy.
                unsafe { let _: ()=msg_send![super(self), resetCursorRects]; }
            }
        }

        #[unsafe(method(mouseDown:))]
        fn down(&self, event: &NSEvent) {
            if let Some(plot)=self.plot() {
                plot.begin_tracking(event);
                return;
            }
            if self.ivars().draggable && event.modifierFlags().contains(NSEventModifierFlags::Option) {
                active(|shell| shell.notch.begin_drag(event));
            } else {
                if self.ivars().draggable {
                    active(|shell| shell.notch.begin_press(event.locationInWindow(),shell));
                    return;
                }
                let _sender=self.retain();
                let tracked=self.ivars().highlight.get().is_some();
                if tracked { self.ivars().pressed.set(true); self.hover_fill(true); }
                // SAFETY: Preserve NSButton's native tracking and cancellation.
                unsafe { let _: () = msg_send![super(self), mouseDown: event]; }
                if tracked {
                    self.ivars().pressed.set(false);
                    self.hover_fill(self.window().is_some_and(|window| {
                        let p=self.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(),None);
                        crate::layout::Bounds::from(self.bounds()).contains(p.x,p.y)
                    }));
                }
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn wheel(&self,event:&NSEvent) {
            if self.ivars().draggable {
                active(|shell| shell.notch.scroll(event, &shell.model.borrow()));
            } else {
                // SAFETY: Forward the original event to the inherited responder.
                unsafe { let _: () = msg_send![super(self), scrollWheel: event]; }
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right(&self,event:&NSEvent) {
            if self.ivars().draggable {
                active(|shell| shell.notch.menu(Some(event),shell));
            } else {
                // SAFETY: Forward the original event to the inherited responder.
                unsafe { let _: () = msg_send![super(self), rightMouseDown: event]; }
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn drag(&self, event: &NSEvent) {
            if let Some(plot)=self.plot() {
                plot.track(event,false);
            } else if self.ivars().draggable {
                active(|shell| shell.notch.drag(event));
            }
        }

        #[unsafe(method(mouseUp:))]
        fn up(&self, event: &NSEvent) {
            if let Some(plot)=self.plot() {
                let _sender=self.retain();
                plot.track(event,true);
            } else if self.ivars().draggable {
                let _sender = self.retain();
                active(|shell| {
                    shell.notch.end_press(event.locationInWindow(),shell);
                    let moved = shell.notch.finish_drag(event, &shell.model.borrow());
                    if let Some(points) = moved {
                        shell.dispatch(DesktopAction::SetMacOffset(points));
                    }
                });
            }
        }
    }
);

impl Button {
    pub(super) fn bind_interval(
        &self,
        plot: &super::chart::Plot,
        chart: &coderim_presentation::usage::Chart,
    ) {
        let _ = self.ivars().interval.set(Interval {
            plot: objc2::rc::Weak::new(plot),
            key: (chart.scope, chart.style, chart.unit),
        });
    }
    pub(super) fn plot(&self) -> Option<Retained<super::chart::Plot>> {
        self.ivars().interval.get()?.plot.load()
    }

    pub(super) fn interval_key(&self) -> Option<IntervalKey> {
        self.ivars().interval.get().map(|i| i.key)
    }

    pub(super) fn notch_area(&self) -> Option<super::notch::Area> {
        match &self.ivars().action {
            Click::Notch(area, _) => Some(*area),
            _ => None,
        }
    }

    pub(super) fn settings_action(&self) -> Option<DesktopAction> {
        match &self.ivars().action {
            Click::Send(action) => Some(action.clone()),
            Click::Notch(..) => None,
        }
    }

    pub(super) fn navigation_action(&self) -> Option<DesktopAction> {
        if let Click::Send(
            action @ (DesktopAction::Command(_)
            | DesktopAction::OpenAccounts(_)
            | DesktopAction::SelectProvider(_)),
        ) = &self.ivars().action
        {
            return Some(action.clone());
        }
        None
    }
    pub(super) fn sends(&self, expected: &DesktopAction) -> bool {
        matches!(&self.ivars().action, Click::Send(action) if action==expected)
    }

    /// The settings document is rebuilt when measurements arrive. Compare
    /// controls by intent.
    pub(super) fn same_control(&self, other: &Button) -> bool {
        if self.interval_key() != other.interval_key() {
            return false;
        }
        match (&self.ivars().action, &other.ivars().action) {
            (Click::Send(DesktopAction::Command(a)), Click::Send(DesktopAction::Command(b))) => {
                // A disclosure flips its action on each press, but keeps the
                // same keyboard and VoiceOver target.
                let group = |key: &str| matches!(key, "expand" | "collapse");
                a == b
                    || matches!((a.split_once('/'), b.split_once('/')),
                    (Some((left, x)), Some((right, y))) if group(left) && group(right) && x == y)
            }
            (Click::Send(a), Click::Send(b)) => a == b,
            _ => false,
        }
    }

    /// A transparent control is ignored by AppKit's default accessibility
    /// inference. It still handles the visible ring, bar or session beneath it.
    pub(super) fn overlay(&self) {
        self.setBordered(false);
        self.setTransparent(true);
        self.accessible_button();
    }

    /// Transparent hit regions have no native hover presentation. Track
    /// only visible settings cards, never the separate notch event surface.
    pub(super) fn track_fill(&self) {
        let options = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::InVisibleRect
            | NSTrackingAreaOptions::ActiveInKeyWindow;
        // SAFETY: the control owns this area and implements both callbacks.
        // InVisibleRect lets AppKit follow resizing and scrolling.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                options,
                Some(self),
                None,
            )
        };
        self.addTrackingArea(&area);
    }

    // AppKit or an accessibility client can retain a control after its
    // document has been replaced. Never dispatch the old page's action.
    fn can_activate(&self) -> bool {
        self.window().is_some() && self.isEnabled() && !self.isHiddenOrHasHiddenAncestor()
    }

    fn card_link(&self) -> bool {
        matches!(self.notch_area(), Some(super::notch::Area::Card(_))) && self.isEnabled()
    }
    pub(super) fn stop_feedback(&self) {
        if let Some(tint) = self.ivars().highlight.get() {
            tint.removeAnimationForKey(objc2_foundation::ns_string!("opacity"));
        }
    }
    pub(super) fn hover_fill(&self, inside: bool) {
        let link = self.card_link();
        let inside = inside || self.ivars().focused.get();
        if (self.ivars().draggable && !link)
            || !self.isTransparent()
            || !self.isEnabled()
            || (!inside && self.ivars().highlight.get().is_none())
        {
            return;
        }
        self.setWantsLayer(true);
        let Some(layer) = self.layer() else {
            return;
        };
        let workspace = NSWorkspace::sharedWorkspace();
        let alpha = if self.ivars().pressed.get() {
            0.24
        } else if link || workspace.accessibilityDisplayShouldIncreaseContrast() {
            0.15
        } else {
            0.075
        };
        let mut reduce = workspace.accessibilityDisplayShouldReduceMotion();
        active(|s| reduce |= s.model.try_borrow().is_ok_and(|m| m.reduce_motion));
        let key = objc2_foundation::ns_string!("opacity");
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let tint = self.ivars().highlight.get_or_init(|| {
            let tint = CALayer::layer();
            tint.setOpacity(0.);
            tint.setCornerRadius(8.);
            layer.addSublayer(&tint);
            tint
        });
        // SAFETY: read a single scalar on our own CALayer's presentation
        // copy. Never retain a presentation instance between hover events.
        let prior =
            unsafe { tint.presentationLayer() }.map_or_else(|| tint.opacity(), |p| p.opacity());
        let next = if inside { 1. } else { 0. };
        tint.setFrame(layer.bounds());
        let tint_color = if link {
            NSColor::whiteColor()
        } else {
            NSColor::labelColor()
        };
        tint.setBackgroundColor(Some(&tint_color.colorWithAlphaComponent(alpha).CGColor()));
        tint.removeAnimationForKey(key);
        tint.setOpacity(next);
        if !reduce && (prior - next).abs() > 0.001 {
            super::settings::animate_layer(
                tint,
                key,
                prior.into(),
                next.into(),
                if link { 0.16 } else { 0.14 },
            );
        }
        CATransaction::commit();
    }

    pub(super) fn disclosure(&self, expanded: bool) {
        // SAFETY: AppKit exports the immutable disclosure role.
        self.setAccessibilityRole(Some(unsafe {
            objc2_app_kit::NSAccessibilityDisclosureTriangleRole
        }));
        self.setAccessibilityExpanded(expanded);
        self.ivars().disclosure.set(Some(expanded));
    }

    fn disclosure_key(&self, event: &NSEvent) -> bool {
        let Some(open) = self.ivars().disclosure.get() else {
            return false;
        };
        if event.modifierFlags().contains(NSEventModifierFlags::Shift) {
            return false;
        }
        let target = match event.keyCode() {
            123 => false, // Left closes, Right opens.
            124 => true,
            36 | 76 | 49 => !open, // Return, keypad Enter, Space.
            _ => return false,
        };
        if target != open && !event.isARepeat() {
            self.accessibilityPerformPress();
        }
        true
    }

    pub(super) fn accessible_button(&self) {
        self.setAccessibilityElement(true);
        // SAFETY: This immutable AppKit role constant is linked for macOS.
        self.setAccessibilityRole(Some(unsafe { objc2_app_kit::NSAccessibilityButtonRole }));
    }

    pub fn new(
        mtm: MainThreadMarker,
        title: &str,
        frame: NSRect,
        action: Click,
        draggable: bool,
    ) -> Retained<Self> {
        let instance = Self::alloc(mtm).set_ivars(ButtonIvars {
            interval: OnceCell::new(),
            disclosure: Cell::new(None),
            action,
            draggable,
            highlight: OnceCell::new(),
            focused: Cell::default(),
            pressed: Cell::default(),
        });
        // SAFETY: NSButton initWithFrame: is the designated view initializer.
        let button: Retained<Self> = unsafe { msg_send![super(instance), initWithFrame: frame] };
        let text = NSString::from_str(title);
        button.setTitle(&text);
        button.setAccessibilityLabel(Some(&text));
        // SAFETY: The weak target is the button itself. It implements
        // codeRimPress: above and the sender is always an NSControl.
        unsafe {
            button.setTarget(Some(&button));
            button.setAction(Some(sel!(codeRimPress:)));
        }
        button
    }

    pub fn icon(&self, symbol: &str, label: &str) {
        let description = NSString::from_str(label);
        if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(symbol),
            Some(&description),
        ) {
            self.setImage(Some(&image));
            self.setImagePosition(NSCellImagePosition::ImageOnly);
        }
        self.setAccessibilityLabel(Some(&description));
        self.setToolTip(Some(&description));
    }
}
