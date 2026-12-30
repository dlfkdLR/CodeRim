//! Read-only, localized Usage content. The renderer never parses captions.
use crate::{DesktopAction, Row, count};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchScope {
    #[default]
    Sessions,
    Usage,
}

#[derive(Clone, PartialEq)]
pub struct UsagePage {
    pub search_enabled: bool,
    pub search_scope: SearchScope,
    pub can_choose_scope: bool,
    /// Opaque window-local IDs. No labels, queries or identifiers are stored.
    pub origins: Vec<u64>,
    pub navigation_epoch: u64,
    /// Process-local history entry. It never contains an account or session ID.
    pub destination: u64,
    pub compact: bool,
    pub providers: Vec<Choice>,
    pub tabs: Vec<Choice>,
    pub account: Option<Choice>,
    pub detail: Option<String>,
    pub can_go_back: bool,
    pub busy: bool,
    pub refreshing: bool,
    pub can_refresh: bool,
    pub sections: Vec<Section>,
}

impl Default for UsagePage {
    fn default() -> Self {
        Self {
            search_enabled: true,
            search_scope: SearchScope::default(),
            can_choose_scope: false,
            origins: vec![],
            navigation_epoch: 0,
            destination: 0,
            compact: false,
            providers: vec![],
            tabs: vec![],
            account: None,
            detail: None,
            can_go_back: false,
            busy: false,
            refreshing: false,
            can_refresh: false,
            sections: vec![],
        }
    }
}

impl std::fmt::Debug for UsagePage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UsagePage")
            .field("destination", &self.destination)
            .field("sections", &self.sections.len())
            .finish_non_exhaustive()
    }
}

impl UsagePage {
    pub fn contains(&self, action: &DesktopAction) -> bool {
        fn matches_item(item: &Item, action: &DesktopAction) -> bool {
            match item {
                Item::Links(choices) => choices.iter().any(|c| &c.action == action),
                Item::Toggle(c) | Item::Disclosure(c) => &c.action == action,
                Item::Chart(c) => c.points.iter().any(|p| p.action.as_ref() == Some(action)),
                Item::Legend(series) | Item::Share(series) => {
                    series.iter().any(|s| s.action.as_ref() == Some(action))
                }
                Item::Ranking(rows) => rows.iter().any(|r| {
                    r.action.as_ref() == Some(action)
                        || r.detail.iter().any(|item| matches_item(item, action))
                }),
                Item::Metric(m) | Item::Today(m, _) => m.action.as_ref() == Some(action),
                Item::History(metrics) => metrics.iter().any(|m| m.action.as_ref() == Some(action)),
                Item::Row(row) => row.action.as_ref() == Some(action),
                _ => false,
            }
        }
        matches!(action,DesktopAction::Command(id) if self.supports(id))
            || self.account.as_ref().is_some_and(|c| &c.action == action)
            || self.sections.iter().any(|section| {
                section
                    .controls
                    .iter()
                    .any(|p| p.choices.iter().any(|c| &c.action == action))
                    || section
                        .content
                        .iter()
                        .any(|item| matches_item(item, action))
            })
    }

    pub fn supports(&self, command: &str) -> bool {
        if matches!(command, "usage/search/usage" | "usage/search/sessions") {
            return self.search_enabled && self.can_choose_scope;
        }
        if command == "usage/back" {
            return self.can_go_back;
        }
        self.providers
            .iter()
            .chain(self.tabs.iter().filter(|_| self.detail.is_none()))
            .any(|item| matches!(&item.action, DesktopAction::Command(id) if id == command))
    }
}

#[derive(Clone, PartialEq)]
pub struct Choice {
    pub title: String,
    pub action: DesktopAction,
    pub selected: bool,
    pub symbol: Option<String>,
    pub logo: Option<String>,
}

impl Choice {
    pub fn command(title: impl Into<String>, command: impl Into<String>, selected: bool) -> Self {
        Self {
            title: title.into(),
            action: DesktopAction::Command(command.into()),
            selected,
            symbol: None,
            logo: None,
        }
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct Section {
    pub title: String,
    pub subtitle: String,
    pub controls: Vec<Picker>,
    pub content: Vec<Item>,
    pub card: bool,
}

#[derive(Clone, PartialEq)]
pub struct Picker {
    pub title: String,
    pub choices: Vec<Choice>,
    pub popup: bool,
}

#[derive(Clone, PartialEq)]
pub enum Item {
    Text(String),
    Warning(String),
    Metric(Metric),
    Today(Metric, Vec<Metric>),
    History(Vec<Metric>),
    Links(Vec<Choice>),
    Toggle(Choice),
    /// The existing command reveals content inline. Selected means expanded.
    Disclosure(Choice),
    Chart(Chart),
    Legend(Vec<Series>),
    Share(Vec<Series>),
    Ranking(Vec<Rank>),
    Limit(Limit),
    Row(Row),
    Identifier(String),
}

#[derive(Clone, PartialEq)]
pub struct Metric {
    pub title: String,
    pub value: Option<i64>,
    pub compact: bool,
    pub action: Option<DesktopAction>,
    pub note: String,
}

impl Metric {
    /// Share a visible qualification only when it applies to every value.
    /// Each metric keeps its own copy for tooltips and accessibility.
    pub fn shared_note(metrics: &[Self]) -> Option<&str> {
        let first = metrics.first()?.note.as_str();
        (metrics.len() > 1 && !first.is_empty() && metrics.iter().all(|m| m.note == first))
            .then_some(first)
    }
}

#[derive(Clone, PartialEq)]
pub struct Rank {
    /// In-memory focus identity, independent of sorting and report generations.
    pub identity: u64,
    pub title: String,
    pub subtitle: String,
    pub count: i64,
    pub share: f64,
    pub action: Option<DesktopAction>,
    pub detail: Vec<Item>,
    pub expanded: Option<bool>,
    pub tint: Option<usize>,
}

#[derive(Clone, PartialEq)]
pub struct Limit {
    pub title: String,
    pub reading: String,
    pub remaining: Option<f64>,
    pub reset: String,
    pub pace: String,
    pub stale: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlotStyle {
    Stacked,
    Lines,
    Cost,
}

#[derive(Clone, PartialEq)]
pub struct Chart {
    pub title: String,
    pub style: PlotStyle,
    pub points: Vec<Point>,
    pub series: Vec<Series>,
    pub unit: Unit,
    /// Identifies the displayed measure and period, excluding selection.
    pub scope: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unit {
    Tokens,
    UsdNanos,
    Events,
}

#[derive(Clone, PartialEq)]
pub struct Point {
    pub axis: String,
    pub description: String,
    /// A missing price is a gap, even when the token count is known.
    pub values: Option<Vec<i128>>,
    pub partial: bool,
    pub action: Option<DesktopAction>,
    pub selected: bool,
}

#[derive(Clone, PartialEq)]
pub struct Series {
    pub title: String,
    pub count: i64,
    pub share: Option<f64>,
    pub tint: usize,
    pub action: Option<DesktopAction>,
    pub selected: bool,
}

/// Swift's magnitude-dependent precision, extended to trillions. Round integer
/// ratios to the nearest even last digit, including values over 2^53.
pub fn tokens(value: i64, compact: bool) -> String {
    if !compact || value < 1000 {
        return count(value, false);
    }
    let n = i128::from(value);
    let (base, unit) = match value {
        999_500_000_000.. => (1_000_000_000_000_i128, "T"),
        999_500_000.. => (1_000_000_000, "B"),
        999_500.. => (1_000_000, "M"),
        _ => (1000, "K"),
    };
    let scale = if n >= 100 * base {
        1
    } else if n >= 10 * base {
        10
    } else {
        100
    };
    let whole = n * scale / base;
    let twice = 2 * (n * scale % base);
    let rounded = whole + i128::from(twice > base || twice == base && whole % 2 != 0);
    let remainder = rounded % scale;
    let integer = rounded / scale;
    if remainder == 0 {
        format!("{integer}{unit}")
    } else if scale == 100 && remainder % 10 != 0 {
        format!("{integer}.{remainder:02}{unit}")
    } else {
        format!("{integer}.{}{unit}", remainder * 10 / scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn swift_compact_and_accessible_counts() {
        for (n, expected) in [
            (1_250, "1.25K"),
            (1_205, "1.2K"),
            (11_200, "11.2K"),
            (451_234, "451K"),
            (999_500, "1M"),
            (999_500_000, "1B"),
            (1_250_000_000_000, "1.25T"),
            (i64::MAX, "9223372T"),
        ] {
            assert_eq!(tokens(n, true), expected);
        }
        assert_eq!(tokens(1250, false), "1,250");
    }
}

/// Sample an ease-out transition by elapsed time, so display frame rates do
/// not affect the result. Keep the full integer precision of token amounts.
pub fn number_at(start: i64, end: i64, elapsed_ms: u64, detail: bool) -> i64 {
    let duration = if detail { 200_i128 } else { 240 };
    let left = (duration - i128::from(elapsed_ms)).max(0);
    let delta = i128::from(end) - i128::from(start);
    let change = delta * (duration.pow(3) - left.pow(3)) / duration.pow(3);
    (i128::from(start) + change) as i64
}

#[test]
fn number_motion_has_exact_endpoints_and_no_overshoot() {
    for (from, to) in [(0, 1200), (10000, 500), (i64::MAX, 0)] {
        for detail in [true, false] {
            let end = if detail { 200 } else { 240 };
            let at = |t| number_at(from, to, t, detail);
            assert_eq!(at(0), from);
            assert_eq!(at(end), to);
            assert_eq!(at(400), to);
            for i in 0..=end {
                assert!((from.min(to)..=from.max(to)).contains(&at(i)));
                if i > 0 {
                    assert!(at(i).abs_diff(to) <= at(i - 1).abs_diff(to));
                }
            }
            let frame = |index, hz| at((index * 1_000) / hz);
            assert_eq!(frame(6_u64, 60_u64), frame(12_u64, 120_u64));
        }
    }
}
