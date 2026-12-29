//! Pointer down and up must describe the same command. In particular an
//! expired session return never silently becomes a refresh on release.
use super::*;

#[derive(PartialEq)]
pub(super) struct Press {
    area: Area,
    intent: Intent,
    page: usize,
    owner: Option<(String, u64)>,
    refresh: Option<DesktopAction>,
    focus: Option<DesktopAction>,
}

impl Notch {
    pub(super) fn available(&self, model: &DesktopState) -> bool {
        model.visible
            && self.panel.isVisible()
            && self.edge.get().is_none()
            && self.arrival.get().is_none()
            && self.drag_state.get().is_none()
            && !self.suspended()
    }

    fn press_for(&self, area: Area, model: &DesktopState, t: f64) -> Option<Press> {
        if !self.available(model) || self.popup.borrow().is_some() {
            return None;
        }
        let state = self.surface.ivars().borrow();
        let d = state.as_ref()?;
        let p = d.layout;
        if d.changed_scope(model) || p.edge != model.edge || self.page.get() != p.first {
            return None;
        }
        d.bounds_for(area)?;
        let controls = self.targets.borrow();
        let target = controls.iter().find(|h| h.area == area)?;
        if target.button.isHiddenOrHasHiddenAncestor() || !target.button.isEnabled() {
            return None;
        }
        let intent = &target.intent;
        let focus = if matches!(intent, Intent::Handle | Intent::Ring(..)) {
            self.peek
                .get()
                .filter(|peek| Some(peek.serial) == model.expand_serial)
                .and_then(|peek| peek.focus(t))
        } else {
            None
        };
        let mut refresh = None;
        let owner = match area {
            Area::Ring(i) if !d.cells.is_empty() => {
                let ring = model.rings.get(p.first + i)?;
                if !matches!(intent,Intent::Ring(id,scope) if id == &ring.id && *scope == ring.card.scope)
                {
                    return None;
                }
                if focus.is_none() {
                    if (ring.card.refresh.is_some() && !can_refresh(model))
                        || ring.card.refreshing
                        || self
                            .last_click
                            .borrow()
                            .get(&ring.id)
                            .is_some_and(|stamp| t - *stamp < motion::SPIN_SECONDS)
                    {
                        return None;
                    }
                    refresh.clone_from(&ring.card.refresh);
                }
                Some((ring.id.clone(), ring.card.scope))
            }
            Area::Card(i) => {
                let card = d.card.as_ref()?;
                if !card.presented() || &card.content.links.get(i)?.intent != intent {
                    return None;
                }
                let ring = model
                    .rings
                    .iter()
                    .skip(p.first)
                    .take(p.count)
                    .find(|r| r.id == card.id)?;
                Some((ring.id.clone(), ring.card.scope))
            }
            _ => None,
        };
        Some(Press {
            area,
            intent: intent.clone(),
            page: p.first,
            owner,
            refresh,
            focus,
        })
    }

    fn press_at(&self, point: NSPoint, model: &DesktopState, t: f64) -> Option<Press> {
        let hit = self.surface.ivars().borrow().as_ref()?.hit(point);
        if !hit.accepts {
            return None;
        }
        self.press_for(hit.area?, model, t)
    }

    pub(in crate::native) fn begin_press(&self, point: NSPoint, shell: &Shell) {
        self.begin_press_at(point, shell, now());
    }

    pub(in crate::native) fn begin_press_at(&self, point: NSPoint, shell: &Shell, t: f64) {
        let press = if shell.can_navigate() {
            self.press_at(point, &shell.model.borrow(), t)
        } else {
            None
        };
        if press.is_some() && self.assisted.get() {
            self.assist(false);
            self.inspect(point, &shell.model.borrow());
        }
        self.pressed.replace(press);
    }

    pub(in crate::native) fn end_press(&self, point: NSPoint, shell: &Shell) {
        self.end_press_at(point, shell, now());
    }

    pub(in crate::native) fn end_press_at(&self, point: NSPoint, shell: &Shell, t: f64) {
        let Some(press) = self.pressed.take() else {
            return;
        };
        let valid = self.press_at(point, &shell.model.borrow(), t);
        if valid.as_ref() == Some(&press) {
            self.activate_at(&press.intent, shell, t);
        }
    }

    pub(in crate::native) fn activate_button(
        &self,
        button: &Button,
        area: Area,
        intent: &Intent,
        shell: &Shell,
    ) {
        let t = now();
        if !shell.can_navigate()
            || !self
                .targets
                .borrow()
                .iter()
                .any(|h| h.area == area && std::ptr::eq(&*h.button, button))
        {
            return;
        }
        let Some(press) = self
            .press_for(area, &shell.model.borrow(), t)
            .filter(|p| &p.intent == intent)
        else {
            return;
        };
        // Real mouse presses use begin_press/end_press. Keyboard and AX
        // expansion must remain available when the mouse is elsewhere.
        if press.focus.is_none() {
            match intent {
                Intent::Handle => {
                    self.assist(true);
                    self.render(&shell.model.borrow());
                    return;
                }
                Intent::Ring(..) if press.refresh.is_none() => self.assist(true),
                Intent::More | Intent::Family { .. } => self.assist(true),
                _ => {}
            }
        }
        self.activate_at(intent, shell, t);
    }
}
