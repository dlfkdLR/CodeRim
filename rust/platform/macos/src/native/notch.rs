//! Native edge panel. Timers, hover state and animation samples belong to
//! this main-thread owner. No display frame or hover requests engine work.
use super::{
    Shell, active, after,
    button::{Button, Click},
    localized,
    menu::can_refresh,
};
use crate::layout::{
    Bounds, CARD_CORNER, CardRect, Display, LABEL, LABEL_GAP, Layout, Shape, TAIL, TAIL_WIDTH, px,
    reading, ring_text, style_color,
};
use block2::RcBlock;
use coderim_presentation::notch::{
    Peek, Wheel,
    motion::{self, Motion},
    opacity,
};
use coderim_presentation::{
    DesktopAction, DesktopState, Edge, Ring, RingGradient, RingSample, RingStyle, Section,
};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DefinedClass, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSBackingStoreType, NSBezierPath, NSColor, NSEvent, NSEventMask,
    NSEventModifierFlags, NSFont, NSFontAttributeName, NSForegroundColorAttributeName,
    NSGraphicsContext, NSLineCapStyle, NSMenu, NSMenuItem, NSPanel, NSScreen, NSStatusWindowLevel,
    NSStringDrawing, NSView, NSWindowAnimationBehavior, NSWindowCollectionBehavior,
    NSWindowStyleMask, NSWorkspace,
};
use objc2_core_graphics::CGContext;
use objc2_foundation::{
    MainThreadMarker, NSArray, NSDictionary, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes,
    NSSize, NSString, ns_string,
};
use objc2_quartz_core::{CADisplayLink, CAFrameRateRange};
use std::cell::{Cell, RefCell};
use std::sync::LazyLock;
use std::time::{Duration, Instant};
mod card;
pub(super) mod checks;
mod geometry;
mod input;
pub(super) use geometry::Area;
use geometry::Hit;
mod menu;
mod paint;
mod press;
mod scene;
mod targets;
mod timer;
pub(super) use paint::Preview;
use scene::{Access, Drawing};
use targets::Hot;
use timer::Deadline;

fn now() -> f64 {
    static ORIGIN: LazyLock<Instant> = LazyLock::new(Instant::now);
    ORIGIN.elapsed().as_secs_f64()
}
impl From<Bounds> for NSRect {
    fn from(bounds: Bounds) -> Self {
        Self::new(
            NSPoint::new(bounds.x, bounds.y),
            NSSize::new(bounds.width, bounds.height),
        )
    }
}

impl From<NSRect> for Bounds {
    fn from(frame: NSRect) -> Self {
        Self::new(
            frame.origin.x,
            frame.origin.y,
            frame.size.width,
            frame.size.height,
        )
    }
}

impl From<&NSScreen> for Display {
    fn from(display: &NSScreen) -> Self {
        let frame = display.frame();
        let left = display.auxiliaryTopLeftArea().size.width;
        let right = display.auxiliaryTopRightArea().size.width;
        let width = frame.size.width - left - right;
        let inset = display.safeAreaInsets().top;
        Self {
            screen: frame.into(),
            area: display.visibleFrame().into(),
            scale: display.backingScaleFactor(),
            camera: (left > 0. && right > 0. && width > 0. && inset > 0.).then_some((width, inset)),
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) enum Intent {
    Handle,
    Ring(String, u64),
    Settings,
    Accounts,
    Pin,
    Page(bool),
    More,
    Family { id: String, reveal_all: bool },
    Send(DesktopAction),
    Read(String),
}

define_class!(
    // SAFETY: NSView and every selector below are main-thread-only. Rust
    // drawing state is retained by the view, independently of its panel.
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="CodeRimRustNotchSurface"]
    #[ivars=RefCell<Option<Drawing>>]
    pub(super) struct Surface;

    impl Surface {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point:NSPoint) -> Option<Retained<NSView>> {
            self.target_at(point)
        }
        #[unsafe(method(resetCursorRects))]
        fn reset_cursors(&self) {
            // Recomputed on each change of the *actual* candidate, never
            // for the unused square corners around a circular button.
            let Some(window) = self.window() else { return; };
            let point = window.convertPointFromScreen(NSEvent::mouseLocation());
            let Some(hit) = self.hitTest(point) else {return;};
            if hit.downcast_ref::<Button>().is_some_and(|b| b.isEnabled()) {
                self.addCursorRect_cursor(self.bounds(), &objc2_app_kit::NSCursor::pointingHandCursor());
            }
        }
        #[unsafe(method(drawRect:))]
        fn draw(&self,dirty:NSRect) {
            if let Some(d)=self.ivars().borrow().as_ref(){d.draw(self.mtm(),dirty.into());}
        }
        #[unsafe(method(codeRimFrame:))]
        fn frame_tick(&self,link:&CADisplayLink) {
            active(|shell|{
                if std::ptr::eq(self,&*shell.notch.surface) {shell.notch.tick(link);}
            });
        }
        #[unsafe(method(codeRimNotchMenu:))]
        fn menu_press(&self,item:&NSMenuItem) {
            active(|shell| shell.notch.menu_press(item,shell));
        }
        #[unsafe(method(mouseEntered:))]
        fn entered(&self,event:&NSEvent) {
            active(|shell| {
                let model=shell.model.borrow();
                shell.notch.inspect(event.locationInWindow(),&model);
            });
        }
        #[unsafe(method(mouseMoved:))]
        fn moved(&self,event:&NSEvent) {
            active(|shell|shell.notch.inspect(event.locationInWindow(),&shell.model.borrow()));
        }
        #[unsafe(method(mouseExited:))]
        fn exited(&self,_:&NSEvent) {
            active(|shell|shell.notch.hover(false,&shell.model.borrow()));
        }
        #[unsafe(method(acceptsFirstMouse:))]
        fn first(&self,_:Option<&NSEvent>)->bool {true}
        #[unsafe(method(mouseDown:))]
        fn down(&self,event:&NSEvent){
            active(|shell| {
                if event.modifierFlags().contains(NSEventModifierFlags::Option) {
                    shell.notch.begin_drag(event);
                } else {
                    shell.notch.begin_press(event.locationInWindow(),shell);
                }
            });
        }
        #[unsafe(method(mouseDragged:))]
        fn drag(&self,event:&NSEvent){active(|shell|shell.notch.drag(event));}
        #[unsafe(method(mouseUp:))]
        fn up(&self,event:&NSEvent){
            active(|shell| {
                shell.notch.end_press(event.locationInWindow(), shell);
                let moved=shell.notch.finish_drag(event,&shell.model.borrow());
                if let Some(value)=moved {shell.dispatch(DesktopAction::SetMacOffset(value));}
            });
        }
        #[unsafe(method(rightMouseDown:))]
        fn context(&self,event:&NSEvent){active(|shell|shell.notch.menu(Some(event),shell));}
        #[unsafe(method(scrollWheel:))]
        fn wheel(&self,event:&NSEvent){active(|shell|shell.notch.scroll(event,&shell.model.borrow()));}
    }
);

impl Surface {
    fn target_at(&self, point: NSPoint) -> Option<Retained<NSView>> {
        // The content view fills the panel. Its local coordinates and
        // the window's coordinates have the same lower-left origin.
        let hit = self.ivars().try_borrow().ok()?.as_ref()?.hit(point);
        if let Some(area) = hit.area {
            for child in self.subviews().iter() {
                if !child.isHidden()
                    && child
                        .downcast_ref::<Button>()
                        .is_some_and(|b| b.notch_area() == Some(area))
                {
                    return Some(child);
                }
            }
        }
        hit.accepts.then(|| self.retain().into_super())
    }
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(None));
        // SAFETY: NSView's designated initializer accepts a valid NSRect.
        let surface: Retained<Self> = unsafe { msg_send![super(this),initWithFrame:NSRect::ZERO] };
        surface.setWantsLayer(true);
        surface.setAccessibilityElement(false);
        surface
    }
}

#[derive(Clone, Copy)]
struct Drag {
    start: NSPoint,
    offset: f64,
    latest: f64,
}

fn settle(motions: &mut [&mut Motion]) {
    for value in motions {
        **value = Motion::at(value.target());
    }
}

pub(super) struct Notch {
    pub panel: Retained<NSPanel>,
    pub surface: Retained<Surface>,
    pub hovering: Cell<bool>,
    pub expansion: Cell<Option<u64>>,
    last_expansion: Cell<Option<u64>>,
    peek: Cell<Option<Peek>>,
    page: Cell<usize>,
    pointer: Cell<Option<NSPoint>>,
    frame_time: Cell<Option<f64>>,
    replay_display: Cell<Option<Display>>,
    hit: Cell<Hit>,
    pressed: RefCell<Option<press::Press>>,
    pub(super) choice: RefCell<Option<String>>,
    assisted: Cell<bool>,
    pinned: Cell<bool>,
    controls: Cell<bool>,
    policy: Cell<Option<bool>>,
    drag_state: Cell<Option<Drag>>,
    wheel: Cell<Wheel>,
    targets: RefCell<Vec<Hot>>,
    popup: RefCell<Option<Retained<NSMenu>>>,
    commands: RefCell<Vec<(Retained<NSMenuItem>, Intent)>>,
    fold_deadline: Cell<Option<Deadline>>,
    clear_deadline: Cell<Option<Deadline>>,
    edge: Cell<Option<(Edge, f64)>>,
    arrival: Cell<Option<f64>>,
    display_link: RefCell<Option<Retained<CADisplayLink>>>,
    monitors: RefCell<Vec<Retained<AnyObject>>>,
    sleeping: Cell<u8>,
    last_click: RefCell<std::collections::HashMap<String, f64>>,
}

impl Notch {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            NSRect::ZERO,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: We own this panel through Retained and do not use a window
        // controller. AppKit must not also release it on close.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setTitle(ns_string!("CodeRim"));
        panel.setFloatingPanel(true);
        panel.setBecomesKeyOnlyIfNeeded(true);
        panel.setHidesOnDeactivate(false);
        panel.setAcceptsMouseMovedEvents(true);
        panel.setOpaque(false);
        panel.setHasShadow(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setLevel(NSStatusWindowLevel);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        let surface = Surface::new(mtm);
        panel.setContentView(Some(&surface));
        panel.setIgnoresMouseEvents(true);
        Self {
            panel,
            surface,
            hovering: Cell::default(),
            expansion: Cell::default(),
            last_expansion: Cell::default(),
            peek: Cell::default(),
            page: Cell::default(),
            pointer: Cell::default(),
            frame_time: Cell::default(),
            replay_display: Cell::default(),
            hit: Cell::default(),
            pressed: RefCell::default(),
            choice: RefCell::default(),
            assisted: Cell::default(),
            pinned: Cell::default(),
            controls: Cell::default(),
            policy: Cell::default(),
            drag_state: Cell::default(),
            wheel: Cell::default(),
            targets: RefCell::default(),
            popup: RefCell::default(),
            commands: RefCell::default(),
            fold_deadline: Cell::default(),
            clear_deadline: Cell::default(),
            edge: Cell::default(),
            arrival: Cell::default(),
            display_link: RefCell::default(),
            monitors: RefCell::default(),
            sleeping: Cell::default(),
            last_click: RefCell::default(),
        }
    }
    fn screen(&self) -> Option<Retained<NSScreen>> {
        let mtm = self.panel.mtm();
        NSScreen::mainScreen(mtm).or_else(|| NSScreen::screens(mtm).firstObject())
    }
    fn display(&self, screen: &NSScreen) -> Display {
        self.replay_display
            .get()
            .unwrap_or_else(|| Display::from(screen))
    }
    pub(super) fn layout(&self) -> Option<Layout> {
        self.surface.ivars().borrow().as_ref().map(|d| d.layout)
    }
    fn reset(&self) {
        self.stop_frames();
        self.close_popup();
        self.hovering.set(false);
        self.assisted.set(false);
        self.pinned.set(false);
        self.controls.set(false);
        self.drag_state.set(None);
        self.page.set(0);
        self.pointer.set(None);
        self.hit.set(Hit::default());
        self.pressed.take();
        self.choice.borrow_mut().take();
        self.peek.set(None);
        self.expansion.set(None);
        self.last_click.borrow_mut().clear();
        self.fold_deadline.set(None);
        self.clear_deadline.set(None);
        self.wheel.set(Wheel::default());
        self.targets.borrow_mut().clear();
        self.surface.setSubviews(&NSArray::new());
        self.surface.ivars().replace(None);
        self.surface.setNeedsDisplay(true);
    }
    pub fn hide(&self) {
        self.panel.orderOut(None);
        self.panel.setIgnoresMouseEvents(true);
        self.unwatch();
        self.edge.set(None);
        self.arrival.set(None);
        self.reset();
        self.panel.setAlphaValue(1.);
    }
    /// Session and screen notifications can arrive independently. A screen
    /// wake while another login is active must not restore this session.
    pub fn sleep(&self, session: bool, suspended: bool) {
        let bit = if session { 2 } else { 1 };
        let flags = self.sleeping.get();
        self.sleeping
            .set(if suspended { flags | bit } else { flags & !bit });
        if suspended {
            self.hide();
        }
    }
    fn suspended(&self) -> bool {
        self.sleeping.get() != 0
    }
    fn held(&self, model: &DesktopState) -> bool {
        !model.hover
            || self.assisted.get()
            || self.pinned.get()
            || self.popup.borrow().is_some()
            || self.peek.get().is_some_and(|p| p.visible(now()))
    }
    pub fn render(&self, model: &DesktopState) {
        if !model.visible || self.suspended() {
            if let Some(s) = model.expand_serial {
                self.last_expansion.set(Some(s));
            }
            return self.hide();
        }
        let Some(screen) = self.screen() else {
            return self.hide();
        };
        self.render_on(model, &screen);
    }
    pub(super) fn follow_display(&self, model: &DesktopState) {
        if !model.visible || self.suspended() || self.drag_state.get().is_some() {
            return;
        }
        let current = self.layout();
        let Some(screen) = self.screen() else {
            return self.hide();
        };
        let display = self.display(&screen);
        if current.is_none_or(|p| {
            p.display != Layout::on_display(display, model, p.open, p.first).display
        }) {
            self.render_on(model, &screen);
        }
        // A stationary pointer can enter a ring as the rail expands beneath
        // it, or cease to be inside after a monitor's usable frame moves.
        if !self.monitors.borrow().is_empty() {
            self.cursor(model);
        }
    }
    pub(super) fn render_on(&self, model: &DesktopState, screen: &NSScreen) {
        let (restricted, keep_choice, page) = {
            let state = self.surface.ivars().borrow();
            let old = state.as_ref();
            let restricted = old.is_some_and(|d| d.changed_scope(model));
            let survives = |id: &str| {
                let (_, scope) = old?.generation.iter().find(|(prior, _)| prior == id)?;
                model
                    .rings
                    .iter()
                    .position(|r| r.id == id && r.card.scope == *scope)
            };
            let choice = self.choice.borrow();
            let keep = restricted
                && old.is_some_and(|d| d.revision == model.task_revision)
                && choice.as_deref().and_then(survives).is_some();
            // On reordering or unrelated removal, anchor the page to the
            // first surviving service, except for an explicit page command.
            let first = self.page.get();
            let page = old
                .filter(|d| first == d.layout.first)
                .and_then(|d| d.cells.iter().find_map(|c| survives(&c.ring.id)))
                .unwrap_or(first);
            (restricted, keep, page)
        };
        if restricted {
            // Drop the left and right sides of every crossfade synchronously.
            let choice = keep_choice.then(|| self.choice.borrow().clone()).flatten();
            let pin = self.pinned.get();
            let inside = self.hovering.get();
            let assisted = keep_choice && self.assisted.get();
            self.panel.orderOut(None);
            self.panel.setIgnoresMouseEvents(true);
            self.edge.set(None);
            self.arrival.set(None);
            self.reset();
            self.choice.replace(choice);
            self.assisted.set(assisted);
            self.pinned.set(pin);
            self.hovering.set(inside);
        }
        self.page.set(page);
        if self.drag_state.get().is_some() {
            // Leave the captured view, readings and offset in place until
            // mouse-up. Accessibility changes still apply to this scene.
            let reduce = model.reduce_motion
                || NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
            let changed = self
                .surface
                .ivars()
                .borrow_mut()
                .as_mut()
                .is_some_and(|d| d.drag_motion(reduce));
            if changed {
                if reduce {
                    for target in self.targets.borrow().iter() {
                        target.button.stop_feedback();
                    }
                }
                self.position_targets();
                self.surface.setNeedsDisplay(true);
                self.start_frames();
            }
            return;
        }
        if self
            .policy
            .replace(Some(model.hover))
            .is_some_and(|old| old != model.hover)
        {
            self.pinned.set(false);
            self.assisted.set(false);
            self.hovering.set(false);
            self.controls.set(false);
            self.choice.borrow_mut().take();
            self.fold_deadline.set(None);
            self.peek.set(None);
            self.expansion.set(None);
        }
        let access = Access::current(model);
        let next_display = self.display(screen);
        let moved = self.layout().is_some_and(|p| {
            p.display != Layout::on_display(next_display, model, p.open, p.first).display
                || (p.edge != model.edge && access.reduce)
        });
        if moved {
            self.cancel_location();
        }
        let t = self.frame_time.get().unwrap_or_else(|| {
            self.surface
                .ivars()
                .borrow()
                .as_ref()
                .map_or_else(now, |d| d.time.max(now()))
        });
        if self.layout().is_some_and(|p| p.edge != model.edge) && !access.reduce {
            if self
                .edge
                .get()
                .is_none_or(|(target, _)| target != model.edge)
            {
                self.edge.set(Some((model.edge, t)));
                self.pressed.take();
                self.pointer.set(None);
                self.hit.set(Hit::default());
                self.clear_deadline.set(None);
                self.fold_deadline.set(None);
                self.arrival.set(None);
                self.panel.setIgnoresMouseEvents(true);
                if let Some(d) = self.surface.ivars().borrow_mut().as_mut() {
                    d.interactive = false;
                }
                self.position_targets();
                self.close_popup();
                self.start_frames();
                // A locked or occluded display may not deliver the next vblank.
                active(|owner| {
                    after(
                        owner.id,
                        Duration::from_secs_f64(2. * motion::EDGE_FADE),
                        move |s| {
                            if s.notch.edge.get().is_some_and(|(_, start)| start == t) {
                                s.notch.land();
                            }
                        },
                    )
                });
            }
            return;
        }
        if self.edge.take().is_some() {
            self.panel.setAlphaValue(1.);
        }
        if access.reduce {
            self.arrival.set(None);
        }
        self.offer(model, t);
        let display = next_display;
        let page = self.page.get();
        let wanted = self.hovering.get() || self.fold_deadline.get().is_some() || self.held(model);
        let mut layout = Layout::on_display(display, model, wanted, page);
        if self.arrival.get().is_some() {
            layout.open = false;
        }
        let chosen = self
            .choice
            .borrow()
            .as_ref()
            .and_then(|id| model.rings.iter().position(|r| &r.id == id));
        if let Some(index) = chosen
            && (index < layout.first || index >= layout.first + layout.count)
        {
            let open = layout.open;
            layout = Layout::on_display(display, model, wanted, index);
            layout.open = open;
        }
        self.page.set(layout.first);
        let selected = chosen.map(|v| v - layout.first);
        if selected.is_none() {
            self.choice.borrow_mut().take();
        }
        let controls = self.controls.get() && layout.open;
        let interactive = self.arrival.get().is_none() && self.popup.borrow().is_none();
        if self.panel.isVisible()
            && self.surface.ivars().borrow().as_ref().is_some_and(|d| {
                d.interactive == interactive
                    && d.unchanged(layout, model, selected, controls, access)
            })
        {
            return;
        }
        let panel_frame: NSRect = layout.frame.into();
        if self.panel.frame() != panel_frame {
            self.panel.setFrame_display(panel_frame, false);
        }
        let partial = {
            let mut slot = self.surface.ivars().borrow_mut();
            let scene = slot.get_or_insert_with(|| Drawing::new(layout, model, t, access));
            scene.interactive = interactive;
            scene.update(layout, model, selected, controls, false, t);
            scene
                .changed_rows
                .take()
                .map(|rows| (scene.strip_rect(), rows))
        };
        self.sync_targets(model);
        if let Some((strip, rows)) = partial {
            self.surface.setNeedsDisplayInRect(strip.into());
            for row in rows {
                self.surface.setNeedsDisplayInRect(row.into());
            }
        } else {
            self.surface.setNeedsDisplay(true);
        }
        if !self.panel.isVisible() {
            self.panel.setAlphaValue(1.);
            if restricted {
                self.panel.display();
            }
            self.panel.orderFrontRegardless();
            self.watch();
        }
        self.start_frames();
    }

    fn offer(&self, model: &DesktopState, t: f64) {
        let Some(serial) = model.expand_serial else {
            self.expansion.set(None);
            if self.peek.take().is_some() {
                self.pressed.take();
                self.fold_deadline.set(None);
                self.clear_deadline.set(None);
                if !self.hovering.get() && !self.assisted.get() {
                    self.forget_card();
                }
            }
            return;
        };
        if self.last_expansion.get().is_some_and(|old| old >= serial) {
            return;
        }
        self.fold_deadline.set(None);
        self.pressed.take();
        self.last_expansion.set(Some(serial));
        self.expansion.set(Some(serial));
        self.peek.set(Some(Peek { serial, start: t }));
        active(|owner| {
            after(owner.id, Duration::from_secs_f64(Peek::SHOW), move |s| {
                if s.notch.expansion.get() != Some(serial) {
                    return;
                }
                s.notch.expansion.set(None);
                if !s.notch.hovering.get() && !s.notch.assisted.get() {
                    s.notch.choice.borrow_mut().take();
                }
                s.reposition();
            })
        });
    }
    fn cancel_location(&self) {
        self.assisted.set(false);
        self.forget_card();
        self.close_popup();
        self.pointer.set(None);
        self.hit.set(Hit::default());
        self.controls.set(false);
        self.hovering.set(false);
        self.fold_deadline.set(None);
        self.panel.setIgnoresMouseEvents(true);
    }

    fn land(&self) {
        if self.edge.take().is_none() {
            return;
        }
        let pin = self.pinned.get();
        let t = now();
        let peek = self.peek.get().filter(|p| p.focus(t).is_some());
        let expansion = peek.filter(|p| p.visible(t)).map(|p| p.serial);
        self.reset();
        self.pinned.set(pin);
        self.peek.set(peek);
        self.expansion.set(expansion);
        let stamp = now();
        self.arrival.set(Some(stamp));
        self.panel.setAlphaValue(1.);
        active(|shell| {
            shell.reposition();
            after(
                shell.id,
                Duration::from_secs_f64(motion::ARRIVAL),
                move |s| {
                    if s.notch.arrival.get() == Some(stamp) {
                        s.notch.arrival.set(None);
                        s.reposition();
                        if !s.smoke {
                            s.notch.cursor(&s.model.borrow());
                        }
                    }
                },
            );
        });
    }
    pub(super) fn animating(&self) -> bool {
        self.edge.get().is_some()
            || self
                .surface
                .ivars()
                .borrow()
                .as_ref()
                .is_some_and(Drawing::frames)
    }
    fn frame_rate(&self, link: &CADisplayLink) {
        let only_gradient = self.edge.get().is_none()
            && self
                .surface
                .ivars()
                .borrow()
                .as_ref()
                .is_some_and(|d| !d.transitions() && !d.activity());
        let preferred = if only_gradient {
            CAFrameRateRange {
                minimum: 30.,
                maximum: 30.,
                preferred: 30.,
            }
        } else {
            CAFrameRateRange {
                minimum: 0.,
                maximum: 0.,
                preferred: 0.,
            }
        };
        if link.preferredFrameRateRange() != preferred {
            link.setPreferredFrameRateRange(preferred);
        }
    }
    fn start_frames(&self) {
        if !self.animating() {
            self.stop_frames();
            return;
        }
        if let Some(link) = self.display_link.borrow().as_ref() {
            self.frame_rate(link);
            return;
        }
        if !self.panel.isVisible() {
            return;
        }
        // SAFETY: NSView supplies the link for this panel's active screen.
        // The callback takes a single CADisplayLink and stays on the main
        // run loop. stop_frames invalidates the link before its owner dies.
        unsafe {
            let link = self
                .surface
                .displayLinkWithTarget_selector(&self.surface, sel!(codeRimFrame:));
            self.frame_rate(&link);
            link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes);
            self.display_link.replace(Some(link));
        }
    }
    fn stop_frames(&self) {
        if let Some(link) = self.display_link.take() {
            link.invalidate();
        }
    }
    fn tick(&self, link: &CADisplayLink) {
        if self.display_link.borrow().as_deref() != Some(link) {
            return;
        }
        self.present_frame(now());
    }
    // Frame sampling is separate from display-link delivery so the native
    // lifecycle checks can inspect the same drawing at deterministic times.
    pub(in crate::native) fn present_frame(&self, t: f64) {
        if let Some((_, start)) = self.edge.get() {
            let alpha = (1. - (t - start) / motion::EDGE_FADE).clamp(0., 1.);
            self.panel.setAlphaValue(alpha);
            if alpha <= 0. {
                self.land();
            }
            return;
        }
        let mut dirty = Vec::new();
        let update_positions;
        {
            let mut state = self.surface.ivars().borrow_mut();
            let Some(d) = state.as_mut() else {
                return self.stop_frames();
            };
            let p = d.layout;
            let old = d.time;
            update_positions = d.transitions();
            if update_positions {
                dirty.push(d.strip_rect());
            } else if d.activity() || motion::gradient_phase(old) != motion::gradient_phase(t) {
                for (i, c) in d.cells.iter().enumerate() {
                    if c.ring.activity != coderim_presentation::RingActivity::Idle || d.animate {
                        dirty.push(p.slot(i));
                    }
                }
            }
            if let Some(card) = &d.card {
                if card.moving(old) {
                    let before = card.frame(p, old).bridge;
                    let after = card.frame(p, t).bridge;
                    dirty.push(before.union(after).inset(-2., -2.));
                } else if !d.access.reduce {
                    dirty.extend(card.spinners(p, t));
                }
            }
            d.advance(t);
        }
        if update_positions {
            self.position_targets();
            if !self.monitors.borrow().is_empty() {
                active(|owner| {
                    if std::ptr::eq(&owner.notch, self) {
                        self.inspect_frame(&owner.model.borrow());
                    }
                });
            }
        }
        for rect in dirty {
            self.surface.setNeedsDisplayInRect(rect.into());
        }
        if !self.animating() {
            self.stop_frames();
        } else if update_positions && let Some(link) = self.display_link.borrow().as_deref() {
            self.frame_rate(link);
        }
    }
}

impl Drop for Notch {
    fn drop(&mut self) {
        self.stop_frames();
        self.unwatch();
    }
}
