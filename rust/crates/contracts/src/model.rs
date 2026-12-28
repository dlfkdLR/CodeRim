use jiff::{Timestamp, civil::Date};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    Mac,
    Windows,
}

impl Profile {
    pub const fn native() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Mac
        }
    }

    pub const fn scope(self) -> &'static str {
        match self {
            Self::Mac => "this-mac",
            Self::Windows => "this-pc",
        }
    }

    pub const fn max_bytes(self) -> usize {
        match self {
            Self::Mac => 1_048_576,
            Self::Windows => 8_388_608,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Ready,
    Partial,
    Stale,
    Loading,
    Disabled,
    #[default]
    Unavailable,
    NeedsAuth,
    AccessDenied,
    Unsupported,
    Error,
}

impl State {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Partial => "partial",
            Self::Stale => "stale",
            Self::Loading => "loading",
            Self::Disabled => "disabled",
            Self::Unavailable => "unavailable",
            Self::NeedsAuth => "needsAuth",
            Self::AccessDenied => "accessDenied",
            Self::Unsupported => "unsupported",
            Self::Error => "error",
        }
    }

    pub const fn readable(self) -> bool {
        matches!(self, Self::Ready | Self::Partial | Self::Stale)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Default, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Period {
    #[default]
    Today,
    Week,
    Month,
    AllTime,
}

impl Period {
    pub const ALL: [Self; 4] = [Self::Today, Self::Week, Self::Month, Self::AllTime];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Week => "week",
            Self::Month => "month",
            Self::AllTime => "all-time",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Week => "This Week",
            Self::Month => "This Month",
            Self::AllTime => "Local History",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    #[default]
    Usage,
    Tokens,
    Limits,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub generated_at: Timestamp,
    pub providers: Vec<Provider>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub fidelity: String,
    pub plan: Option<String>,
    pub local_usage: Option<LocalUsage>,
    pub history: Option<History>,
    pub limits: Limits,
}

impl Provider {
    pub fn new(id: &str, enabled: bool) -> Option<Self> {
        let descriptor = crate::provider(id)?;
        Some(Self {
            id: descriptor.id.clone(),
            name: descriptor.name.clone(),
            fidelity: "official".to_owned(),
            enabled,
            ..Default::default()
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalUsage {
    pub state: State,
    pub updated_at: Option<Timestamp>,
    pub periods_as_of: Timestamp,
    pub time_zone_identifier: String,
    pub totals: BTreeMap<Period, Tokens>,
    /// Mac v1 can mark older history incomplete while keeping today's data ready.
    pub history_complete: Option<bool>,
    /// Windows v1 records freshness independently from partial quality.
    pub stale: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    pub input_tokens: i64,
    pub cached_input_tokens: i64,
    pub cache_write_input_tokens: Option<i64>,
    pub output_tokens: i64,
}

impl Tokens {
    pub fn total(self) -> i64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }

    pub fn valid(self) -> bool {
        self.input_tokens >= 0
            && self.output_tokens >= 0
            && (0..=self.input_tokens).contains(&self.cached_input_tokens)
            && self.cache_write_input_tokens.is_none_or(|count| {
                (0..=self.input_tokens - self.cached_input_tokens).contains(&count)
            })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    pub state: State,
    pub updated_at: Option<Timestamp>,
    pub windows: Vec<Window>,
    pub stale_after_seconds: f64,
    pub message: Option<String>,
    pub headline_id: Option<String>,
    pub cost_usage: Option<CostUsage>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            state: State::Unavailable,
            updated_at: None,
            windows: Vec::new(),
            stale_after_seconds: 300.0,
            message: None,
            headline_id: None,
            cost_usage: None,
        }
    }
}

impl Provider {
    pub fn headline(&self, profile: Profile) -> Option<&Window> {
        let windows = &self.limits.windows;
        match profile {
            Profile::Mac => match &self.limits.headline_id {
                Some(id) => windows.iter().find(|window| &window.id == id),
                None => windows.first(),
            },
            Profile::Windows if matches!(self.id.as_str(), "codex" | "claude") => {
                // MaxBy returns the first equal maximum on .NET.
                windows
                    .iter()
                    .rev()
                    .filter(|window| window.used_percent.is_some())
                    .max_by(|a, b| {
                        a.used_percent
                            .partial_cmp(&b.used_percent)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .or_else(|| windows.first())
            }
            Profile::Windows => windows.first(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub duration_minutes: i64,
    pub used_percent: Option<f64>,
    pub remaining_count: Option<i64>,
    pub used_count: Option<i64>,
    pub unit: Option<String>,
    pub display_value: Option<String>,
    pub resets_at: Option<Timestamp>,
    pub group: Option<String>,
    pub account_limit_name: Option<String>,
}

impl Window {
    pub fn remaining_percent(&self) -> Option<f64> {
        self.used_percent
            .map(|value| (100.0 - value).clamp(0.0, 100.0))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub state: State,
    pub updated_at: Timestamp,
    pub time_zone_identifier: String,
    pub days: Vec<HistoryDay>,
    pub total_tokens: i64,
    #[serde(rename = "estimatedCostUSD")]
    pub estimated_cost_usd: Option<f64>,
    pub cost_is_partial: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryDay {
    pub date: Timestamp,
    pub tokens: i64,
    #[serde(rename = "estimatedCostUSD")]
    pub estimated_cost_usd: Option<f64>,
    pub cost_is_partial: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CostUsage {
    pub currency: String,
    pub history_days: i64,
    pub history_label: String,
    pub window_end: Option<Date>,
    pub entries: Vec<CostEntry>,
    #[serde(default)]
    pub allow_credits: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CostEntry {
    pub date: Date,
    pub model: Option<String>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub reasoning_tokens: Option<i64>,
    pub requests: Option<i64>,
    pub cost: Option<f64>,
    pub estimated_cost: Option<f64>,
}
