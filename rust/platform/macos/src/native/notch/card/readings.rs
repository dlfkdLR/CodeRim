//! Local totals and provider quotas have different scopes. Their links use
//! the same read-only, provider-specific destinations as the desktop widget.
use super::*;
use coderim_presentation::{
    notch::{Limit, LimitKind, LimitVisibility, percent_pair},
    widget::{Page, Route},
};

const GROUP_PAD: f64 = px(16.);

fn usage_link(provider: &str, page: Page) -> Option<Intent> {
    matches!(provider, "codex" | "claude").then(|| {
        Intent::Send(DesktopAction::OpenWidget(Route {
            page,
            provider: provider.to_owned(),
        }))
    })
}

// Before a newly detected service reports tokens, there is no Today row
// to open. Its overview explains how to get the first local reading.
fn usage_heading(ring: &Ring, ko: bool) -> Option<(&'static str, Intent)> {
    let card = &ring.card;
    let (title, page) = if !card.limits.is_empty() {
        (localized(ko, "계정 한도", "Account limits"), Page::Limits)
    } else if card.today.is_none() && card.refresh.is_some() {
        (localized(ko, "사용량 보기", "View usage"), Page::Overview)
    } else {
        return None;
    };
    Some((title, usage_link(&ring.id, page)?))
}

fn current(limit: &Limit, incomplete: bool) -> bool {
    !incomplete && limit.visibility == LimitVisibility::Reported
}

/// Use the same remaining-quota thresholds as Usage. Neither the ring's
/// palette nor its Used/Remaining preference identifies a warning.
fn notice(limit: &Limit, incomplete: bool, ko: bool) -> &'static str {
    if limit.kind == LimitKind::ResetCredit {
        return localized(ko, "조회 전용", "Read only");
    }
    if !current(limit, incomplete) {
        return "";
    }
    match limit.used_percent.filter(|v| v.is_finite()) {
        Some(used) if used >= 90. => localized(ko, "위험", "Critical"),
        Some(used) if used >= 75. => localized(ko, "낮음", "Low"),
        _ => "",
    }
}

impl Content {
    pub(super) fn readings(&mut self, ring: &Ring, ko: bool) {
        let card = &ring.card;
        let side = self.interior(0.);
        let plan = card
            .plan
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(command) = &card.account {
            self.height += GAP;
            let y = self.height;
            let name = plan.unwrap_or(localized(ko, "계정", "Account"));
            let action = if plan.is_some() {
                localized(ko, "계정 관리", "Accounts")
            } else {
                localized(ko, "관리", "Manage")
            };
            self.split(name, action, PAD, side - ARROW_SPACE, self.secondary);
            self.arrow(y, "chevron.right");
            self.link(
                y,
                PAD,
                side,
                &format!("{} · {action}", plan.unwrap_or(&ring.label)),
                Intent::Send(command.clone()),
            );
        } else if let Some(name) = plan {
            self.height += GAP;
            let y = self.height;
            self.line(name, PAD, side, self.font, 0., self.secondary);
            self.link(y, PAD, side, name, Intent::Read("plan".into()));
        }
        if let Some(value) = &card.today {
            self.height += GAP;
            self.today(ring, value, ko);
        }
        if let Some((title, action)) = usage_heading(ring, ko) {
            self.section();
            let y = self.height;
            self.line(title, PAD, side - ARROW_SPACE, self.font + 1., 0.28, 1.);
            self.arrow(y, "chevron.right");
            self.link(y, PAD, side, &format!("{} · {title}", ring.label), action);
        }
        let incomplete = card.stale || card.partial;
        if incomplete
            || card.refreshing
            || card.guidance.is_some()
            || card.measured.is_some()
            || card.limits.is_empty()
        {
            self.height += GAP;
            let y = self.height;
            let updating = localized(ko, "확인 중…", "Refreshing…");
            let status = match (card.refreshing, incomplete) {
                (true, true) => format!("{} · {updating}", ring.state),
                (true, false) => updating.to_owned(),
                _ => ring.state.clone(),
            };
            let time = card.measured.as_deref().unwrap_or("");
            self.split(&status, time, PAD, side, self.secondary);
            let guidance = card.guidance.as_deref().unwrap_or("");
            if !guidance.is_empty() {
                self.height += 4.;
                self.line(guidance, PAD, side, self.font, 0., 0.93);
            }
            let label = [status.as_str(), time, guidance]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            if !label.is_empty() {
                self.link(y, PAD, side, &label, Intent::Read("status".into()));
            }
        }
        self.limits(&card.limits, incomplete, ko);
        if let Some((label, action)) = &card.extra {
            self.height += GAP;
            let y = self.height;
            self.line(label, PAD, side, self.font, 0.24, 1.);
            self.link(y, PAD, side, label, Intent::Send(action.clone()));
        }
    }

    fn today(&mut self, ring: &Ring, value: &str, ko: bool) {
        let y = self.height;
        let action = usage_link(&ring.id, Page::Overview);
        let width = self.interior(if action.is_some() { ARROW_SPACE } else { 0. });
        let caption = localized(ko, "오늘 토큰", "Today’s tokens");
        let scope = localized(ko, "이 Mac", "This Mac");
        let font = self.font * 17. / BODY_FONT;
        let number = Text::new(value, font, 0.3, &white(1.), true);
        let number_width = number.size().width.ceil() + 1.;
        let labels = width - number_width - GAP;
        let fits = [caption, scope].iter().all(|text| {
            Text::new(text, self.font, 0.17, &white(1.), false)
                .size()
                .width
                .ceil()
                <= labels
        });
        if fits {
            self.line(caption, PAD, labels, self.font, 0.17, 1.);
            self.line(scope, PAD, labels, self.font, 0., self.secondary);
            let height = number.size().height.ceil();
            self.height = self.height.max(y + height);
            self.item(
                Bounds::new(
                    PAD + width - number_width,
                    (self.height + y - height) / 2.,
                    number_width,
                    height,
                ),
                Kind::Total(number),
            );
        } else {
            // A long full-precision count or freshness qualifier gets its
            // own measured line, preserving the user's number format.
            self.line(
                &format!("{caption} · {scope}"),
                PAD,
                width,
                self.font,
                0.17,
                1.,
            );
            // Draw a single number as one run. Asking AppKit to reflow a
            // resized font can wrap the last digit because of font hinting.
            let scale = (width / number_width).min(1.);
            if font * scale >= BODY_FONT {
                let height = (number.size().height * scale).ceil();
                self.item(
                    Bounds::new(PAD, self.height, number_width.min(width), height),
                    Kind::Total(number),
                );
                self.height += height;
            } else {
                self.line(value, PAD, width, self.font, 0.3, 1.);
            }
        }
        let exact = ring.card.accessible_today();
        let mut label = format!(
            "{caption} · {scope} · {}",
            exact.as_deref().unwrap_or(value)
        );
        if action.is_some() {
            self.arrow(y, "chevron.right");
            label.push_str(&format!(
                " · {} · {}",
                ring.label,
                localized(ko, "사용량 개요", "Usage overview"),
            ));
        }
        self.link(
            y,
            PAD,
            self.interior(0.),
            &label,
            action.unwrap_or_else(|| Intent::Read("today".into())),
        );
    }

    fn limits(&mut self, mut rest: &[Limit], incomplete: bool, ko: bool) {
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
                self.limit(w, x, width, incomplete, ko);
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

    fn limit(&mut self, w: &Limit, x: f64, width: f64, incomplete: bool, ko: bool) {
        let row = self.height;
        let used = w.used_percent.filter(|v| v.is_finite() && *v >= 0.);
        let reading = if !w.reading.is_empty() {
            w.reading.clone()
        } else if let Some(p) = used {
            percent_pair(p, ko)
        } else {
            localized(ko, "미보고", "Not reported").to_owned()
        };
        self.split(&w.name, &reading, x, width, 1.);
        let mut meter = "";
        if let Some(p) = used {
            meter = localized(ko, "사용률 막대", "Percent used bar");
            self.height += 4.;
            // Preserve the measured amount. Match the Usage dashboard's
            // neutral track for incomplete and last-known readings.
            let tint = if current(w, incomplete) {
                RingStyle::Usage.color(Some(p), self.accent)
            } else {
                [(self.secondary * 255.).round() as u8; 3]
            };
            self.item(
                Bounds::new(x, self.height, width, BAR),
                Kind::Meter((p / 100.).clamp(0., 1.), tint),
            );
            self.height += BAR;
        }
        let reset = w
            .reset
            .as_ref()
            .map(|r| format!("{} {r}", localized(ko, "초기화", "Reset")))
            .unwrap_or_default();
        let note = notice(w, incomplete, ko);
        if !reset.is_empty() || !note.is_empty() {
            self.height += 3.;
            if note.is_empty() {
                self.line(&reset, x, width, self.font, 0., self.secondary);
            } else {
                self.split(note, &reset, x, width, self.secondary);
            }
        }
        if let Some(pace) = &w.pace {
            self.height += 3.;
            self.line(pace, x, width, self.font, 0., self.secondary);
        }
        let label = [
            w.group.as_deref().unwrap_or(""),
            &w.name,
            meter,
            &reading,
            note,
            &reset,
            w.pace.as_deref().unwrap_or(""),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        self.link(row, x, width, &label, Intent::Read(w.id.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_links_preserve_the_requested_provider_and_destination() {
        for page in [Page::Overview, Page::Limits] {
            for provider in ["codex", "claude"] {
                assert!(matches!(
                    usage_link(provider, page),
                    Some(Intent::Send(DesktopAction::OpenWidget(route)))
                        if route.page == page && route.provider == provider
                ));
            }
            for id in ["", "ollama-local", "opencode", "codex/claude"] {
                assert!(usage_link(id, page).is_none());
            }
        }
    }

    #[test]
    fn empty_local_cards_keep_one_usage_route_until_the_first_reading() {
        for (provider, ko, title) in [
            ("codex", false, "View usage"),
            ("claude", true, "사용량 보기"),
        ] {
            let mut ring = DesktopState::sample().rings.remove(0);
            ring.id = provider.into();
            ring.card.today = None;
            assert!(matches!(
                usage_heading(&ring, ko),
                Some((_, Intent::Send(DesktopAction::OpenWidget(route))))
                    if route.page == Page::Limits && route.provider == provider
            ));
            ring.used_percent = None;
            ring.card.limits.clear();
            assert!(matches!(
                usage_heading(&ring, ko),
                Some((label, Intent::Send(DesktopAction::OpenWidget(route))))
                    if label == title && route.page == Page::Overview && route.provider == provider
            ));
            ring.card.today = Some("0".into());
            assert!(usage_heading(&ring, ko).is_none());
            ring.card.today = None;
            ring.card.refresh = None;
            assert!(usage_heading(&ring, ko).is_none());
        }
    }

    #[test]
    fn quota_labels_require_a_current_reading_and_preserve_read_only_credits() {
        let mut limit = Limit::default();
        assert!(current(&limit, false));
        assert!(!current(&limit, true));
        for (used, en, ko) in [
            (None, "", ""),
            (Some(f64::NAN), "", ""),
            (Some(f64::INFINITY), "", ""),
            (Some(74.999), "", ""),
            (Some(75.), "Low", "낮음"),
            (Some(89.999), "Low", "낮음"),
            (Some(90.), "Critical", "위험"),
            (Some(100.1), "Critical", "위험"),
        ] {
            limit.used_percent = used;
            assert_eq!(notice(&limit, false, false), en);
            assert_eq!(notice(&limit, false, true), ko);
            assert_eq!(notice(&limit, true, false), "");
        }
        for state in [LimitVisibility::Stale, LimitVisibility::Unreported] {
            limit.visibility = state;
            assert!(!current(&limit, false));
            assert_eq!(notice(&limit, false, true), "");
        }
        limit.kind = LimitKind::ResetCredit;
        assert_eq!(notice(&limit, false, false), "Read only");
        assert_eq!(notice(&limit, true, true), "조회 전용");
    }
}
