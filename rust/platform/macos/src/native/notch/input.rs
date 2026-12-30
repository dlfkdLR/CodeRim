use super::*;
use std::ptr::NonNull;

fn pointer_navigation(
    previous: Option<NSPoint>,
    current: NSPoint,
    was_inside: bool,
    inside: bool,
) -> bool {
    (inside || was_inside) && previous.is_some_and(|p| p != current)
}

#[test]
fn stationary_pointer_and_unrelated_motion_do_not_end_accessibility_navigation() {
    let p = NSPoint::new(10., 20.);
    let q = NSPoint::new(10., 21.);
    for was_inside in [true, false] {
        for inside in [true, false] {
            assert!(!pointer_navigation(None, p, was_inside, inside));
            assert!(!pointer_navigation(Some(p), p, was_inside, inside));
            assert_eq!(
                pointer_navigation(Some(p), q, was_inside, inside),
                was_inside || inside
            );
        }
    }
}

impl Notch {
    pub(super) fn watch(&self) {
        if !self.monitors.borrow().is_empty() {
            return;
        }
        active(|shell| {
            if shell.smoke || !std::ptr::eq(&shell.notch, self) {
                return;
            }
            let owner = shell.id;
            let moved = move || {
                active(|s| {
                    if s.id == owner {
                        s.notch.cursor(&s.model.borrow());
                    }
                })
            };
            // Only pointer crossings are observed, never keys or text. The
            // panel ignores mouse events over every transparent margin.
            let global = RcBlock::new(move |_: NonNull<NSEvent>| moved());
            let local = RcBlock::new(move |event: NonNull<NSEvent>| {
                moved();
                event.as_ptr()
            });
            let mask = NSEventMask::MouseMoved | NSEventMask::LeftMouseDragged;
            let mut monitors = self.monitors.borrow_mut();
            monitors.extend(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
                mask, &global,
            ));
            // SAFETY: The local handler returns the original NSEvent pointer.
            monitors.extend(unsafe {
                NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local)
            });
        });
    }
    pub(super) fn unwatch(&self) {
        for token in self.monitors.take() {
            // SAFETY: Every token was returned by an NSEvent monitor above
            // and is removed exactly once on its installing main thread.
            unsafe {
                NSEvent::removeMonitor(&token);
            }
        }
    }
    pub(super) fn cursor(&self, model: &DesktopState) {
        if self.drag_state.get().is_some()
            || self.popup.borrow().is_some()
            || self.edge.get().is_some()
            || !model.notch_visible()
            || !self.panel.isVisible()
        {
            return;
        }
        let point = self.panel.convertPointFromScreen(NSEvent::mouseLocation());
        self.inspect(point, model);
    }
    // VoiceOver and keyboard navigation have no corresponding pointer enter.
    // A display poll must keep pass-through current without dismissing the
    // selection, even if the pointer rests on another service.
    pub(super) fn assist(&self, on: bool) {
        if on {
            self.clear_deadline.set(None);
            self.fold_deadline.set(None);
        }
        if self.assisted.replace(on) != on {
            self.position_targets();
        }
    }
    fn leave_card(&self) {
        if self.assisted.get()
            || self.choice.borrow().is_none()
            || self.clear_deadline.get().is_some()
        {
            return;
        }
        let limit = Deadline::new(now(), motion::CARD_GRACE);
        self.clear_deadline.set(Some(limit));
        active(|owner| {
            after(
                owner.id,
                Duration::from_secs_f64(motion::CARD_GRACE),
                move |s| {
                    if limit.fire(&s.notch.clear_deadline, now()) {
                        s.notch.choice.borrow_mut().take();
                        s.reposition();
                    }
                },
            )
        });
    }
    pub fn hover(&self, inside: bool, model: &DesktopState) {
        if self.drag_state.get().is_some() || !model.notch_visible() {
            return;
        }
        let changed = self.hovering.replace(inside) != inside;
        if inside {
            self.fold_deadline.set(None);
            if changed && self.layout().is_some_and(|p| !p.open) {
                self.render(model);
            }
        } else {
            self.leave_card();
            if self.held(model)
                || self.fold_deadline.get().is_some()
                || self.layout().is_none_or(|p| !p.open)
            {
                return;
            }
            let limit = Deadline::new(now(), motion::FOLD_GRACE);
            self.fold_deadline.set(Some(limit));
            active(|owner| {
                after(
                    owner.id,
                    Duration::from_secs_f64(motion::FOLD_GRACE),
                    move |s| {
                        if limit.fire(&s.notch.fold_deadline, now())
                            && !s.notch.hovering.get()
                            && !s.notch.held(&s.model.borrow())
                        {
                            s.notch.choice.borrow_mut().take();
                            s.reposition();
                        }
                    },
                )
            });
        }
    }
    /// Re-evaluate a stationary pointer only if the sampled candidate has
    /// changed. Never call back into input from drawRect or layout.
    pub(in crate::native) fn inspect_frame(&self, model: &DesktopState) {
        let Some(point) = self.pointer.get() else {
            return;
        };
        let candidate = self.surface.ivars().borrow().as_ref().map(|d| d.hit(point));
        if candidate.is_some_and(|hit| hit != self.hit.get()) {
            self.frame_time
                .set(self.surface.ivars().borrow().as_ref().map(|d| d.time));
            self.inspect(point, model);
            self.frame_time.set(None);
        }
    }

    pub(in crate::native) fn inspect(&self, point: NSPoint, model: &DesktopState) {
        if !self.available(model) || self.popup.borrow().is_some() {
            return;
        }
        let previous_point = self.pointer.replace(Some(point));
        let Some(mut hit) = self.surface.ivars().borrow().as_ref().map(|d| d.hit(point)) else {
            return;
        };
        if self.assisted.get()
            && pointer_navigation(previous_point, point, self.hit.get().inside, hit.inside)
        {
            self.assist(false);
        }
        let opening = hit.inside && self.layout().is_some_and(|p| !p.open);
        self.hover(hit.inside, model);
        // Reduced motion can reveal the entire stack synchronously. In
        // that case there will be no display-link tick to sample it again.
        if opening
            && let Some(d) = self.surface.ivars().borrow().as_ref()
            && d.access.reduce
        {
            hit = d.hit(point);
        }
        let previous = self.hit.replace(hit);
        if self.panel.ignoresMouseEvents() == hit.accepts {
            self.panel.setIgnoresMouseEvents(!hit.accepts);
        }
        if previous.area != hit.area {
            for target in self.targets.borrow().iter().filter(|h| {
                matches!(h.area, Area::Card(_))
                    && (Some(h.area) == hit.area || Some(h.area) == previous.area)
            }) {
                target.button.hover_fill(Some(target.area) == hit.area);
            }
        }
        if previous != hit && !self.monitors.borrow().is_empty() {
            self.panel.invalidateCursorRectsForView(&self.surface);
        }
        let mut redraw = self.controls.replace(hit.controls) != hit.controls;
        let account = hit.area == Some(Area::Account);
        if let Some(d) = self.surface.ivars().borrow_mut().as_mut()
            && d.account_hover != account
        {
            d.account_hover = account;
            d.account_dirty = true;
            redraw = true;
        }
        if !self.assisted.get()
            && let Some(Area::Ring(i)) = hit.area
            && let Some(r) = self
                .layout()
                .and_then(|p| model.notch_rings().nth(i + p.first))
        {
            self.clear_deadline.set(None);
            if self.choice.borrow().as_ref() != Some(&r.id) {
                self.choice.replace(Some(r.id.clone()));
                redraw = true;
            }
        } else if hit.card {
            self.clear_deadline.set(None);
        } else {
            self.leave_card();
        }
        if redraw {
            self.render(model);
        }
    }
    fn focus(&self, t: f64, model: &DesktopState) -> Option<DesktopAction> {
        let action = self
            .peek
            .take()
            .filter(|p| Some(p.serial) == model.expand_serial)
            .and_then(|p| p.focus(t))?;
        self.expansion.set(None);
        self.assist(false);
        self.choice.borrow_mut().take();
        self.hovering.set(false);
        self.fold_deadline.set(None);
        self.clear_deadline.set(None);
        Some(action)
    }
    pub(super) fn activate(&self, intent: &Intent, shell: &Shell) {
        self.activate_at(intent, shell, now());
    }
    pub(super) fn activate_at(&self, intent: &Intent, shell: &Shell, t: f64) {
        // The floating panel can receive a click while another window has
        // a sheet. Recheck on release, before consuming a peek or refresh.
        if !self.panel.isVisible() || self.edge.get().is_some() || !shell.can_navigate() {
            return;
        }
        if matches!(intent, Intent::Accounts) {
            self.menu(None, shell);
            return;
        }
        let action = {
            let model = shell.model.borrow();
            if !model.notch_visible() {
                return;
            }
            match intent {
                Intent::Settings => Some(DesktopAction::OpenSection(Section::Notch)),
                Intent::Accounts | Intent::Read(_) => None,
                Intent::Send(action) => Some(action.clone()),
                Intent::Page(forward) => {
                    self.page_by(*forward, &model);
                    None
                }
                Intent::Pin => {
                    if model.hover {
                        self.pinned.set(!self.pinned.get());
                        self.render(&model);
                        self.hover(self.hovering.get(), &model);
                    }
                    None
                }
                Intent::More | Intent::Family { .. } => {
                    self.disclose(intent, &model);
                    None
                }
                Intent::Handle | Intent::Ring(..) => {
                    if let Some(action) = self.focus(t, &model) {
                        self.render(&model);
                        Some(action)
                    } else if let Intent::Ring(id, scope) = intent {
                        let Some(r) = model
                            .notch_rings()
                            .find(|r| &r.id == id && r.card.scope == *scope)
                        else {
                            return;
                        };
                        if r.card.refreshing
                            || self
                                .last_click
                                .borrow()
                                .get(id)
                                .is_some_and(|time| t - time < motion::SPIN_SECONDS)
                        {
                            return;
                        }
                        if let Some(action) = &r.card.refresh {
                            self.last_click.borrow_mut().insert(id.clone(), t);
                            if let Some(d) = self.surface.ivars().borrow_mut().as_mut() {
                                d.manual_refresh(id, t);
                            }
                            self.start_frames();
                            Some(action.clone())
                        } else {
                            self.choice.replace(Some(id.clone()));
                            self.render(&model);
                            None
                        }
                    } else {
                        self.hover(true, &model);
                        None
                    }
                }
            }
        };
        if let Some(action) = action {
            if self.assisted.get()
                && action != DesktopAction::Refresh
                && !matches!(&action, DesktopAction::Command(key) if key.starts_with("ring-refresh/"))
            {
                self.assist(false);
                self.forget_card();
                self.render(&shell.model.borrow());
            }
            shell.dispatch(action);
        }
    }
    fn disclose(&self, intent: &Intent, model: &DesktopState) {
        {
            let mut scene = self.surface.ivars().borrow_mut();
            let Some(d) = scene.as_mut() else {
                return;
            };
            let Some(card) = d.card.as_mut() else {
                return;
            };
            let choice = self.choice.borrow();
            let Some(index) = d
                .cells
                .iter()
                .position(|c| Some(&c.ring.id) == choice.as_ref())
            else {
                return;
            };
            match intent {
                Intent::More => card.disclosure.all = !card.disclosure.all,
                Intent::Family { id, reveal_all } => card.disclosure.toggle_family(id, *reveal_all),
                _ => return,
            }
            d.update(
                d.layout,
                model,
                Some(index),
                self.controls.get(),
                true,
                now(),
            );
        }
        self.sync_targets(model);
        if self.hit.get().card {
            // A disclosure can move the card out from under a stationary
            // pointer. With Reduce Motion there is no next display tick.
            self.inspect_frame(model);
        }
        self.surface.setNeedsDisplay(true);
        self.start_frames();
    }
    pub(super) fn forget_card(&self) {
        self.pressed.take();
        self.choice.borrow_mut().take();
        self.clear_deadline.set(None);
        if let Some(d) = self.surface.ivars().borrow_mut().as_mut() {
            d.card = None;
            d.account_dirty = true;
        }
    }

    pub(in crate::native) fn page_by(&self, forward: bool, model: &DesktopState) {
        self.move_page(forward, model, true);
    }
    fn move_page(&self, forward: bool, model: &DesktopState, preserve_selection: bool) {
        let Some(p) = self.layout().filter(|p| p.open) else {
            return;
        };
        let Some(first) = p.page(forward, model.notch_count()) else {
            return;
        };
        let selected = self
            .choice
            .borrow()
            .as_ref()
            .and_then(|choice| model.notch_rings().position(|r| &r.id == choice));
        self.forget_card();
        self.page.set(first);
        if preserve_selection && let Some(previous) = selected {
            let index = (first + previous.saturating_sub(p.first)).min(model.notch_count() - 1);
            self.choice.replace(Some(
                model
                    .notch_rings()
                    .nth(index)
                    .expect("visible page ring")
                    .id
                    .clone(),
            ));
        }
        self.render(model);
    }
    pub(in crate::native) fn scroll(&self, event: &NSEvent, model: &DesktopState) {
        // Momentum may continue scrolling a card, never flipping pages.
        if !event.momentumPhase().is_empty()
            && !self
                .surface
                .ivars()
                .borrow()
                .as_ref()
                .is_some_and(|d| d.hit(event.locationInWindow()).card)
        {
            return;
        }
        self.scroll_at(
            event.locationInWindow(),
            event.scrollingDeltaX(),
            event.scrollingDeltaY(),
            event.hasPreciseScrollingDeltas(),
            event.timestamp(),
            model,
        );
    }
    pub(in crate::native) fn scroll_at(
        &self,
        point: NSPoint,
        x: f64,
        y: f64,
        precise: bool,
        t: f64,
        model: &DesktopState,
    ) {
        if !self.available(model) || self.popup.borrow().is_some() {
            return;
        }
        let inside = {
            let mut scene = self.surface.ivars().borrow_mut();
            let Some(d) = scene.as_mut() else {
                return;
            };
            let hit = d.hit(point);
            if !hit.accepts || (!hit.body && !hit.card) {
                return;
            }
            if let Some(card) = &mut d.card
                && hit.card
            {
                if card.scroll_by(-y * if precise { 1. } else { 16. }) {
                    self.surface
                        .setNeedsDisplayInRect(card.frame(d.layout, d.time).body.into());
                }
                true
            } else {
                false
            }
        };
        if inside {
            self.position_targets();
            // Scroll events change the row under the pointer without a
            // mouse-moved event. Keep hover, cursor and hit testing aligned.
            self.inspect(point, model);
            self.start_frames();
            return;
        }
        let mut wheel = self.wheel.get();
        if let Some(forward) = wheel.direction(t, x, y) {
            self.wheel.set(wheel);
            if let Some(p) = self.layout()
                && p.page(forward, model.notch_count()).is_some()
            {
                let screen_point = self.panel.convertPointToScreen(point);
                self.move_page(forward, model, false);
                self.inspect(self.panel.convertPointFromScreen(screen_point), model);
            }
        }
    }
    fn can_drag(&self) -> bool {
        let mut allowed = false;
        active(|shell| allowed = std::ptr::eq(self, &shell.notch) && shell.can_navigate());
        allowed
    }
    pub fn begin_drag(&self, event: &NSEvent) {
        self.pressed.take();
        if let Some(p) = self.layout()
            && self.can_drag()
        {
            self.assist(false);
            let offset = p.offset_points();
            self.drag_state.set(Some(Drag {
                start: self.panel.convertPointToScreen(event.locationInWindow()),
                offset,
                latest: offset,
            }));
            self.clear_deadline.set(None);
            self.fold_deadline.set(None);
        }
    }
    pub fn drag(&self, event: &NSEvent) {
        let Some(mut drag) = self.drag_state.get() else {
            return;
        };
        let point = self.panel.convertPointToScreen(event.locationInWindow());
        let layout = {
            let mut scene = self.surface.ivars().borrow_mut();
            let Some(d) = scene.as_mut() else {
                return;
            };
            let mut next = d.layout;
            drag.latest = next.drag(drag.offset, point.x - drag.start.x, point.y - drag.start.y);
            // Keep the original service values and physical mouse-down
            // control until release even if a new frame has arrived.
            d.drag(next, now());
            next
        };
        self.drag_state.set(Some(drag));
        self.panel
            .setFrameOrigin(NSPoint::new(layout.frame.x, layout.frame.y));
        self.position_targets();
        self.surface.setNeedsDisplay(true);
        self.start_frames();
    }
    pub fn finish_drag(&self, event: &NSEvent, model: &DesktopState) -> Option<f64> {
        let drag = self.drag_state.take()?;
        let point = event.locationInWindow();
        if model.hover
            && let Some(p) = self.layout()
        {
            let (u, v) = p.stack(point.x, point.y);
            let inside =
                p.handle().contains(point.x, point.y) || (p.open && p.shape(1.).contains(u, v));
            self.hovering.set(inside);
            if !inside {
                self.choice.borrow_mut().take();
                self.controls.set(false);
            }
        }
        if drag.latest != drag.offset && self.can_drag() {
            self.render(&DesktopState {
                macos_offset_points: Some(drag.latest),
                ..model.clone()
            });
            Some(drag.latest)
        } else {
            self.render(model);
            None
        }
    }
}
