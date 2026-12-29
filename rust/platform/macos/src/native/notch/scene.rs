//! A single live scene. Identity-preserving updates retarget curves without
//! resetting them; drawing and every interactive overlay share one sample.
use super::*;
use card::Tooltip;
use coderim_presentation::RingActivity;
use paint::{Text, arc, circle, color, logo, paint, point, rounded, silhouette, symbol, white};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Access {
    pub reduce: bool,
    pub contrast: bool,
    pub opaque: bool,
    pub text_scale: f64,
}
impl Access {
    pub fn current(model: &DesktopState) -> Self {
        let workspace = NSWorkspace::sharedWorkspace();
        Self {
            reduce: model.reduce_motion || workspace.accessibilityDisplayShouldReduceMotion(),
            contrast: workspace.accessibilityDisplayShouldIncreaseContrast(),
            opaque: workspace.accessibilityDisplayShouldReduceTransparency(),
            text_scale: super::super::settings::system_scale(),
        }
    }
}

pub(super) struct CellState {
    pub ring: Ring,
    pub show: Motion,
    value: Motion,
    channels: [Motion; 3],
    press: Motion,
    spin: Motion,
}
impl CellState {
    fn new(ring: &Ring, model: &DesktopState, shown: bool) -> Self {
        let value = reading(ring, model.remaining).unwrap_or(0.);
        Self {
            ring: ring.clone(),
            show: Motion::at(f64::from(shown)),
            value: Motion::at(value),
            channels: style_color(model.ring_style, ring).map(|v| Motion::at(f64::from(v))),
            press: Motion::at(1.),
            spin: Motion::at(0.),
        }
    }
    fn update(&mut self, ring: &Ring, model: &DesktopState, t: f64, reduce: bool) {
        let value = reading(ring, model.remaining).unwrap_or(0.);
        self.value.set(
            t,
            value,
            if value == 0. {
                motion::RESET
            } else {
                motion::READING
            },
            0.,
            reduce,
        );
        for (channel, color) in self
            .channels
            .iter_mut()
            .zip(style_color(model.ring_style, ring))
        {
            channel.set(t, f64::from(color), motion::READING, 0., reduce);
        }
        if !self.ring.card.refreshing && ring.card.refreshing && !reduce {
            self.turn(t);
        }
        if reduce {
            self.spin = Motion::at(0.);
        }
        self.press.set(
            t,
            if ring.card.refreshing && !reduce {
                0.93
            } else {
                1.
            },
            motion::PRESS,
            0.,
            reduce,
        );
        if self.ring != *ring {
            self.ring.clone_from(ring);
        }
    }
    fn turn(&mut self, t: f64) {
        if !self.spin.active(t) {
            self.spin = Motion::at(0.);
            self.spin.set(t, 360., motion::Curve::Spin, 0., false);
        }
    }
    pub fn moving(&self, t: f64) -> bool {
        self.show.active(t)
            || self.value.active(t)
            || self.press.active(t)
            || self.spin.active(t)
            || self.channels.iter().any(|c| c.active(t))
    }
}

pub(in crate::native) struct Drawing {
    pub layout: Layout,
    pub(super) interactive: bool,
    pub(super) frame: geometry::Frame,
    pub(super) revision: u64,
    pub(super) access: Access,
    pub time: f64,
    pub(super) cells: Vec<CellState>,
    pub fold: Motion,
    pub gear: Motion,
    pub orb: Motion,
    pub account: Motion,
    pub(super) card: Option<Tooltip>,
    pub(super) changed_rows: Option<Vec<Bounds>>,
    pub privacy: bool,
    pub ko: bool,
    pub remaining: bool,
    pub controls: bool,
    pub total: usize,
    pub account_hover: bool,
    pub account_dirty: bool,
    bridge: Motion,
    pub(super) relocation: Motion,
    pub style: RingStyle,
    pub gradient: RingGradient,
    pub animate: bool,
    pub generation: Vec<(String, u64)>,
}
impl Drawing {
    pub fn new(layout: Layout, model: &DesktopState, t: f64) -> Self {
        let shown = f64::from(layout.open);
        Self {
            layout,
            frame: geometry::Frame::new(layout),
            revision: model.task_revision,
            interactive: true,
            access: Access::current(model),
            time: t,
            cells: vec![],
            fold: Motion::at(shown),
            gear: Motion::at(0.),
            orb: Motion::at(shown),
            account: Motion::at(0.),
            bridge: Motion::at(0.),
            relocation: Motion::at(1.),
            card: None,
            changed_rows: None,
            privacy: model.privacy,
            ko: model.ko,
            remaining: model.remaining,
            controls: false,
            total: model.rings.len(),
            account_hover: false,
            account_dirty: false,
            style: model.ring_style,
            gradient: model.gradient,
            animate: model.animate_gradient,
            generation: model
                .rings
                .iter()
                .map(|r| (r.id.clone(), r.card.scope))
                .collect(),
        }
    }
    pub(super) fn unchanged(
        &self,
        p: Layout,
        model: &DesktopState,
        selected: Option<usize>,
        controls: bool,
        access: Access,
    ) -> bool {
        !self.account_dirty
            && self.layout == p
            && self.access == access
            && self.controls == controls
            && self.ko == model.ko
            && self.remaining == model.remaining
            && self.total == model.rings.len()
            && self.style == model.ring_style
            && self.gradient == model.gradient
            && self.animate == model.animate_gradient
            && self.card.as_ref().filter(|c| c.presented()).map(|c| &c.id)
                == selected.and_then(|i| self.cells.get(i)).map(|c| &c.ring.id)
            && self
                .cells
                .iter()
                .map(|c| &c.ring)
                .eq(model.rings.iter().skip(p.first).take(p.count))
            && self
                .generation
                .iter()
                .map(|r| &r.0)
                .eq(model.rings.iter().map(|r| &r.id))
    }
    pub fn drag(&mut self, p: Layout, t: f64) {
        let change_end = self.layout.leading != p.leading;
        self.layout = p;
        if change_end && p.open && !self.access.reduce {
            self.relocation = Motion::at(0.);
            self.relocation.set(t, 1., motion::CHANGE_END, 0., false);
        }
        if let Some(card) = &mut self.card
            && let Some(i) = self.cells.iter().position(|c| card.id == c.ring.id)
        {
            card.along = Motion::at(p.ring_along(i));
        }
        self.advance(t);
    }
    pub fn changed_scope(&self, model: &DesktopState) -> bool {
        self.privacy != model.privacy
            || self.revision != model.task_revision
            || self.generation.iter().any(|(id, scope)| {
                model
                    .rings
                    .iter()
                    .find(|ring| &ring.id == id)
                    .is_none_or(|ring| ring.card.scope != *scope)
            })
    }
    pub fn update(
        &mut self,
        p: Layout,
        model: &DesktopState,
        selected: Option<usize>,
        controls: bool,
        force_card: bool,
        t: f64,
    ) {
        let access = Access::current(model);
        let reduce = access.reduce;
        let stable = self.layout == p && self.access == access && !self.transitions();
        self.changed_rows = None;
        let change_end = self.layout.leading != p.leading;
        let new_rings = &model.rings[p.first..(p.first + p.count).min(model.rings.len())];
        let card_changed = force_card
            || access != self.access
            || self.layout.card_width != p.card_width
            || self.layout.card_height != p.card_height
            || self.ko != model.ko
            || selected.is_some_and(|i| self.cells.get(i).map(|c| &c.ring) != new_rings.get(i));
        let appeared = self.fold.target() > 0.;
        self.time = t;
        self.access = access;
        self.account_dirty = false;
        self.layout = p;
        self.remaining = model.remaining;
        self.ko = model.ko;
        self.total = model.rings.len();
        self.style = model.ring_style;
        self.gradient = model.gradient;
        self.animate = model.animate_gradient;
        if self.generation.len() != model.rings.len()
            || self
                .generation
                .iter()
                .zip(&model.rings)
                .any(|((id, _), r)| id != &r.id)
        {
            self.generation = model
                .rings
                .iter()
                .map(|r| (r.id.clone(), r.card.scope))
                .collect();
        }
        self.fold
            .set(t, f64::from(p.open), motion::FOLD, 0., reduce);
        let mut cells = std::mem::take(&mut self.cells);
        self.cells = new_rings
            .iter()
            .enumerate()
            .map(|(i, ring)| {
                let mut cell = cells
                    .iter()
                    .position(|c| c.ring.id == ring.id)
                    .map(|index| cells.swap_remove(index))
                    .unwrap_or_else(|| CellState::new(ring, model, appeared));
                cell.update(ring, model, t, reduce || !p.open);
                cell.show.set(
                    t,
                    f64::from(p.open),
                    motion::CELL,
                    motion::stagger(i),
                    reduce,
                );
                cell
            })
            .collect();
        self.orb.set(
            t,
            f64::from(p.open),
            if p.open { motion::CELL } else { motion::MERGE },
            if p.open { motion::stagger(p.count) } else { 0. },
            reduce,
        );
        if change_end && p.open {
            self.relocation = Motion::at(0.);
        }
        self.relocation.set(t, 1., motion::CHANGE_END, 0., reduce);
        self.controls = controls && p.open;
        let reveal = f64::from(self.controls);
        self.gear.set(t, reveal, motion::ORB, 0., reduce);
        self.account
            .set(t, reveal, motion::ACCOUNT, 0.08 * reveal, reduce);
        self.bridge.set(t, reveal, motion::BRIDGE, 0., reduce);
        if let Some(index) = selected.filter(|i| p.open && *i < self.cells.len()) {
            if let Some(card) = &mut self.card {
                let dirty = card.update(p, model, index, access, t, card_changed);
                if stable {
                    self.changed_rows = dirty;
                }
            } else {
                self.card = Some(Tooltip::new(p, model, index, access, t));
            }
        } else if let Some(card) = &mut self.card {
            card.dismiss(t, reduce);
        }
        self.advance(t);
    }
    pub fn advance(&mut self, t: f64) {
        self.time = t;
        self.sample_geometry();
        if let Some(card) = &mut self.card {
            card.advance(t);
            if card.done(t) {
                self.card = None;
            }
        }
    }
    pub fn manual_refresh(&mut self, id: &str, t: f64) {
        if !self.access.reduce
            && let Some(cell) = self.cells.iter_mut().find(|c| c.ring.id == id)
        {
            cell.turn(t);
        }
    }
    fn gradient_live(&self) -> bool {
        self.layout.open
            && self.animate
            && self.style == RingStyle::Gradient
            && self.cells.iter().any(|c| c.value.target() > 0.)
    }
    pub fn transitions(&self) -> bool {
        let t = self.time;
        [
            self.fold,
            self.orb,
            self.gear,
            self.bridge,
            self.account,
            self.relocation,
        ]
        .iter()
        .any(|v| v.active(t))
            || self.cells.iter().any(|c| c.moving(t))
            || self.card.as_ref().is_some_and(|c| c.moving(t))
    }
    pub fn activity(&self) -> bool {
        self.layout.open
            && (self
                .cells
                .iter()
                .any(|c| c.ring.activity != RingActivity::Idle)
                || self
                    .card
                    .as_ref()
                    .is_some_and(|c| c.has_spinner(self.layout, self.time)))
    }
    pub fn frames(&self) -> bool {
        !self.access.reduce && (self.transitions() || self.activity() || self.gradient_live())
    }
    pub fn strip_rect(&self) -> Bounds {
        let p = self.layout;
        let s = p.shape(1.03);
        let mut area = p.rect(s.start, 0., s.length, s.depth);
        for leading in [false, true] {
            area = area
                .union(p.control(leading, true))
                .union(p.control(leading, false));
        }
        area.inset(-12., -12.)
    }
    pub fn draw(&self, mtm: MainThreadMarker, dirty: Bounds) {
        let (p, t) = (self.layout, self.time);
        if dirty.intersection(self.strip_rect()).is_some() {
            let shape = self.frame.shape;
            let path = silhouette(p, shape);
            NSColor::blackColor().setFill();
            path.fill();
            if self.access.contrast {
                white(0.6).setStroke();
                path.setLineWidth(1.);
                path.stroke();
            }
            paint(1., |_| {
                path.addClip();
                if p.arc_handle && self.fold.unit(t) < 1. {
                    self.folded_arcs();
                }
                if self.cells.is_empty() {
                    paint(self.fold.unit(t), |_| {
                        symbol("plus", point(p.ring_center(0, 0.)), 21. * p.scale, 0.)
                    });
                }
                let stack = self.frame.stack;
                for (i, cell) in self.cells.iter().enumerate() {
                    if stack.slot(i).inset(-1., -1.).intersection(dirty).is_some() {
                        self.draw_cell(mtm, stack, i, cell);
                    }
                }
            });
            let change = self.relocation.unit(t);
            if change < 1. {
                self.draw_controls(!p.leading, 1. - change, -px(16.) * change);
            }
            self.draw_controls(p.leading, change, self.frame.control_shift);
        }
        if let Some(card) = &self.card {
            card.draw(mtm, p, t, self.access, dirty);
        }
    }
    fn folded_arcs(&self) {
        let p = self.layout;
        let radius = px(53.) * p.scale;
        let width = px(8.) * p.scale;
        for (i, cell) in self.cells.iter().enumerate() {
            let along = p.anchor + (i as f64 - (self.cells.len() - 1) as f64 / 2.) * p.spacing;
            let center = point(p.point(along, p.folded.1 - radius - width));
            let tint = style_color(self.style, &cell.ring);
            let alpha = opacity(cell.ring.card.stale, self.access.opaque)
                * (1. - self.fold.unit(self.time));
            paint(alpha, |_| circle(center, radius, width, &color(tint)));
        }
    }
    fn draw_cell(&self, mtm: MainThreadMarker, p: Layout, index: usize, cell: &CellState) {
        let t = self.time;
        let sample = self.frame.rings[index];
        let show = sample.show;
        if show < 0.001 {
            return;
        }
        let ring = &cell.ring;
        let center = point(sample.center);
        let scale = p.scale * cell.press.value(t);
        let track = px(15.5) * scale;
        let radius = (44. * scale - track) / 2.;
        let value = cell.value.value(t).max(0.);
        let stale = opacity(ring.card.stale, self.access.opaque);
        let alpha = show * stale;
        let spin = cell.spin.value(t);
        let channels = cell.channels.map(|channel| channel.value(t).round() as u8);
        let gradient = (self.style == RingStyle::Gradient).then(|| {
            let phase = if self.animate && !self.access.reduce {
                motion::gradient_phase(t)
            } else {
                0.
            };
            (self.gradient, phase + spin.to_radians())
        });
        paint(alpha, |_| {
            circle(
                center,
                radius,
                track,
                &NSColor::colorWithWhite_alpha(
                    if self.access.contrast {
                        0.32
                    } else {
                        48. / 255.
                    },
                    1.,
                ),
            );
            arc(
                center,
                radius,
                px(8.) * scale,
                spin,
                value.min(100.) * 3.6,
                &color(channels),
                gradient,
            );
        });
        let spent = reading(ring, false).is_some_and(|v| v >= 100.);
        let glyph = if !spent {
            1.
        } else if self.access.opaque {
            0.7
        } else {
            0.35
        };
        paint(alpha * glyph, |_| {
            if ring.card.refreshing && (self.access.reduce || value == 0.) {
                symbol("arrow.clockwise", center, px(46.) * scale, 0.);
            } else {
                logo(mtm, &ring.id, center, px(46.) * scale);
            }
        });
        if let Some(a) = ring.activity.arc((!self.access.reduce).then_some(t)) {
            let opacity = if self.access.opaque {
                (a.opacity + 1.) / 2.
            } else {
                a.opacity
            };
            paint(show * opacity, |_| {
                arc(
                    center,
                    px(36.) * scale,
                    px(5.5) * scale,
                    a.start,
                    a.sweep,
                    &color(a.color),
                    None,
                )
            });
        }
        let text = if reading(ring, self.remaining).is_none() {
            ring.card.quantity.clone().unwrap_or_else(|| "—".into())
        } else {
            // Only the stroke follows the spring. The label and accessibility
            // text are derived from the same confirmed reading immediately.
            crate::layout::percent_text(ring, self.remaining)
        };
        paint(show, |_| {
            let label = Text::new(&text, px(27.) / 0.714 * p.scale, 0.3, &white(1.), true);
            label.centered(
                center.x,
                center.y - (22. + LABEL_GAP + LABEL / 2.) * p.scale,
                62. * p.scale,
            );
        });
    }
    fn draw_controls(&self, leading: bool, alpha: f64, shift: f64) {
        let (p, t) = (self.layout, self.time);
        let open = self.orb.unit(t);
        if open * alpha <= 0.001 {
            return;
        }
        let scale = p.scale;
        let (u, v) = p.orb(leading);
        let dir = if leading { -1. } else { 1. };
        let gear = self.gear.unit(t);
        let account = self.account.unit(t);
        let rail = self.bridge.unit(t);
        let offset = if p.inset > 0. {
            (p.corner + px(89.) * scale) / 2_f64.sqrt()
        } else {
            0.
        };
        let mut radius = if p.inset > 0. {
            p.corner + px(27.) * scale
        } else {
            px(76.) * scale
        };
        let a = u - dir * offset;
        let b = v - offset + shift;
        let curve = if p.inset > 0. { 1. } else { -1. };
        radius *= (1. - gear * 0.14)
            * if p.inset > 0. {
                0.6 + 0.4 * open
            } else {
                1. + 0.59 * (1. - open)
            };
        // Express the quadrant directly in stack coordinates so its gear
        // remains upright when the bar moves to any edge or swaps ends.
        let path = NSBezierPath::bezierPath();
        let pt =
            |x: f64, y: f64| point(p.point(a + dir * curve * x * radius, b + curve * y * radius));
        path.moveToPoint(pt(1., 0.));
        path.curveToPoint_controlPoint1_controlPoint2(
            pt(0., 1.),
            pt(1., 0.55228475),
            pt(0.55228475, 1.),
        );
        path.setLineWidth(px(18.) * scale);
        path.setLineCapStyle(NSLineCapStyle::Round);
        let strength = if self.access.contrast { 0.95 } else { 0.45 };
        NSColor::colorWithWhite_alpha(0., alpha * open * (1. - gear) * strength).setStroke();
        path.stroke();
        let center = point(p.point(u, v + shift));
        let account_center = point(p.control(leading, true).mid());
        let (end, _) = p.stack(account_center.x, account_center.y);
        let distance = (end - u) * rail;
        let r = px(48.) * scale;
        let bridge = p.rect(
            u + distance.min(0.) - r,
            v + shift - r,
            2. * r + distance.abs(),
            2. * r,
        );
        NSColor::colorWithWhite_alpha(0., alpha * open * rail).setFill();
        rounded(bridge, r).fill();
        paint(alpha * open * gear, |_| {
            symbol(
                "gearshape",
                center,
                px(53.) * scale * (0.5 + 0.5 * gear),
                (1. - gear) * std::f64::consts::FRAC_PI_3,
            );
        });
        paint(alpha * open * account, |_| {
            let center = if leading == p.leading {
                point(self.frame.account_center)
            } else {
                point(p.point(end - dir * px(24.) * (1. - account), v + shift))
            };
            if self.account_hover {
                white(0.14).setFill();
                rounded(p.control(leading, true), 12. * scale).fill();
            }
            symbol(
                "arrow.triangle.2.circlepath",
                center,
                px(50.) * scale * (0.65 + 0.35 * account),
                0.,
            );
        });
    }
    pub fn clickable_end(&self) -> bool {
        self.layout.open
            && self.relocation.unit(self.time) > 0.33
            && self.orb.unit(self.time) > 0.25
    }
}

#[test]
fn active_poll_plays_one_turn_and_reduce_motion_cancels_press() {
    let state = DesktopState::sample();
    let mut ring = state.rings[0].clone();
    let mut cell = CellState::new(&ring, &state, true);
    cell.turn(0.);
    ring.card.refreshing = true;
    cell.update(&ring, &state, 0.1, false);
    assert!(cell.spin.active(0.949));
    assert!(!cell.spin.active(0.95));
    assert!((cell.press.value(0.95) - 0.93).abs() < 1e-4);
    cell.update(&ring, &state, 3., false);
    assert_eq!(cell.spin.value(3.), 360.);
    assert!(!cell.moving(3.));
    cell.update(&ring, &state, 3.1, true);
    assert_eq!(cell.press.value(3.1), 1.);
    assert_eq!(cell.spin.value(3.1), 0.);
    cell.update(&ring, &state, 3.2, false);
    assert!(!cell.spin.active(3.2));
    ring.card.refreshing = false;
    cell.update(&ring, &state, 3.3, false);
    ring.card.refreshing = true;
    cell.update(&ring, &state, 3.4, false);
    assert!(cell.spin.active(3.5));
}
