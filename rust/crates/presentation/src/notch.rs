//! Readings for one service. No native drawing code has to
//! infer a number, state, action or parent from translated text.
use crate::{ActivityArc, DesktopAction};
pub mod motion;

/// Exact endpoints are meaningful. Round the used value once, then derive
/// its complement from the same integer (or tenth) for both label modes.
pub fn percent(used: f64, remaining: bool) -> String {
    if !used.is_finite() || used < 0. {
        return "—".into();
    }
    if (used > 0. && used < 1.) || (used > 99. && used < 100.) {
        let tenths = (used * 10.).round() as i32;
        let shown = if remaining { 1000 - tenths } else { tenths };
        return match shown {
            0 => "<0.1%".into(),
            1000 => ">99.9%".into(),
            n => format!("{}.{}%", n / 10, n % 10),
        };
    }
    if used > 100. && used < 100.5 && !remaining {
        let tenths = (used * 10.).round();
        return if tenths <= 1000. {
            ">100%".into()
        } else {
            format!("{:.1}%", tenths / 10.)
        };
    }
    let rounded = used.round().max(0.);
    if remaining {
        format!("{:.0}%", (100. - rounded).max(0.))
    } else {
        format!("{rounded:.0}%")
    }
}

impl crate::Ring {
    /// The final numeric label is independent of the animated stroke.
    /// Keep the unabridged percentage in the card and accessibility label.
    pub fn confirmed_percent(&self, remaining: bool) -> String {
        match self.used_percent.filter(|v| v.is_finite()) {
            Some(v) if v > 999. && !remaining => "999+".into(),
            Some(v) => percent(v, remaining),
            None => "—".into(),
        }
    }
}

pub fn percent_pair(used: f64, ko: bool) -> String {
    let (amount, balance) = (percent(used, false), percent(used, true));
    if ko {
        format!("{amount} 사용 · {balance} 남음")
    } else {
        format!("{amount} used · {balance} left")
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct Card {
    /// Opaque comparison key, never a title or destination.
    pub scope: u64,
    pub stale: bool,
    /// Valid readings from an incomplete account snapshot. Independent
    /// of the local usage total, which carries its own freshness label.
    pub partial: bool,
    pub refreshing: bool,
    pub refresh: Option<DesktopAction>,
    pub account: Option<DesktopAction>,
    pub plan: Option<String>,
    pub measured: Option<String>,
    pub guidance: Option<String>,
    /// Localized including the unit, for a count-only headline.
    pub quantity: Option<String>,
    /// Today's exact local count, only when device collection is current
    /// and account checks were deliberately switched off. Never a quota.
    pub device_tokens: Option<i64>,
    pub today: Option<String>,
    pub limits: Vec<Limit>,
    pub extra: Option<(String, DesktopAction)>,
    pub sessions: Vec<Session>,
}
impl Card {
    pub fn accessible_today(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.device_tokens
            .map(|total| std::borrow::Cow::Owned(crate::count(total, false)))
            .or_else(|| self.today.as_deref().map(std::borrow::Cow::Borrowed))
    }
}
impl std::fmt::Debug for Card {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Card")
            .field("limits", &self.limits.len())
            .field("sessions", &self.sessions.len())
            .finish_non_exhaustive()
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LimitKind {
    #[default]
    Headline,
    Additional,
    Balance,
    Spend,
    ResetCredit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LimitVisibility {
    #[default]
    Reported,
    Unreported,
    Stale,
}

#[derive(Clone, Default, PartialEq)]
pub struct Limit {
    pub kind: LimitKind,
    pub visibility: LimitVisibility,
    pub id: String,
    pub group: Option<String>,
    pub name: String,
    pub reading: String,
    pub used_percent: Option<f64>,
    pub reset: Option<String>,
    pub pace: Option<String>,
}
#[derive(Clone, Default, PartialEq)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub action: Option<DesktopAction>,
    pub phase: SessionPhase,
    pub depth: usize,
    pub remote: bool,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SessionPhase {
    Working,
    Waiting,
    Idle,
    #[default]
    Unknown,
}
impl SessionPhase {
    pub fn arc(self, elapsed: Option<f64>) -> Option<ActivityArc> {
        let seconds = elapsed.filter(|t| t.is_finite() && *t >= 0.).unwrap_or(0.);
        let (start, sweep, color) = match self {
            Self::Working => ((seconds % 1.4) * 360. / 1.4, 270., [255; 3]),
            Self::Waiting => (0., 180., [255, 190, 50]),
            Self::Idle => (0., 360., [125, 183, 255]),
            Self::Unknown => return None,
        };
        Some(ActivityArc {
            start,
            sweep,
            color,
            opacity: 1.,
        })
    }
}
pub fn opacity(stale: bool, reduce_transparency: bool) -> f64 {
    match (stale, reduce_transparency) {
        (false, _) => 1.,
        (true, true) => 0.75,
        (true, false) => 0.45,
    }
}

/// Hover and pinning may hold the panel open, never renew a session offer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Peek {
    pub serial: u64,
    pub start: f64,
}
impl Peek {
    pub const SHOW: f64 = 5.;
    pub const GRACE: f64 = 2.;
    pub fn visible(self, now: f64) -> bool {
        now < self.start + Self::SHOW
    }
    pub fn focus(self, now: f64) -> Option<DesktopAction> {
        (now < self.start + Self::SHOW + Self::GRACE)
            .then_some(DesktopAction::FocusSession(self.serial))
    }
}

#[derive(Clone, Copy, Default)]
pub struct Wheel {
    last: Option<f64>,
}
impl Wheel {
    /// Positive results move toward the end of the provider list. Scrolling
    /// the card never consumes this page debounce.
    pub fn direction(&mut self, now: f64, dx: f64, dy: f64) -> Option<bool> {
        let delta = if dy.abs() >= dx.abs() { dy } else { dx };
        if !delta.is_finite() || delta.abs() <= 0.1 || self.last.is_some_and(|t| now < t + 0.2) {
            return None;
        }
        self.last = Some(now);
        Some(delta < 0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_usage_preserves_the_exact_count_for_accessibility() {
        let mut card = Card::default();
        assert!(card.accessible_today().is_none());
        for total in [0, 1, 999, 1_235, 999_999, 9_007_199_254_740_993, i64::MAX] {
            card.today = Some(crate::count(total, true));
            card.device_tokens = Some(total);
            assert_eq!(card.accessible_today().unwrap(), crate::count(total, false));
        }
        card.device_tokens = None;
        card.today = Some("1.2K · 일부 기록".into());
        assert_eq!(card.accessible_today().unwrap(), "1.2K · 일부 기록");
    }

    #[test]
    fn wheel_obeys_axis_dead_zone_and_debounce_even_after_reversal() {
        let mut wheel = Wheel::default();
        assert_eq!(wheel.direction(0., 0.1, -0.1), None);
        assert_eq!(wheel.direction(0., 1., -2.), Some(true));
        assert_eq!(wheel.direction(0.199, 3., 0.), None);
        assert_eq!(wheel.direction(0.2, 3., -2.), Some(false));
        assert_eq!(wheel.direction(1., 2., -2.), Some(true));
    }
    #[test]
    fn peek_holds_five_seconds_with_only_two_more_for_return() {
        let peek = Peek {
            serial: 93,
            start: 1.,
        };
        assert!(peek.visible(5.999));
        assert!(!peek.visible(6.));
        assert_eq!(peek.focus(7.999), Some(DesktopAction::FocusSession(93)));
        assert_eq!(peek.focus(8.), None);
    }
    #[test]
    fn session_arcs_remain_distinct_and_stale_opacity_is_independent() {
        use SessionPhase::*;
        assert_eq!(Working.arc(None).unwrap().sweep, 270.);
        assert!((Working.arc(Some(0.7)).unwrap().start - 180.).abs() < 1e-8);
        assert_eq!(Waiting.arc(None).unwrap().sweep, 180.);
        assert_eq!(Idle.arc(None).unwrap().sweep, 360.);
        assert_eq!(Unknown.arc(None), None);
        assert_eq!(opacity(true, false), 0.45);
        assert_eq!(opacity(true, true), 0.75);
        assert_eq!(opacity(false, true), 1.);
    }
}
