//! A frame's paint damage includes asymmetric label padding. The input
//! boundaries instead follow the midpoints of the exposed ring centers.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::native) enum Area {
    Handle,
    Ring(usize),
    Orb,
    Account,
    Card(usize),
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(in crate::native) struct Hit {
    pub area: Option<Area>,
    pub body: bool,
    pub controls: bool,
    pub card: bool,
    pub inside: bool,
    pub accepts: bool,
}

#[derive(Clone, Copy)]
pub(super) struct RingFrame {
    pub center: (f64, f64),
    pub show: f64,
    pub bounds: Option<Bounds>,
}

pub(super) struct Frame {
    pub shape: Shape,
    pub stack: Layout,
    pub rings: Vec<RingFrame>,
    pub orb: Option<Bounds>,
    pub account: Option<Bounds>,
    pub control_shift: f64,
    pub account_center: (f64, f64),
}

impl Frame {
    pub fn new(p: Layout) -> Self {
        Self {
            shape: p.shape(f64::from(p.open)),
            stack: p,
            rings: vec![],
            orb: None,
            account: None,
            control_shift: 0.,
            account_center: p.control(p.leading, true).mid(),
        }
    }
}

fn centered((x, y): (f64, f64), size: Bounds) -> Bounds {
    Bounds::new(
        x - size.width / 2.,
        y - size.height / 2.,
        size.width,
        size.height,
    )
}

impl Drawing {
    pub(super) fn sample_geometry(&mut self) {
        let (p, t) = (self.layout, self.time);
        let shape = p.shape(self.fold.value(t));
        let mut stack = p;
        if !self.cells.is_empty() {
            stack.anchor += (p.length - shape.length) / 2.;
        }
        let end = self.clickable_end();
        let frame = &mut self.frame;
        frame.shape = shape;
        frame.stack = stack;
        frame.rings.clear();
        // The inverse flare is curved. Its bounding box includes the outer
        // lip at the bezel, while hit() uses the exact path at each depth.
        let clip = p.rect(
            shape.start,
            p.inset,
            shape.length,
            (shape.depth - p.inset).max(0.),
        );
        for i in 0..p.count {
            let show = self
                .cells
                .get(i)
                .map_or_else(|| self.fold.unit(t), |c| c.show.unit(t));
            let shift = if self.cells.is_empty() {
                0.
            } else {
                px(28.) * stack.scale * (1. - show)
            };
            let center = stack.ring_center(i, shift);
            let (along, inward) = p.stack(center.0, center.1);
            let bounds =
                if p.open && show > 0.35 && inward >= p.inset && shape.contains(along, inward) {
                    stack.ring_band(i).intersection(clip)
                } else {
                    None
                };
            frame.rings.push(RingFrame {
                center,
                show,
                bounds,
            });
        }
        let (u, v) = p.orb(p.leading);
        let shift = px(24.) * (1. - self.relocation.unit(t));
        frame.control_shift = shift;
        frame.orb = end.then(|| centered(p.point(u, v + shift), p.control(p.leading, false)));
        let size = p.control(p.leading, true);
        let (x, y) = size.mid();
        let account = self.account.unit(t);
        let dir = if p.leading { -1. } else { 1. };
        frame.account_center = p.point(p.stack(x, y).0 - dir * px(24.) * (1. - account), v + shift);
        frame.account =
            (end && self.controls && account > 0.45).then(|| centered(frame.account_center, size));
    }

    pub(super) fn bounds_for(&self, area: Area) -> Option<Bounds> {
        if !self.interactive {
            return None;
        }
        match area {
            Area::Handle => (!self.layout.open).then(|| self.layout.handle()),
            Area::Ring(i) => self.frame.rings.get(i)?.bounds,
            Area::Orb => self.frame.orb,
            Area::Account => self.frame.account,
            Area::Card(i) => self.card.as_ref()?.link_frame(i, self.layout, self.time),
        }
    }

    pub(in crate::native) fn hit(&self, point: NSPoint) -> Hit {
        if !self.interactive {
            return Hit::default();
        }
        let (x, y) = (point.x, point.y);
        let (p, t) = (self.layout, self.time);
        let (u, v) = p.stack(x, y);
        let frame = &self.frame;
        let body = frame.shape.contains(u, v) && v >= p.inset;
        if !p.open {
            let inside = p.handle().contains(x, y);
            return Hit {
                area: (inside && body).then_some(Area::Handle),
                inside,
                body,
                accepts: inside && body,
                ..Hit::default()
            };
        }
        if let Some(card) = &self.card
            && card.hit(p, t, x, y)
        {
            let accepts = card.frame(p, t).body.contains_rounded(x, y, CARD_CORNER);
            let area = accepts
                .then(|| {
                    (0..card.content.links.len())
                        .find(|&i| card.link_frame(i, p, t).is_some_and(|r| r.contains(x, y)))
                })
                .flatten()
                .map(Area::Card);
            return Hit {
                area,
                card: true,
                inside: true,
                accepts,
                ..Hit::default()
            };
        }
        let (ox, oy) = p.point(u, v - frame.control_shift);
        let orb = frame.orb.is_some() && p.over_orb(ox, oy);
        let account = frame
            .account
            .is_some_and(|r| r.contains_rounded(x, y, r.width / 2.));
        // Crossing the link from the gear keeps it open. An unexposed
        // account button cannot accept a press via the backing surface.
        let controls = orb
            || account
            || (self.controls
                && frame
                    .orb
                    .is_some_and(|r| r.union(p.control(p.leading, true)).contains(x, y)));
        let area = if account {
            Some(Area::Account)
        } else if orb {
            Some(Area::Orb)
        } else if body {
            frame
                .stack
                .ring_index(u)
                .filter(|&i| {
                    frame
                        .rings
                        .get(i)
                        .and_then(|c| c.bounds)
                        .is_some_and(|r| r.inset(-1e-8, -1e-8).contains(x, y))
                })
                .map(Area::Ring)
        } else {
            None
        };
        Hit {
            area,
            body,
            controls,
            card: false,
            inside: body || controls || p.handle().contains(x, y),
            accepts: body || orb || account,
        }
    }
}
