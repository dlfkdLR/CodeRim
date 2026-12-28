//! A measured, top-aligned document. Neither a sliding tail nor a changing
//! clip height reflows the contents; long localized guidance wraps naturally.
use super::*;
use coderim_presentation::notch::{Limit, Session, SessionPhase, percent_pair};
use paint::{Text, arc, color, logo, point, rounded, symbol, white};
use std::collections::BTreeSet;

const PAD: f64 = px(32.);
const GAP: f64 = px(20.);
const GROUP_PAD: f64 = px(16.);
const BAR: f64 = px(10.5);

fn session_cap(budget: f64, used: f64, font: f64) -> usize {
    // Compare the actual threshold, including at an exact row boundary.
    // Subtracting the header then dividing can lose a row to rounding.
    (3..=12)
        .rev()
        .find(|n| used + 62. + f64::from(*n) * (2.6 * font + GAP) <= budget)
        .unwrap_or(3) as usize
}

#[derive(Default, Clone, PartialEq)]
pub(super) struct Disclosure {
    pub all: bool,
    pub folded: BTreeSet<String>,
}

#[derive(PartialEq)]
enum Kind {
    Text(Text),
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
            font: px(18.) / 0.714 * access.text_scale,
            secondary: if access.contrast { 0.95 } else { 0.70 },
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
            side - mark - px(17.) - 14.,
            px(26.) / 0.714 * access.text_scale,
            0.3,
            1.,
        );
        doc.height = doc.height.max(heading + mark);
        doc.item(
            Bounds::new(doc.width - PAD - 10., heading + 3., 10., 10.),
            Kind::Icon("chevron.right"),
        );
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
        if card.plan.is_some() || card.account.is_some() {
            doc.height += GAP;
            let y = doc.height;
            let action = if card.account.is_some() {
                localized(ko, "계정 관리", "Accounts")
            } else {
                ""
            };
            doc.split(card.plan.as_deref().unwrap_or(""), action, PAD, side);
            if let Some(command) = &card.account {
                doc.link(
                    y,
                    PAD,
                    side,
                    &format!("{} · {action}", card.plan.as_deref().unwrap_or(&ring.label)),
                    Intent::Send(command.clone()),
                );
            }
        }
        if let Some(today) = &card.today {
            doc.height += GAP;
            doc.split(
                localized(ko, "오늘 토큰", "Today’s tokens"),
                today,
                PAD,
                side,
            );
        }
        if card.stale
            || card.guidance.is_some()
            || card.measured.is_some()
            || card.limits.is_empty()
        {
            doc.height += GAP;
            let status = if card.refreshing {
                localized(ko, "확인 중…", "Refreshing…")
            } else {
                &ring.state
            };
            doc.split(status, card.measured.as_deref().unwrap_or(""), PAD, side);
            if let Some(guidance) = &card.guidance {
                doc.height += 4.;
                doc.line(guidance, PAD, side, doc.font, 0., 0.93);
            }
        }
        doc.limits(&card.limits, ko);
        if let Some((label, action)) = &card.extra {
            doc.height += GAP;
            let y = doc.height;
            doc.line(label, PAD, side, doc.font, 0.24, 1.);
            doc.link(y, PAD, side, label, Intent::Send(action.clone()));
        }
        doc.sessions(&card.sessions, disclosure, layout.card_height, ko);
        doc.height += GAP;
        doc.rule();
        doc.height += GAP;
        let footer = doc.height;
        let text = localized(ko, "전체 새로고침", "Refresh all");
        doc.item(
            Bounds::new(PAD, footer + 1., 11., 11.),
            Kind::Icon("arrow.clockwise"),
        );
        doc.line(text, PAD + 16., side - 16., doc.font, 0.18, 0.9);
        doc.link(
            footer,
            PAD,
            side,
            text,
            Intent::Send(DesktopAction::Refresh),
        );
        doc.height += PAD;
        doc
    }
    fn interior(&self, indent: f64) -> f64 {
        (self.width - 2. * PAD - indent).max(1.)
    }
    fn item(&mut self, frame: Bounds, kind: Kind) {
        self.items.push(Item { frame, kind });
    }
    fn line(&mut self, s: &str, x: f64, width: f64, size: f64, weight: f64, alpha: f64) {
        if s.is_empty() {
            return;
        }
        let text = Text::new(s, size, weight, &white(alpha), false);
        let height = text.height(width).max(size.ceil());
        self.item(
            Bounds::new(x, self.height, width.max(1.), height),
            Kind::Text(text),
        );
        self.height += height;
    }
    fn split(&mut self, name: &str, detail: &str, x: f64, width: f64) {
        let left = Text::new(name, self.font, 0.17, &white(1.), false);
        let right = Text::new(detail, self.font, 0., &white(self.secondary), true);
        let w = right.size().width.ceil();
        if left.size().width + w + GAP > width {
            self.line(name, x, width, self.font, 0.17, 1.);
            if !name.is_empty() && !detail.is_empty() {
                self.height += 2.;
            }
            self.line(detail, x, width, self.font, 0., self.secondary);
            return;
        }
        let height = left.size().height.max(right.size().height).ceil();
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
    }
    fn link(&mut self, y: f64, x: f64, w: f64, label: &str, intent: Intent) {
        self.links.push(Link {
            frame: Bounds::new(x, y - 3., w, self.height - y + 6.),
            label: label.into(),
            intent,
        });
    }
    fn rule(&mut self) {
        self.item(
            Bounds::new(PAD, self.height, self.interior(0.), px(2.5)),
            Kind::Rule,
        );
        self.height += px(2.5);
    }
    fn limits(&mut self, limits: &[Limit], ko: bool) {
        let mut rest = limits;
        while let Some(limit) = rest.first() {
            let group = limit.group.as_deref();
            let n = rest
                .iter()
                .take_while(|item| item.group.as_deref() == group)
                .count();
            self.height += GAP;
            let mut start = self.height;
            let (x, width) = if let Some(name) = group {
                self.line(name, PAD, self.interior(0.), self.font, 0.25, 1.);
                self.height += px(12.);
                start = self.height;
                self.height += GROUP_PAD;
                (PAD + GROUP_PAD, self.interior(2. * GROUP_PAD))
            } else {
                (PAD, self.interior(0.))
            };
            for (i, w) in rest[..n].iter().enumerate() {
                if i > 0 {
                    self.height += GAP;
                }
                if w.used_percent.is_none() && w.reset.is_none() {
                    let row = self.height;
                    self.split(&w.name, &w.reading, x, width);
                    self.link(
                        row,
                        x,
                        width,
                        &format!("{} · {}", w.name, w.reading),
                        Intent::Read(w.id.clone()),
                    );
                    continue;
                }
                let reset = w
                    .reset
                    .as_ref()
                    .map(|r| format!("{} {r}", localized(ko, "초기화", "Reset")))
                    .unwrap_or_default();
                self.split(&w.name, &reset, x, width);
                if let Some(p) = w.used_percent.filter(|v| v.is_finite() && *v >= 0.) {
                    let row = self.height;
                    self.height += px(16.8);
                    let tint = RingStyle::Usage.color(Some(p), self.accent);
                    self.item(
                        Bounds::new(x, self.height, width, BAR),
                        Kind::Meter((p / 100.).clamp(0., 1.), tint),
                    );
                    self.height += BAR;
                    self.height += px(17.8);
                    let reading = if w.reading.is_empty() {
                        percent_pair(p, ko)
                    } else {
                        w.reading.clone()
                    };
                    let meter = localized(ko, "사용률 막대", "Percent used bar");
                    self.line(&reading, x, width, self.font, 0., 1.);
                    self.link(
                        row,
                        x,
                        width,
                        &format!("{} · {meter} · {reading}", w.name),
                        Intent::Read(w.id.clone()),
                    );
                } else {
                    self.height += px(17.8);
                    let row = self.height;
                    self.line(&w.reading, x, width, self.font, 0., 1.);
                    self.link(
                        row,
                        x,
                        width,
                        &format!("{} · {} · {reset}", w.name, w.reading),
                        Intent::Read(w.id.clone()),
                    );
                }
                if let Some(pace) = &w.pace {
                    self.height += 3.;
                    self.line(pace, x, width, self.font, 0., self.secondary);
                }
            }
            if group.is_some() {
                self.height += GROUP_PAD;
                self.item(
                    Bounds::new(PAD, start, self.interior(0.), self.height - start),
                    Kind::Group,
                );
            }
            rest = &rest[n..];
        }
    }
    fn sessions(&mut self, items: &[Session], display: &Disclosure, budget: f64, ko: bool) {
        if items.is_empty() {
            return;
        }
        self.height += GAP;
        self.rule();
        let cap = session_cap(budget, self.height, self.font);
        let mut hidden = None;
        let mut shown = 0;
        let mut more = 0;
        let mut remote = false;
        for (i, s) in items.iter().enumerate() {
            if hidden.is_some_and(|depth| s.depth > depth) {
                continue;
            }
            hidden = None;
            let has_children = items.get(i + 1).is_some_and(|next| next.depth > s.depth);
            let collapsed = has_children && display.folded.contains(&s.id);
            if collapsed {
                hidden = Some(s.depth);
            }
            if !display.all && shown >= cap {
                more += 1;
                continue;
            }
            if s.remote && !remote {
                remote = true;
                self.height += GAP;
                self.line(
                    localized(ko, "원격 · 상태 미상", "Remote · Unknown"),
                    PAD,
                    self.interior(0.),
                    self.font,
                    0.3,
                    self.secondary,
                );
            }
            shown += 1;
            self.height += GAP;
            let y = self.height;
            let indent = (s.depth.min(5) as f64) * 9.;
            let x = PAD + indent;
            let width = self.interior(indent);
            let pad = if has_children { 15. } else { 0. };
            let title = if s.depth > 0 {
                format!("↳ {}", s.title)
            } else {
                s.title.clone()
            };
            self.line(&title, x + pad, width - pad, self.font, 0.23, 1.);
            if has_children {
                let label = if collapsed {
                    localized(ko, "하위 작업 펼치기", "Expand subtasks")
                } else {
                    localized(ko, "하위 작업 접기", "Collapse subtasks")
                };
                self.item(
                    Bounds::new(x, y + 2., 9., 9.),
                    Kind::Icon(if collapsed {
                        "chevron.right"
                    } else {
                        "chevron.down"
                    }),
                );
                self.link(
                    y,
                    x - 2.,
                    pad + 1.,
                    &format!("{label} · {}", s.title),
                    Intent::Family(s.id.clone()),
                );
            }
            self.height += px(10.);
            let status = if s.phase == SessionPhase::Unknown {
                0.
            } else {
                px(28.)
            };
            if status > 0. {
                self.item(
                    Bounds::new(x + pad, self.height + 3., px(17.), px(17.)),
                    Kind::Status(s.phase),
                );
            }
            self.line(
                &s.detail,
                x + pad + status,
                width - pad - status,
                self.font,
                0.,
                self.secondary,
            );
            let action = s
                .action
                .clone()
                .map(Intent::Send)
                .unwrap_or_else(|| Intent::Read(s.id.clone()));
            self.link(
                y,
                x + pad,
                width - pad,
                &format!("{} · {}", s.title, s.detail),
                action,
            );
        }
        if more > 0 || display.all {
            self.height += GAP;
            let y = self.height;
            let title = if display.all {
                localized(ko, "세션 접기", "Show fewer sessions").to_owned()
            } else if ko {
                format!("세션 {more}개 더 보기")
            } else {
                format!("Show {more} more sessions")
            };
            self.line(&title, PAD, self.interior(0.), self.font, 0.24, 1.);
            self.link(y, PAD, self.interior(0.), &title, Intent::More);
        }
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
                                width: (r.width * amount).max(BAR).min(r.width),
                                ..r
                            },
                            BAR / 2.,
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

#[test]
fn row_budget_respects_one_ulp_and_invalid_inputs() {
    let mut cases = 0;
    for windows in [0, 1, 2, 4, 10] {
        for groups in [0, 1, 2, 5] {
            for flags in 0_u32..8 {
                let font = px(18.) / 0.714 * (1. + f64::from(flags % 3) * 0.25);
                let used = 2. * PAD
                    + f64::from(windows * 2 + groups) * font
                    + f64::from(flags.count_ones()) * GAP;
                for n in 1..=12 {
                    let threshold = used + 62. + f64::from(n) * (2.6 * font + GAP);
                    for (budget, cap) in [
                        (threshold.next_down(), n - 1),
                        (threshold, n),
                        (threshold.next_up(), n),
                    ] {
                        assert_eq!(session_cap(budget, used, font), cap.max(3) as usize);
                        cases += 1;
                    }
                }
                for (budget, cap) in [(-1., 3), (0., 3), (f64::NAN, 3), (f64::INFINITY, 12)] {
                    assert_eq!(session_cap(budget, used, font), cap);
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 6400);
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
        let ring = &model.rings[layout.first + index];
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
        let ring = &model.rings[layout.first + index];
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
    pub fn scroll_by(&mut self, delta: f64) -> bool {
        let old = self.scroll;
        self.scroll =
            (self.scroll + delta).clamp(0., (self.content.height - self.height.target()).max(0.));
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
            let excess = self.content.height - self.height.target();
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
