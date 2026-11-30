//! Per-source Windows accounting uses .NET UTC ticks. The Apple importer has a
//! different cutoff, timestamp representation and repaired-zero policy.
use super::{RawObservation, RawResult, RawState, RawUsage, cr_normalize_windows};
use coderim_usage_core::TokenUsage;

const SEEN: u32 = 1;
const INHERITS: u32 = 2;
const REPLAYING: u32 = 4;
const HAS_BOUNDARY: u32 = 8;
const TICKS_PER_SECOND: i64 = 10_000_000;
const METADATA: u32 = 0;
const TASK: u32 = 1;
const ATTACHMENT: u32 = 2;

#[repr(C)]
#[derive(Default)]
pub struct Ledger {
    state: RawState<i64>,
    boundary: i64,
    started: i64,
    flags: u32,
}

impl Ledger {
    fn within_replay(&mut self, ordinal: Option<i64>, date: Option<(i64, bool)>) -> bool {
        if self.flags & REPLAYING == 0 {
            return false;
        }
        let resume = if self.flags & HAS_BOUNDARY != 0 {
            ordinal.is_some_and(|n| n > self.boundary)
        } else {
            date.is_some_and(|(at, whole_seconds)| {
                self.started >= 0
                    && at >= 0
                    && if whole_seconds {
                        at / TICKS_PER_SECOND >= self.started / TICKS_PER_SECOND
                    } else {
                        at >= self.started
                    }
            })
        };
        if resume {
            self.flags &= !REPLAYING;
        }
        !resume
    }
}

/// A first metadata record supplies identity to the host; subsequent records
/// restart inherited replay without replacing the session or its high water.
/// # Safety
/// The caller lends an initialized, writable ledger for this synchronous call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_ledger_boundary(
    state: &mut Ledger,
    kind: u32,
    ordinal: i64,
    at: i64,
    has_ordinal: i32,
    inherits: i32,
) -> i32 {
    match kind {
        METADATA => {
            if state.flags & SEEN != 0 {
                if state.flags & INHERITS != 0 {
                    state.flags |= REPLAYING;
                }
                return 0;
            }
            state.flags =
                SEEN | if inherits != 0 {
                    INHERITS | REPLAYING
                } else {
                    0
                } | if has_ordinal != 0 { HAS_BOUNDARY } else { 0 };
            state.boundary = ordinal;
            state.started = at;
            1
        }
        TASK | ATTACHMENT => i32::from(!state.within_replay(
            (has_ordinal != 0).then_some(ordinal),
            Some((at, kind == TASK)),
        )),
        _ => 0,
    }
}

const APPEND: u32 = 1;
const ENRICH: u32 = 2;
const PARTIAL: u32 = 4;
const UNCOUNTED: u32 = 8;
const REPAIRED: u32 = 16;
const STANDARD: u32 = 32;
const HIGH: u32 = 64;

#[repr(C)]
pub struct Token {
    sample: RawObservation<i64>,
    prior_event: RawUsage,
    ordinal: i64,
    threshold: i64,
    has_ordinal: i32,
    can_enrich: i32,
}

#[repr(C)]
#[derive(Default)]
pub struct Effect {
    delta: RawUsage,
    flags: u32,
}

fn same_counts(a: RawUsage, b: RawUsage) -> bool {
    a.input == b.input && a.cached == b.cached && a.output == b.output
}

fn normalize(prior: RawState<i64>, sample: RawObservation<i64>) -> RawResult<i64> {
    if prior.has_high_water != 0
        && sample.has_cumulative != 0
        && (prior.has_at == 0 || sample.at >= prior.at)
        && let Some(delta) =
            TokenUsage::from(sample.cumulative).valid_increment_from(prior.high_water.into())
    {
        return RawResult {
            state: RawState {
                high_water: sample.cumulative,
                at: sample.at,
                has_high_water: 1,
                has_at: 1,
                quality: prior.quality,
            },
            delta: delta.into(),
            has_delta: i64::from(!delta.is_zero()),
            diagnostic: 0,
            repaired: 0,
        };
    }
    cr_normalize_windows(prior, sample)
}

/// # Safety
/// The host lends a unique initialized ledger and a disjoint readable sample.
/// Only integers cross the boundary. No references survive the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_ledger_token(state: &mut Ledger, token: &Token) -> Effect {
    let sample = token.sample;
    let replay = state.within_replay((token.has_ordinal != 0).then_some(token.ordinal), None);
    let prior = state.state;
    let result = normalize(prior, sample);
    state.state = result.state;
    let mut effect = Effect::default();
    if result.state.quality == 1 {
        effect.flags |= PARTIAL;
        if result.repaired == 0 && result.diagnostic != 0 {
            effect.flags |= UNCOUNTED;
        }
    }
    if replay {
        return effect;
    }
    if result.has_delta == 0 {
        if token.can_enrich != 0
            && (prior.has_at == 0 || sample.at >= prior.at)
            && sample.has_cumulative != 0
            && prior.has_high_water != 0
            && same_counts(sample.cumulative, prior.high_water)
            && sample.has_last != 0
            && sample.last.has_written != 0
            && same_counts(sample.last, token.prior_event)
            && TokenUsage::from(sample.last).is_valid()
        {
            effect.flags |= ENRICH;
        }
        return effect;
    }
    let delta = TokenUsage::from(result.delta);
    if delta.is_zero() && result.repaired == 0 {
        return effect;
    }
    effect.delta = result.delta;
    effect.flags |= APPEND;
    if result.repaired != 0 {
        effect.flags |= REPAIRED;
    }
    if delta.input <= token.threshold {
        effect.flags |= STANDARD;
    } else if sample.has_last != 0 && TokenUsage::from(sample.last) == delta {
        effect.flags |= HIGH;
    }
    effect
}
