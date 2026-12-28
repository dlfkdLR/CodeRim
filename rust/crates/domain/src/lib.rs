//! Platform-independent usage rules. Times are integer milliseconds since Unix epoch.
#![forbid(unsafe_code)]
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    /// Includes both kinds of cache input. Never add either to the total again.
    pub input: i64,
    pub cached: i64,
    pub cache_write: Option<i64>,
    pub output: i64,
}

impl Usage {
    pub const ZERO: Self = Self {
        input: 0,
        cached: 0,
        cache_write: Some(0),
        output: 0,
    };

    pub fn total(self) -> i64 {
        self.input.saturating_add(self.output)
    }

    pub fn is_valid(self) -> bool {
        self.input >= 0
            && self.cached >= 0
            && self.cached <= self.input
            && self.output >= 0
            && self
                .cache_write
                .is_none_or(|write| (0..=self.input - self.cached).contains(&write))
    }

    pub fn saturated_sum(self, other: Self) -> Self {
        self.sum_with_overflow(other).0
    }

    /// Accumulate nonnegative counters. A saturated input cannot also
    /// promise an exact cache split if the two known parts no longer fit.
    pub fn sum_with_overflow(self, other: Self) -> (Self, bool) {
        let input = self.input.saturating_add(other.input);
        let cached = self.cached.saturating_add(other.cached);
        let result = Self {
            input,
            cached,
            cache_write: self
                .cache_write
                .zip(other.cache_write)
                .and_then(|(a, b)| a.checked_add(b))
                .filter(|w| *w <= input.saturating_sub(cached)),
            output: self.output.saturating_add(other.output),
        };
        let overflow = result.total() == i64::MAX
            && i128::from(self.input)
                + i128::from(other.input)
                + i128::from(self.output)
                + i128::from(other.output)
                > i128::from(i64::MAX);
        (result, overflow)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct UsageEvent {
    pub id: String,
    pub provider: String,
    pub occurred_ms: i64,
    /// Fraction within the floor millisecond. Older projections contain
    /// milliseconds only and decode to an exact millisecond.
    #[serde(default)]
    pub sub_ms_ns: u32,
    pub session_id: Option<String>,
    pub parent_id: Option<String>,
    pub model: Option<String>,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub usage: Usage,
    pub high_context: Option<bool>,
    pub position: u64,
}

impl UsageEvent {
    pub fn instant(&self) -> (i64, u32) {
        (self.occurred_ms, self.sub_ms_ns)
    }
}

pub mod limits;
pub mod periods;
pub mod pricing;
