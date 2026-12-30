//! A measured, top-aligned document. Neither a sliding tail nor a changing
//! clip height reflows the contents; long localized guidance wraps naturally.
use super::*;
use coderim_presentation::notch::SessionPhase;
use paint::{Text, arc, color, logo, point, rounded, symbol, white};
use std::collections::BTreeSet;

mod readings;
mod sessions;

const PAD: f64 = px(32.);
const GAP: f64 = px(20.);
const BAR: f64 = px(10.5);
const ARROW_SPACE: f64 = 15.;
pub(super) const BODY_FONT: f64 = 11.;

#[derive(Default, Clone, PartialEq)]
pub(super) struct Disclosure {
    pub all: bool,
    pub folded: BTreeSet<String>,
}

#[derive(PartialEq)]
enum Kind {
    Text(Text),
    Total(Text),
    Group,
    Rule,
    Meter(f64, [u8; 3]),
    Status(SessionPhase),
    Logo(String),
    Icon(&'static str),
}
struct Item {
    frame: Bounds,
    kind: Kind,
}
pub(super) struct Link {
    pub frame: Bounds,
    pub label: String,
    pub intent: Intent,
}
pub(super) struct Content {
    items: Vec<Item>,
    pub links: Vec<Link>,
    pub height: f64,
    width: f64,
    font: f64,
    secondary: f64,
    accent: [u8; 3],
}
fn placed(local: Bounds, body: Bounds, scroll: f64) -> Bounds {
    Bounds::new(
        body.x + local.x,
        body.top() - local.top() + scroll,
        local.width,
        local.height,
    )
}
impl Content {
    // A new time or count occasionally changes wrapping. Keep the original
    // measured runs when their content and positions still agree, and
    // invalidate only the old and new bounds of changed rows.
    fn reuse_rows(&mut self, old: Self, body: Bounds, scroll: f64) -> Option<Vec<Bounds>> {
        if self.height != old.height || self.items.len() != old.items.len() {
            return None;
        }
        let mut dirty = Vec::new();
        for (new, previous) in self.items.iter_mut().zip(old.items) {
            if new.frame == previous.frame && new.kind == previous.kind {
                new.kind = previous.kind;
                continue;
            }
            let row = placed(new.frame.union(previous.frame), body, scroll).inset(-1., -1.);
            if let Some(rect) = row.intersection(body) {
                dirty.push(rect);
            }
        }
        Some(dirty)
    }

    pub fn new(
        layout: Layout,
        model: &DesktopState,
        ring: &Ring,
        disclosure: &Disclosure,
        access: Access,
    ) -> Self {
        let ko = model.ko;
        let card = &ring.card;
        let mut doc = Self {
            items: vec![],
            links: vec![],
            height: PAD,
            width: layout.card_width,
            font: BODY_FONT * access.text_scale,
            secondary: if access.contrast { 0.95 } else { 0.74 },
            accent: model.accent.rgb(),
        };
        let heading = doc.height;
        let mark = px(46.);
        let side = doc.interior(0.);
        doc.item(
            Bounds::new(PAD, heading, mark, mark),
            Kind::Logo(ring.id.clone()),
        );
        doc.line(
            &ring.label,
            PAD + mark + px(17.),
            side - mark - px(17.) - ARROW_SPACE,
            px(26.) / 0.714 * access.text_scale,
            0.3,
            1.,
        );
        doc.height = doc.height.max(heading + mark);
        doc.arrow(heading, "chevron.right");
        doc.link(
            heading,
            PAD,
            side,
            &format!(
                "{} · {}",
                ring.label,
                localized(ko, "제공업체 상세", "Provider details")
            ),
            Intent::Send(DesktopAction::SelectProvider(ring.id.clone())),
        );
        doc.readings(ring, ko);
        doc.sessions_and_footer(&card.sessions, disclosure, layout.card_height, ko);
        doc
    }
    fn footer(&mut self, ko: bool) {
        self.section();
        let footer = self.height;
        let side = self.interior(0.);
        let text = localized(ko, "전체 새로고침", "Refresh all");
        self.line(text, PAD + 17., side - 17., self.font, 0.18, 0.9);
        self.item(
            Bounds::new(PAD, (footer + self.height - 12.) / 2., 12., 12.),
            Kind::Icon("arrow.clockwise"),
        );
        self.link(
            footer,
            PAD,
            side,
            text,
            Intent::Send(DesktopAction::Refresh),
        );
        self.height += PAD;
    }
    fn interior(&self, indent: f64) -> f64 {
        (self.width - 2. * PAD - indent).max(1.)
    }
    fn item(&mut self, frame: Bounds, kind: Kind) {
        self.items.push(Item { frame, kind });
    }
    fn arrow(&mut self, y: f64, symbol: &'static str) {
        self.item(
            Bounds::new(
                self.width - PAD - 10.,
                (y + self.height - 10.) / 2.,
                10.,
                10.,
            ),
            Kind::Icon(symbol),
        );
    }
    fn line(&mut self, s: &str, x: f64, width: f64, size: f64, weight: f64, alpha: f64) {
        if s.is_empty() {
            return;
        }
        let numeric = s.bytes().any(|b| b.is_ascii_digit());
        let text = Text::new(s, size, weight, &white(alpha), numeric);
        let height = text.height(width).max(size.ceil()).max(14.);
        self.item(
            Bounds::new(x, self.height, width.max(1.), height),
            Kind::Text(text),
        );
        self.height += height;
    }
    fn split(&mut self, name: &str, detail: &str, x: f64, width: f64, alpha: f64) {
        if !self.try_split(name, detail, x, width, alpha) {
            self.line(name, x, width, self.font, 0.17, 1.);
            if !name.is_empty() && !detail.is_empty() {
                self.height += 2.;
            }
            self.line(detail, x, width, self.font, 0., alpha);
        }
    }
    fn try_split(&mut self, name: &str, detail: &str, x: f64, width: f64, alpha: f64) -> bool {
        let left = Text::new(name, self.font, 0.17, &white(1.), false);
        let right = Text::new(detail, self.font, 0., &white(alpha), true);
        let w = right.size().width.ceil();
        if left.size().width + w + GAP > width {
            return false;
        }
        let height = left.height(width - w).max(right.height(w)).max(14.);
        if !name.is_empty() {
            self.item(
                Bounds::new(x, self.height, width - w, height),
                Kind::Text(left),
            );
        }
        if !detail.is_empty() {
            self.item(
                Bounds::new(x + width - w, self.height, w, height),
                Kind::Text(right),
            );
        }
        self.height += height;
        true
    }
    fn link(&mut self, y: f64, x: f64, w: f64, label: &str, intent: Intent) {
        // Subtracting two fractional document positions across a power of
        // two can leave an exact 14pt row one ULP short of a 20pt target.
        let height = (self.height - y + 6.).max(20.);
        self.links.push(Link {
            frame: Bounds::new(x, y - 3., w, height),
            label: label.into(),
            intent,
        });
    }
    fn section(&mut self) {
        self.height += GAP;
        self.item(
            Bounds::new(PAD, self.height, self.interior(0.), px(2.5)),
            Kind::Rule,
        );
        self.height += px(2.5) + GAP;
    }
    fn draw(
        &self,
        mtm: MainThreadMarker,
        body: Bounds,
        scroll: f64,
        elapsed: Option<f64>,
        dirty: Bounds,
    ) {
        let Some(visible) = body.intersection(dirty) else {
            return;
        };
        for item in &self.items {
            let r = placed(item.frame, body, scroll);
            if r.intersection(visible).is_none() {
                continue;
            }
            match &item.kind {
                Kind::Text(t) => t.draw(r),
                Kind::Total(t) => {
                    let (x, y) = r.mid();
                    t.centered(x, y, r.width);
                }
                Kind::Logo(id) => logo(mtm, id, point(r.mid()), r.width),
                Kind::Icon(id) => symbol(id, point(r.mid()), r.width, 0.),
                Kind::Group => {
                    white(0.28).setStroke();
                    let path = rounded(r, px(20.));
                    path.setLineWidth(px(1.5));
                    path.stroke();
                }
                Kind::Rule => {
                    white(0.21).setFill();
                    NSBezierPath::fillRect(r.into());
                }
                Kind::Meter(amount, tint) => {
                    NSColor::colorWithWhite_alpha(45. / 255., 1.).setFill();
                    rounded(r, BAR / 2.).fill();
                    if *amount > 0. {
                        color(*tint).setFill();
                        rounded(
                            Bounds {
                                width: r.width * amount,
                                ..r
                            },
                            (r.width * amount).min(BAR) / 2.,
                        )
                        .fill();
                    }
                }
                Kind::Status(phase) => {
                    if let Some(a) = phase.arc(elapsed) {
                        arc(
                            point(r.mid()),
                            r.width / 2.,
                            px(3.4),
                            a.start,
                            a.sweep,
                            &color(a.color),
                            None,
                        );
                    }
                }
            }
        }
    }
}

pub(super) struct Tooltip {
    pub id: String,
    pub content: Content,
    old: Option<(Content, f64)>,
    pub along: Motion,
    height: Motion,
    show: Motion,
    offset: Motion,
    fade: Motion,
    pub scroll: f64,
    pub disclosure: Disclosure,
}
impl Tooltip {
    pub fn new(layout: Layout, model: &DesktopState, index: usize, access: Access, t: f64) -> Self {
        let ring = model
            .notch_rings()
            .nth(layout.first + index)
            .expect("visible card ring");
        let disclosure = Disclosure::default();
        let content = Content::new(layout, model, ring, &disclosure, access);
        let mut show = Motion::at(0.);
        show.set(t, 1., motion::CARD, 0., access.reduce);
        let mut offset = Motion::at(0.);
        offset.set(t, 1., motion::ENTER_OFFSET, 0., access.reduce);
        Self {
            id: ring.id.clone(),
            height: Motion::at(content.height.min(layout.card_height)),
            content,
            old: None,
            along: Motion::at(layout.ring_along(index)),
            show,
            offset,
            fade: Motion::at(1.),
            scroll: 0.,
            disclosure,
        }
    }
    pub fn update(
        &mut self,
        layout: Layout,
        model: &DesktopState,
        index: usize,
        access: Access,
        t: f64,
        changed: bool,
    ) -> Option<Vec<Bounds>> {
        let ring = model
            .notch_rings()
            .nth(layout.first + index)
            .expect("visible card ring");
        let switched = self.id != ring.id;
        let stable = self.presented() && !self.moving(t) && !switched;
        let mut dirty = stable.then(Vec::new);
        self.show.set(t, 1., motion::CARD, 0., access.reduce);
        self.offset
            .set(t, 1., motion::ENTER_OFFSET, 0., access.reduce);
        self.along.set(
            t,
            layout.ring_along(index),
            motion::GLIDE,
            0.,
            access.reduce,
        );
        if switched {
            self.id.clone_from(&ring.id);
            self.disclosure = Disclosure::default();
        }
        if changed || switched {
            let content = Content::new(layout, model, ring, &self.disclosure, access);
            let old = std::mem::replace(&mut self.content, content);
            if switched {
                self.old = (!access.reduce).then_some((old, self.scroll));
                self.scroll = 0.;
                self.fade = Motion::at(0.);
            } else if stable {
                let body = self.frame(layout, t).body;
                dirty = self.content.reuse_rows(old, body, self.scroll);
            }
        }
        self.fade.set(t, 1., motion::CROSSFADE, 0., access.reduce);
        self.height.set(
            t,
            self.content.height.min(layout.card_height),
            motion::GLIDE,
            0.,
            access.reduce,
        );
        self.scroll_by(0.);
        if access.reduce {
            self.old = None;
        }
        dirty.filter(|_| !self.moving(t))
    }
    pub fn dismiss(&mut self, t: f64, reduce: bool) {
        self.show.set(t, 0., motion::DISMISS, 0., reduce);
        self.offset.set(t, 0., motion::EXIT_OFFSET, 0., reduce);
    }
    pub(super) fn stop_motion(&mut self) {
        settle(&mut [
            &mut self.along,
            &mut self.height,
            &mut self.show,
            &mut self.offset,
            &mut self.fade,
        ]);
        self.old = None;
        self.scroll_by(0.);
    }
    pub fn presented(&self) -> bool {
        self.show.target() > 0.
    }
    pub fn done(&self, t: f64) -> bool {
        !self.presented() && !self.show.active(t)
    }
    pub fn advance(&mut self, t: f64) {
        if !self.fade.active(t) {
            self.old = None;
        }
    }
    pub fn frame(&self, p: Layout, t: f64) -> CardRect {
        p.card(
            self.along.value(t),
            self.height.value(t),
            px(24.) * (1. - self.offset.unit(t)),
        )
    }
    pub fn hit(&self, p: Layout, t: f64, x: f64, y: f64) -> bool {
        if !self.presented() {
            return false;
        }
        let frame = self.frame(p, t);
        let (_, depth) = p.stack(x, y);
        frame.body.contains_rounded(x, y, CARD_CORNER)
            || (depth < frame.inward && frame.bridge.contains(x, y))
    }
    pub fn link_frame(&self, index: usize, p: Layout, t: f64) -> Option<Bounds> {
        if !self.presented() || self.show.unit(t) < 0.4 || self.fade.unit(t) < 0.4 {
            return None;
        }
        let body = self.frame(p, t).body;
        let local = self.content.links.get(index)?.frame;
        placed(local, body, self.scroll).intersection(body.inset(0., 3.))
    }
    fn scroll_limit(&self) -> f64 {
        (self.content.height - self.height.target()).max(0.)
    }
    pub fn scroll_directions(&self, id: &str) -> [bool; 2] {
        if !self.presented() || self.id != id {
            return [false; 2];
        }
        [self.scroll > 0., self.scroll < self.scroll_limit()]
    }
    pub fn scroll_by(&mut self, delta: f64) -> bool {
        if !delta.is_finite() {
            return false;
        }
        let old = self.scroll;
        self.scroll = (self.scroll + delta).clamp(0., self.scroll_limit());
        self.scroll != old
    }
    pub fn moving(&self, t: f64) -> bool {
        [self.along, self.height, self.show, self.offset, self.fade]
            .iter()
            .any(|v| v.active(t))
    }
    pub fn has_spinner(&self, p: Layout, t: f64) -> bool {
        self.spinners(p, t).next().is_some()
    }
    pub fn spinners(&self, p: Layout, t: f64) -> impl Iterator<Item = Bounds> {
        let body = self.frame(p, t).body;
        self.content.items.iter().filter_map(move |i| {
            if !matches!(i.kind, Kind::Status(SessionPhase::Working)) {
                return None;
            }
            placed(i.frame, body, self.scroll)
                .inset(-2., -2.)
                .intersection(body)
        })
    }
    pub fn draw(&self, mtm: MainThreadMarker, p: Layout, t: f64, access: Access, dirty: Bounds) {
        let frame = self.frame(p, t);
        let body = frame.body;
        let show = self.show.unit(t);
        let path = rounded(body, CARD_CORNER);
        let tail = NSBezierPath::bezierPath();
        let (a, b, v) = (frame.base, frame.tip, frame.inward);
        let pt = |u: f64, w: f64| point(p.point(u, w));
        let (half, k) = (TAIL_WIDTH / 2., TAIL_WIDTH * 0.26);
        tail.moveToPoint(pt(a - half, v + 0.5));
        tail.curveToPoint_controlPoint1_controlPoint2(
            pt(b, v - TAIL),
            pt(a - half / 2., v),
            pt(b - k, v - TAIL * 0.66),
        );
        tail.curveToPoint_controlPoint1_controlPoint2(
            pt(a + half, v + 0.5),
            pt(b + k, v - TAIL * 0.66),
            pt(a + half / 2., v),
        );
        tail.closePath();
        paint::paint(show, |_| {
            NSColor::blackColor().setFill();
            tail.fill();
            path.fill();
            if access.contrast || access.opaque {
                white(0.45).setStroke();
                path.setLineWidth(1.);
                path.stroke();
            }
        });
        let elapsed = (!access.reduce).then_some(t);
        let fade = self.fade.unit(t);
        if let Some((old, offset)) = &self.old {
            paint::paint(show * (1. - fade), |_| {
                path.addClip();
                old.draw(mtm, body, *offset, elapsed, dirty);
            });
        }
        paint::paint(show * fade, |_| {
            path.addClip();
            self.content.draw(mtm, body, self.scroll, elapsed, dirty);
            let excess = self.scroll_limit();
            if excess > 0. {
                let thumb = ((body.height - 24.) * body.height / self.content.height).max(12.);
                let y =
                    body.top() - 12. - thumb - (body.height - 24. - thumb) * self.scroll / excess;
                white(0.53).setFill();
                rounded(Bounds::new(body.right() - 5., y, 2., thumb), 1.).fill();
            }
        });
    }
}

#[test]
fn scroll_actions_follow_the_presented_service_and_the_real_scroll_limit() {
    let mut tip = Tooltip {
        id: "codex".into(),
        content: Content {
            items: vec![],
            links: vec![],
            height: 320.,
            width: 200.,
            font: BODY_FONT,
            secondary: 0.74,
            accent: [0; 3],
        },
        old: None,
        along: Motion::at(0.),
        height: Motion::at(180.),
        show: Motion::at(1.),
        offset: Motion::at(1.),
        fade: Motion::at(1.),
        scroll: 0.,
        disclosure: Disclosure::default(),
    };
    assert_eq!(tip.scroll_directions("claude"), [false, false]);
    assert_eq!(tip.scroll_directions("codex"), [false, true]);
    assert!(!tip.scroll_by(-5.));
    assert!(tip.scroll_by(35.));
    assert_eq!(tip.scroll_directions("codex"), [true, true]);
    assert!(tip.scroll_by(500.));
    assert_eq!(tip.scroll_directions("codex"), [true, false]);
    assert!(!tip.scroll_by(1.));
    tip.content.height = 120.;
    assert!(tip.scroll_by(0.));
    assert_eq!(tip.scroll_directions("codex"), [false, false]);
    tip.content.height = 320.;
    tip.dismiss(1., false);
    assert_eq!(tip.scroll_directions("codex"), [false, false]);
}
