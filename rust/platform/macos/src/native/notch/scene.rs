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

/// A count has no denominator. Give the unit its own line so even a large
/// local total fits below a neutral ring without a percentage or sweep.
fn device_label(total: i64, ko: bool) -> (String, &'static str) {
    let unit = match (ko, total) {
        (true, _) => "토큰",
        (false, 1) => "token",
        _ => "tokens",
    };
    (coderim_presentation::count(total, true), unit)
}

// Match the neutral meter in the card. Keep the last known value available
// without using a current quota's warning color or animated gradient.
fn current_quota(ring: &Ring) -> bool {
    !ring.card.stale && !ring.card.partial && reading(ring, false).is_some()
}

fn quota_color(style: RingStyle, ring: &Ring) -> [u8; 3] {
    if current_quota(ring) {
        style_color(style, ring)
    } else {
        [160; 3]
    }
}

pub(super) fn summary_label(
    ring: &Ring,
    remaining: bool,
    ko: bool,
) -> (String, Option<&'static str>) {
    if let Some(total) = ring.card.device_tokens {
        let (value, unit) = device_label(total, ko);
        return (value, Some(unit));
    }
    let value = if reading(ring, remaining).is_some() {
        crate::layout::percent_text(ring, remaining)
    } else if let Some(quantity) = &ring.card.quantity {
        quantity.clone()
    } else {
        return ("—".into(), None);
    };
    let status = if ring.card.stale {
        Some(localized(ko, "오래됨", "Stale"))
    } else if ring.card.partial {
        Some(localized(ko, "일부 기록", "Partial"))
    } else {
        None
    };
    (value, status)
}

pub(super) fn summary_lines(
    center: NSPoint,
    scale: f64,
    value: &str,
    caption: &str,
) -> [(Text, Bounds); 2] {
    let number = Text::new(value, px(27.) / 0.714 * scale, 0.3, &white(1.), true);
    let caption = Text::new(caption, (10. * scale).max(10.), 0.17, &white(0.83), false);
    let mut top = center.y - (22. + LABEL_GAP / 3.) * scale;
    let width = 62. * scale;
    [number, caption].map(|text| {
        let height = text.size().height;
        top -= height;
        (text, Bounds::new(center.x - width / 2., top, width, height))
    })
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
            channels: quota_color(model.ring_style, ring).map(|v| Motion::at(f64::from(v))),
            press: Motion::at(1.),
            spin: Motion::at(0.),
        }
    }
    fn update(&mut self, ring: &Ring, model: &DesktopState, t: f64, reduce: bool) {
        let confirmed = reading(ring, model.remaining);
        let value = confirmed.unwrap_or(0.);
        let immediate = reduce || !current_quota(ring);
        self.value.set(
            t,
            value,
            if value == 0. {
                motion::RESET
            } else {
                motion::READING
            },
            0.,
            // Retire a prior quota immediately when monitoring switches to
            // local data. A falling sweep would imply a real consumption change.
            immediate,
        );
        for (channel, color) in self
            .channels
            .iter_mut()
            .zip(quota_color(model.ring_style, ring))
        {
            channel.set(t, f64::from(color), motion::READING, 0., immediate);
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
    pub(super) fn new(layout: Layout, model: &DesktopState, t: f64, access: Access) -> Self {
        let shown = f64::from(layout.open);
        Self {
            layout,
            frame: geometry::Frame::new(layout),
            revision: model.task_revision,
            interactive: true,
            access,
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
    pub(super) fn drag_motion(&mut self, reduce: bool) -> bool {
        if self.access.reduce == reduce {
            return false;
        }
        self.access.reduce = reduce;
        if reduce {
            settle(&mut [
                &mut self.fold,
                &mut self.orb,
                &mut self.gear,
                &mut self.bridge,
                &mut self.account,
                &mut self.relocation,
            ]);
            for cell in &mut self.cells {
                let [red, green, blue] = &mut cell.channels;
                settle(&mut [&mut cell.show, &mut cell.value, red, green, blue]);
                cell.spin = Motion::at(0.);
                cell.press = Motion::at(1.);
            }
            if let Some(card) = &mut self.card {
                card.stop_motion();
            }
            self.advance(self.time);
        }
        true
    }
    pub fn changed_scope(&self, model: &DesktopState) -> bool {
        self.revision != model.task_revision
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
            && self
                .cells
                .iter()
                .any(|c| c.value.target() > 0. && current_quota(&c.ring))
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
            let tint = quota_color(self.style, &cell.ring);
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
        let gradient = (self.style == RingStyle::Gradient && current_quota(ring)).then(|| {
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
        let spent = current_quota(ring) && reading(ring, false).is_some_and(|v| v >= 100.);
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
        // Only the stroke follows the spring. A freshness label travels
        // with the value even when the card is closed.
        let (text, caption) = summary_label(ring, self.remaining, self.ko);
        if let Some(caption) = caption {
            paint(show, |_| {
                for (line, area) in summary_lines(center, p.scale, &text, caption) {
                    let (x, y) = area.mid();
                    line.centered(x, y, area.width);
                }
            });
            return;
        }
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
            // The circular person symbol includes more template padding
            // than the gear. Match their visible strokes at medium size.
            symbol(
                "person.crop.circle",
                center,
                px(58.5) * scale * (0.65 + 0.35 * account),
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
fn reduce_during_drag_cancels_motion_without_replacing_geometry_or_data() {
    let screen = Bounds::new(0., 0., 1440., 900.);
    let display = Display {
        screen,
        area: screen,
        scale: 2.,
        camera: None,
    };
    let mut state = DesktopState::sample();
    state.rings[0].activity = RingActivity::Working;
    let mut p = Layout::on_display(display, &state, true, 0);
    let access = Access {
        reduce: false,
        contrast: false,
        opaque: false,
        text_scale: 1.,
    };
    let mut scene = Drawing::new(p, &state, 0., access);
    let mut cell = CellState::new(&state.rings[0], &state, true);
    cell.turn(0.);
    cell.press.set(0., 0.93, motion::PRESS, 0., false);
    scene.cells.push(cell);
    p.leading = !p.leading;
    scene.drag(p, 0.02);
    assert!(scene.frames() && scene.transitions());
    assert!(scene.drag_motion(true));
    assert!(!scene.drag_motion(true));
    assert!(!scene.frames() && !scene.transitions());
    assert_eq!(scene.layout, p);
    assert_eq!(scene.cells[0].ring, state.rings[0]);
    assert_eq!(scene.cells[0].press.value(0.02), 1.);
    assert_eq!(scene.cells[0].spin.value(0.02), 0.);
    p.leading = !p.leading;
    scene.drag(p, 0.04);
    assert!(!scene.transitions());
    assert!(scene.drag_motion(false));
    assert!(scene.frames() && !scene.transitions());
}

#[test]
fn incomplete_quota_keeps_its_amount_without_a_live_warning_color() {
    for style in [RingStyle::Usage, RingStyle::Gradient, RingStyle::Fixed] {
        let mut state = DesktopState::sample();
        state.ring_style = style;
        let mut ring = state.rings[0].clone();
        ring.used_percent = Some(95.);
        ring.card = Default::default();
        let mut cell = CellState::new(&ring, &state, true);
        assert!(current_quota(&ring));
        assert_eq!(summary_label(&ring, false, false), ("95%".into(), None));
        for (stale, partial, en, ko) in [
            (false, true, "Partial", "일부 기록"),
            (true, false, "Stale", "오래됨"),
        ] {
            ring.card.stale = stale;
            ring.card.partial = partial;
            cell.update(&ring, &state, 0.1, false);
            assert!(!current_quota(&ring));
            assert_eq!(quota_color(style, &ring), [160; 3]);
            assert!(
                cell.channels
                    .iter()
                    .all(|c| c.value(0.1) == 160. && !c.active(0.1))
            );
            assert_eq!(summary_label(&ring, false, false), ("95%".into(), Some(en)));
            assert_eq!(summary_label(&ring, true, true), ("5%".into(), Some(ko)));
        }
        ring.used_percent = None;
        assert_eq!(summary_label(&ring, false, false), ("—".into(), None));
        ring.card.quantity = Some("20 credits".into());
        assert_eq!(
            summary_label(&ring, false, false),
            ("20 credits".into(), Some("Stale"))
        );
    }
}

#[test]
fn local_count_keeps_its_unit_and_never_animates_a_quota() {
    for (amount, short, unit) in [
        (0, "0", "tokens"),
        (1, "1", "token"),
        (1_235, "1.2K", "tokens"),
        (999_999, "1M", "tokens"),
        (1_234_567_890, "1.2B", "tokens"),
    ] {
        assert_eq!(device_label(amount, false), (short.into(), unit));
        assert_eq!(device_label(amount, true), (short.into(), "토큰"));
    }
    for remaining in [false, true] {
        let mut state = DesktopState::sample();
        state.remaining = remaining;
        let mut ring = state.rings[0].clone();
        let mut cell = CellState::new(&ring, &state, true);
        assert!(cell.value.value(0.) > 0.);
        ring.used_percent = None;
        ring.card.device_tokens = Some(1_235);
        cell.update(&ring, &state, 0.1, false);
        assert_eq!(cell.value.value(0.1), 0.);
        assert!(!cell.value.active(0.1));
        assert_eq!(cell.value.target(), 0.);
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
