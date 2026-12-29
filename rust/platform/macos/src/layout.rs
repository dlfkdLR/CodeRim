use coderim_presentation::notch::percent;
use coderim_presentation::{Controls, DesktopState, Edge, Ring, RingStyle, Size};

/// AppKit coordinates are in points, increasing towards the top of the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Bounds {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    pub fn right(self) -> f64 {
        self.x + self.width
    }
    pub fn top(self) -> f64 {
        self.y + self.height
    }
}

pub(super) fn style_color(style: RingStyle, ring: &Ring) -> [u8; 3] {
    style.color(reading(ring, false), ring.color)
}

pub(super) fn reading(ring: &Ring, remaining: bool) -> Option<f64> {
    let used = ring.used_percent.filter(|p| p.is_finite() && *p >= 0.)?;
    Some(if remaining {
        (100. - used).max(0.)
    } else {
        used
    })
}

pub(super) fn percent_text(ring: &Ring, remaining: bool) -> String {
    ring.confirmed_percent(remaining)
}

/// The engine may supply either a localized copy of the percentage, a
/// distinct meter (credits, requests), or an explanation for missing data.
pub(super) fn reading_detail(ring: &Ring, remaining: bool) -> &str {
    let Some(used) = reading(ring, false) else {
        return &ring.detail;
    };
    let (first, extra) = ring.detail.split_once(" · ").unwrap_or((&ring.detail, ""));
    let shown = percent(used, remaining);
    let left = percent(used, true);
    let used = percent(used, false);
    if first == shown
        || first == used
        || matches!(first.strip_prefix(&used), Some(" 사용" | " used"))
        || matches!(
            first.strip_prefix(&left),
            Some(" 남음" | " left" | " remaining")
        )
    {
        extra
    } else {
        &ring.detail
    }
}

pub(super) fn reading_note(ring: &Ring, remaining: bool, ko: bool) -> String {
    let detail = reading_detail(ring, remaining);
    let mut note = if detail.is_empty() || detail == "—" {
        ring.state.clone()
    } else {
        detail.to_owned()
    };
    if let Some(reset) = ring.reset.as_deref().filter(|s| !s.is_empty()) {
        if !note.is_empty() {
            note.push_str(" · ");
        }
        note.push_str(if ko { "초기화 " } else { "Reset " });
        note.push_str(reset);
    }
    note
}

pub(super) fn ring_text(ring: &Ring, remaining: bool, ko: bool) -> String {
    let mut fields = vec![ring.label.clone()];
    if let Some(status) = ring.activity.label(ko) {
        fields.push(status.to_owned());
    }
    if let Some(value) = reading(ring, false) {
        let unit = match (remaining, ko) {
            (true, true) => "남음",
            (true, false) => "remaining",
            (false, true) => "사용",
            (false, false) => "used",
        };
        fields.push(format!("{} {unit}", percent(value, remaining)));
    }
    for part in [ring.state.as_str(), reading_detail(ring, remaining)] {
        if !part.is_empty() && !fields.iter().any(|field| field == part) {
            fields.push(part.to_string());
        }
    }
    if let Some(reset) = ring.reset.as_deref().filter(|s| !s.is_empty()) {
        fields.push(format!("{} {reset}", if ko { "초기화" } else { "Reset" }));
    }
    fields.extend(
        ring.details
            .iter()
            .filter(|value| !value.is_empty())
            .cloned(),
    );
    fields.join(" · ")
}

#[cfg(test)]
mod tests;

/// All dimensions measured in NotchLayout's original 117px design grid.
pub(super) const fn px(n: f64) -> f64 {
    n * 44. / 117.
}
pub(super) const CARD_WIDTH: f64 = px(600.);
pub(super) const CARD_CORNER: f64 = px(49.5);
pub(super) const TAIL: f64 = px(48.);
pub(super) const TAIL_GAP: f64 = px(28.);
pub(super) const TAIL_WIDTH: f64 = px(64.);
const RING: f64 = 44.;
pub(super) const LABEL: f64 = 17.;
pub(super) const LABEL_GAP: f64 = px(26.9);
const SPACE: f64 = px(83.5);
const PADS: f64 = px(69.5 + 50.1);
const SIDE: f64 = px(186.);
const FLARE: f64 = px(103.);
const CORNER: f64 = px(78.8);
const CONTROL: f64 = px(96.);
const HOT: f64 = px(152.);
const CONTROL_STEP: f64 = (HOT + CONTROL) / 2. + 1.;

impl Bounds {
    pub fn mid(self) -> (f64, f64) {
        (self.x + self.width / 2., self.y + self.height / 2.)
    }
    pub fn contains(self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.top()
    }
    pub fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.top().max(other.top()) - y,
        )
    }
    pub fn intersection(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let width = self.right().min(other.right()) - x;
        let height = self.top().min(other.top()) - y;
        (width > 0. && height > 0.).then(|| Self::new(x, y, width, height))
    }
    pub fn inset(self, x: f64, y: f64) -> Self {
        Self::new(
            self.x + x,
            self.y + y,
            (self.width - 2. * x).max(0.),
            (self.height - 2. * y).max(0.),
        )
    }
}

/// Physical coordinates are AppKit points. Anchor on the complete screen
/// but keep controls and the tooltip in the current usable rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Display {
    pub screen: Bounds,
    pub area: Bounds,
    pub scale: f64,
    pub camera: Option<(f64, f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shape {
    pub start: f64,
    pub length: f64,
    pub depth: f64,
    pub curl: f64,
    pub corner: f64,
}

impl Shape {
    /// The same inverse fillet and convex inner corners as the drawing path.
    pub fn contains(self, along: f64, inward: f64) -> bool {
        let d = (along - self.start).min(self.start + self.length - along);
        if d < 0. || inward < 0. || inward > self.depth {
            return false;
        }
        if d < self.curl {
            return inward <= self.curl && (self.curl - inward).hypot(d) >= self.curl;
        }
        if d < self.curl + self.corner && inward > self.depth - self.corner {
            return (self.corner + self.curl - d).hypot(inward - self.depth + self.corner)
                <= self.corner;
        }
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CardRect {
    pub body: Bounds,
    pub bridge: Bounds,
    pub base: f64,
    pub tip: f64,
    pub inward: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Layout {
    pub display: Display,
    pub frame: Bounds,
    pub edge: Edge,
    pub open: bool,
    pub scale: f64,
    pub first: usize,
    pub count: usize,
    pub capacity: usize,
    pub spacing: f64,
    pub anchor: f64,
    pub leading: bool,
    pub length: f64,
    pub depth: f64,
    pub card_width: f64,
    pub card_height: f64,
    pub inset: f64,
    pub arc_handle: bool,
    pub flare: f64,
    pub corner: f64,
    pub folded: (f64, f64),
    controls: Controls,
    control_extent: f64,
    offset: f64,
}

impl Layout {
    pub fn on_display(
        mut display: Display,
        model: &DesktopState,
        hover: bool,
        first: usize,
    ) -> Self {
        let edge = model.edge;
        let vertical = matches!(edge, Edge::Left | Edge::Right);
        let camera = display.camera.filter(|_| edge == Edge::Top);
        if camera.is_some() {
            display.area.height = display.screen.top() - display.area.y;
        }
        let area = display.area;
        let along = if vertical { area.height } else { area.width };
        let across = if vertical { area.width } else { area.height };
        let requested: f64 = match model.size {
            Size::Small => 0.8,
            Size::Medium => 1.,
            Size::Large => 1.25,
        };
        let diameter_axis = if vertical {
            RING + LABEL_GAP + LABEL
        } else {
            RING
        };
        let body_depth = if vertical {
            SIDE
        } else {
            SIDE + LABEL_GAP + LABEL
        };
        let (camera_width, inset) = camera.unwrap_or_default();
        let flare = if camera.is_some() { px(28.) } else { FLARE };
        let single = 2. * flare + PADS + diameter_axis;
        // Compress only pathological test displays. Real displays use the
        // requested scale exactly once, while camera and card stay in points.
        let scale = requested
            .min(along / (single + 2. * (CONTROL_STEP + CONTROL / 2. + 12.)))
            .min((across - inset) / (body_depth + CONTROL))
            .max(0.001);
        let spacing = (diameter_axis + SPACE) * scale;
        let flare = flare * scale;
        let depth = body_depth * scale + inset;
        let corner = if camera.is_some() {
            (CORNER * scale).min(inset / 2.)
        } else {
            CORNER * scale
        };
        let mut control_extent = (CONTROL_STEP + CONTROL / 2.) * scale;
        if camera.is_some() {
            control_extent += ((corner + px(89.) * scale) / 2_f64.sqrt() - corner - flare).max(0.);
        }
        let shape = |n: usize| {
            (scale * single + n.saturating_sub(1) as f64 * spacing)
                .max(camera_width + 2. * CORNER * scale)
                .min((along - 2. * control_extent).max(1.))
        };
        let reserve = (if vertical { 200. } else { CARD_WIDTH } + 2. * CARD_CORNER)
            .max(px(600.) * scale)
            .max(2. * control_extent);
        let capacity = (1..=model.rings.len().max(1))
            .rev()
            .find(|&n| {
                shape(n) + reserve <= along
                    && single * scale + (n - 1) as f64 * spacing + reserve <= along
            })
            .unwrap_or(1);
        let first = first.min(model.rings.len().saturating_sub(1)) / capacity * capacity;
        let count = (model.rings.len() - first).min(capacity).max(1);
        let length = shape(count);
        let arc_handle = camera.is_none() && model.folded_arcs && !model.rings.is_empty();
        let folded = camera.unwrap_or_else(|| {
            let length = if arc_handle {
                (count as f64 * spacing).max(px(210.) * scale)
            } else {
                px(210.) * scale
            };
            (length, px(26.) * scale)
        });
        let gap = TAIL + TAIL_GAP;
        let card_height = if vertical {
            (along - 4.).min(530.)
        } else {
            (across - depth - gap - 2.).min(530.)
        }
        .max(1.);
        let card_width = CARD_WIDTH
            .min(if vertical {
                across - depth - gap
            } else {
                along - 2.
            })
            .max(1.);
        let margin = if vertical { card_height } else { card_width };
        let panel_length = (length + margin.max(2. * control_extent)).ceil().min(along);
        let panel_depth = (depth + gap + if vertical { card_width } else { card_height })
            .ceil()
            .min(across);
        let frame = if vertical {
            Bounds::new(
                if edge == Edge::Right {
                    area.right() - panel_depth
                } else {
                    area.x
                },
                area.y,
                panel_depth,
                panel_length,
            )
        } else {
            Bounds::new(
                area.x,
                if edge == Edge::Top {
                    area.top() - panel_depth
                } else {
                    area.y
                },
                panel_length,
                panel_depth,
            )
        };
        let mut layout = Self {
            display,
            frame,
            edge,
            open: hover || !model.hover,
            scale,
            first,
            count,
            capacity,
            spacing,
            anchor: 0.,
            leading: false,
            length,
            depth,
            card_width,
            card_height,
            inset,
            arc_handle,
            flare,
            corner,
            folded,
            controls: model.controls,
            control_extent,
            offset: 0.,
        };
        let offset = model
            .macos_offset_points
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| {
                let relative = if model.offset.is_finite() {
                    model.offset.clamp(-1., 1.)
                } else {
                    0.
                };
                let travel = if relative < 0. {
                    layout.midpoint()
                } else {
                    along - layout.midpoint()
                };
                relative * (travel - length / 2.).max(0.)
            });
        layout.position(offset);
        layout
    }

    pub fn vertical(self) -> bool {
        matches!(self.edge, Edge::Left | Edge::Right)
    }
    fn midpoint(self) -> f64 {
        let Display { area, screen, .. } = self.display;
        if self.vertical() {
            area.top() - screen.mid().1
        } else {
            screen.mid().0 - area.x
        }
    }
    pub fn offset_points(self) -> f64 {
        self.offset
    }

    fn position(&mut self, points: f64) {
        let Display { area, scale, .. } = self.display;
        let scale = if scale.is_finite() { scale.max(1.) } else { 1. };
        let snap = |v: f64| (v * scale).round() / scale;
        let (extent, length) = if self.vertical() {
            (area.height, self.frame.height)
        } else {
            (area.width, self.frame.width)
        };
        let requested = snap(self.midpoint() + points);
        let half = self.length / 2.;
        self.leading = match self.controls {
            Controls::Leading => true,
            Controls::Trailing => false,
            Controls::Automatic => {
                points > 0. && extent - requested - half < self.control_extent + 8.
            }
        };
        let left = half
            + if self.leading {
                self.control_extent
            } else {
                0.
            };
        let right = extent
            - half
            - if self.leading {
                0.
            } else {
                self.control_extent
            };
        let center = requested.clamp(left, right.max(left));
        let origin = snap(center - length / 2.).clamp(0., (extent - length).max(0.));
        self.anchor = center - origin;
        self.offset = center - self.midpoint();
        if self.vertical() {
            self.frame.y = area.top() - origin - self.frame.height;
        } else {
            self.frame.x = area.x + origin;
        }
    }
    pub fn drag(&mut self, start: f64, dx: f64, dy: f64) -> f64 {
        self.position(start + if self.vertical() { -dy } else { dx });
        self.offset_points()
    }

    /// Canonical stack coordinates run down/right and inward from the bezel.
    pub fn point(self, along: f64, inward: f64) -> (f64, f64) {
        match self.edge {
            Edge::Left => (inward, self.frame.height - along),
            Edge::Right => (self.frame.width - inward, self.frame.height - along),
            Edge::Top => (along, self.frame.height - inward),
            Edge::Bottom => (along, inward),
        }
    }
    pub fn stack(self, x: f64, y: f64) -> (f64, f64) {
        match self.edge {
            Edge::Left => (self.frame.height - y, x),
            Edge::Right => (self.frame.height - y, self.frame.width - x),
            Edge::Top => (x, self.frame.height - y),
            Edge::Bottom => (x, y),
        }
    }
    pub fn rect(self, along: f64, inward: f64, length: f64, depth: f64) -> Bounds {
        let (x, y) = self.point(along, inward);
        let (x2, y2) = self.point(along + length, inward + depth);
        Bounds::new(x.min(x2), y.min(y2), (x2 - x).abs(), (y2 - y).abs())
    }
    pub fn shape(self, fold: f64) -> Shape {
        let length = (self.folded.0 + (self.length - self.folded.0) * fold).max(0.);
        let depth = (self.folded.1 + (self.depth - self.folded.1) * fold).max(0.);
        // Claim the corner *before* the flare. Otherwise a narrow folded
        // handle loses all its rounding during the final frames.
        let wanted = self.corner.min(depth / 2.);
        let curl = self.flare.min(length / 2.).min(depth - wanted);
        Shape {
            start: self.anchor - length / 2.,
            length,
            depth,
            curl,
            corner: wanted.min((length - 2. * curl) / 2.),
        }
    }
    pub fn handle(self) -> Bounds {
        // The visual pill scales with the artwork, its wake margin is in
        // display points. Extra reach along the edge steals unrelated clicks.
        let length = self.folded.0.max(px(90.));
        self.rect(
            self.anchor - length / 2.,
            // A physical camera has no clickable surface. Its wake strip
            // begins immediately below the reserved display inset.
            self.inset,
            length,
            self.folded.1 - self.inset + px(32.),
        )
    }
    pub fn slot(self, index: usize) -> Bounds {
        let along = self.anchor + (index as f64 - self.count as f64 / 2.) * self.spacing;
        self.rect(along, self.inset, self.spacing, self.depth - self.inset)
    }
    pub fn ring_along(self, index: usize) -> f64 {
        let offset = if self.vertical() {
            (px(69.5 - 50.1) - LABEL_GAP - LABEL) / 2.
        } else {
            0.
        };
        self.anchor
            + (index as f64 - (self.count - 1) as f64 / 2.) * self.spacing
            + offset * self.scale
    }
    pub fn ring_center(self, index: usize, shift: f64) -> (f64, f64) {
        let (x, y) = self.point(
            self.ring_along(index),
            (self.depth + self.inset) / 2. - shift,
        );
        (
            x,
            y + if self.vertical() {
                0.
            } else {
                (LABEL_GAP + LABEL) * self.scale / 2.
            },
        )
    }
    pub fn orb(self, leading: bool) -> (f64, f64) {
        let dir = if leading { -1. } else { 1. };
        let end = self.anchor + dir * self.length / 2.;
        if self.inset > 0. {
            let offset = (self.corner + px(89.) * self.scale) / 2_f64.sqrt();
            (
                end + dir * (offset - self.flare - self.corner),
                self.depth - self.corner + offset,
            )
        } else {
            (end, self.flare)
        }
    }
    pub fn control(self, leading: bool, account: bool) -> Bounds {
        let (mut u, v) = self.orb(leading);
        if account {
            u += self.scale * CONTROL_STEP * if leading { -1. } else { 1. };
        }
        let side = self.scale * if account { CONTROL } else { HOT + px(18.) };
        self.rect(u - side / 2., v - side / 2., side, side)
    }
    pub fn over_orb(self, x: f64, y: f64) -> bool {
        let (a, b) = self.stack(x, y);
        let (u, v) = self.orb(self.leading);
        if (u - a).hypot(v - b) <= (HOT + px(18.)) * self.scale / 2. {
            return true;
        }
        if self.inset > 0. {
            let dir = if self.leading { -1. } else { 1. };
            let offset = px(62.) * self.scale / 2_f64.sqrt();
            return (u - dir * offset - a).hypot(v - offset - b) <= HOT * self.scale / 2.;
        }
        false
    }
    pub fn card(self, along: f64, height: f64, shift: f64) -> CardRect {
        let height = height.clamp(1., self.card_height);
        let (length, depth, extent) = if self.vertical() {
            (height, self.card_width, self.frame.height)
        } else {
            (self.card_width, height, self.frame.width)
        };
        let start = (along - length / 2.).clamp(0., (extent - length).max(0.));
        let inward = self.depth + TAIL_GAP + TAIL - shift;
        let margin = (CARD_CORNER + TAIL_WIDTH / 2.).min(length / 2.);
        let base = along.clamp(
            start + margin,
            (start + length - margin).max(start + margin),
        );
        CardRect {
            body: self.rect(start, inward, length, depth),
            bridge: self.rect(start, self.depth, length, inward + depth - self.depth),
            base,
            tip: along,
            inward,
        }
    }
    pub fn page(self, forward: bool, total: usize) -> Option<usize> {
        if forward {
            let next = self.first + self.capacity;
            (next < total).then_some(next)
        } else {
            self.first.checked_sub(self.capacity)
        }
    }
}

impl Bounds {
    pub fn contains_rounded(self, x: f64, y: f64, radius: f64) -> bool {
        if !self.contains(x, y) {
            return false;
        }
        let r = radius.min(self.width / 2.).min(self.height / 2.);
        let dx = (self.x + r - x).max(x - (self.right() - r)).max(0.);
        let dy = (self.y + r - y).max(y - (self.top() - r)).max(0.);
        dx.hypot(dy) <= r
    }
}

impl Layout {
    pub fn ring_band(self, index: usize) -> Bounds {
        self.rect(
            self.ring_along(index) - self.spacing / 2.,
            self.inset,
            self.spacing,
            self.depth - self.inset,
        )
    }

    /// Midpoints belong to the next ring on every edge. Stack coordinates
    /// may have gone through a physical-to-panel roundtrip at a fractional scale.
    pub fn ring_index(self, along: f64) -> Option<usize> {
        let relative = (along - self.ring_along(0)) / self.spacing + 0.5;
        let index = (relative + 1e-10).floor();
        (index >= 0. && index < self.count as f64).then_some(index as usize)
    }
}
