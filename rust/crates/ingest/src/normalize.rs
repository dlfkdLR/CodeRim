//! Codex counters are cumulative by session. A reported "last" sample alone
//! cannot establish a baseline (it may be a replay or one of several turns).

use crate::Platform;
use coderim_domain::Usage;
use serde::{Deserialize, Serialize};

pub const UNRESOLVED_BASELINE: &str = "initial cumulative baseline is unresolved";

#[derive(Debug, Clone, Copy, Eq, PartialEq, Default)]
pub struct Observation {
    pub occurred_ms: i64,
    /// Nanoseconds within the millisecond, for sub-ms ordering and legacy IDs.
    pub sub_ms_ns: u32,
    pub ordinal: Option<i64>,
    pub last: Option<Usage>,
    pub cumulative: Option<Usage>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NormalizationState {
    pub high_water: Option<Usage>,
    pub last_observed_ms: Option<i64>,
    pub last_sub_ms_ns: u32,
    pub partial: bool,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Default)]
pub struct Normalized {
    pub delta: Option<Usage>,
    pub diagnostic: Option<&'static str>,
    pub repaired: bool,
}

impl Normalized {
    fn skipped(reason: &'static str) -> Self {
        Self {
            diagnostic: Some(reason),
            ..Default::default()
        }
    }

    fn storable(delta: Usage, platform: Platform, reason: &'static str) -> Self {
        let repaired = !delta.is_valid();
        let input = delta.input.max(0);
        let cached = delta.cached.clamp(0, input);
        let valid = Usage {
            input,
            cached,
            cache_write: delta.cache_write.map(|w| w.clamp(0, input - cached)),
            output: delta.output.max(0),
        };
        // A repaired zero is retained only on Windows as quality evidence.
        let retain = valid.total() > 0 || (repaired && platform == Platform::Windows);
        Self {
            delta: retain.then_some(valid),
            diagnostic: repaired.then_some(reason),
            repaired,
        }
    }
}

/// Advance the watermark only for in-order samples with a cumulative counter.
/// A counter that decreased without an explicit restart could belong to a
/// different interleaved stream. Keep each component's maximum in that case.
pub fn normalize(
    state: &mut NormalizationState,
    sample: &Observation,
    platform: Platform,
) -> Normalized {
    if state.last_observed_ms.is_some_and(|previous| {
        (sample.occurred_ms, sample.sub_ms_ns) < (previous, state.last_sub_ms_ns)
    }) {
        return Normalized::skipped("out-of-order token snapshot ignored");
    }
    let Some(current) = sample.cumulative else {
        state.partial = true;
        return Normalized::skipped("missing cumulative token usage");
    };

    state.last_observed_ms = Some(sample.occurred_ms);
    state.last_sub_ms_ns = sample.sub_ms_ns;
    let previous = state.high_water.replace(current);
    let result = match previous {
        None if sample.last != Some(current) => Normalized::skipped(UNRESOLVED_BASELINE),
        None => Normalized::storable(current, platform, "inconsistent token usage clamped"),
        Some(previous) if decreased(current, previous) => {
            if sample.last == Some(current) {
                Normalized {
                    diagnostic: Some("cumulative counter restarted"),
                    ..Normalized::storable(current, platform, "inconsistent token usage clamped")
                }
            } else {
                state.high_water = Some(Usage {
                    input: current.input.max(previous.input),
                    cached: current.cached.max(previous.cached),
                    cache_write: current.cache_write.max(previous.cache_write),
                    output: current.output.max(previous.output),
                });
                Normalized::skipped("cumulative token usage decreased or interleaved")
            }
        }
        Some(previous) => {
            let delta = Usage {
                input: current.input.saturating_sub(previous.input),
                cached: current.cached.saturating_sub(previous.cached),
                cache_write: current
                    .cache_write
                    .zip(previous.cache_write)
                    .map(|(a, b)| a.saturating_sub(b)),
                output: current.output.saturating_sub(previous.output),
            };
            Normalized::storable(delta, platform, "inconsistent token delta clamped")
        }
    };
    state.partial |= result.diagnostic.is_some();
    result
}

fn decreased(current: Usage, previous: Usage) -> bool {
    current.input < previous.input
        || current.cached < previous.cached
        || current.output < previous.output
        || current
            .cache_write
            .zip(previous.cache_write)
            .is_some_and(|(a, b)| a < b)
}
