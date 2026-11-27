//! The Codex per-source import state machine. SQLite transactions and native
//! metadata projection execute only after this transition returns an effect.
use super::{RawObservation, RawState, RawUsage, cr_normalize_apple};
use coderim_usage_core::TokenUsage;
use std::cmp::Ordering;

const METADATA: u8 = 0;
const TASK: u8 = 1;
const CONTEXT: u8 = 2;
const IMAGES: u8 = 3;
const TOKEN: u8 = 4;
const MALFORMED: u8 = 5;
const REPLACE_METADATA: i32 = 1;
const MERGE_CONTEXT: i32 = 2;
const APPEND_EVENT: i32 = 3;
const APPEND_EVIDENCE: i32 = 4;
const PARTIAL: i64 = 1;

#[repr(C)]
#[derive(Default)]
pub struct Ledger {
    counters: RawState<f64>,
    boundary: i64,
    images: i64,
    started: f64,
    cutoff: f64,
    has_boundary: u8,
    has_started: u8,
    has_cutoff: u8,
    inherits: u8,
    replay_complete: u8,
}

#[repr(C)]
#[derive(Default)]
pub struct Record {
    sample: RawObservation<f64>,
    ordinal: i64,
    images: i64,
    high_context_threshold: i64,
    started: f64,
    kind: u8,
    has_ordinal: u8,
    has_started: u8,
    inherits: u8,
    at_source_start: u8,
    has_session: u8,
    loaded_session_matches: u8,
}

#[repr(C)]
#[derive(Default)]
pub struct Effect {
    delta: RawUsage,
    action: i32,
    pricing: i32,
    reload_counters: u8,
}

impl Effect {
    fn action(action: i32) -> Self {
        Self {
            action,
            ..Self::default()
        }
    }
}

impl Ledger {
    fn replaying(&self) -> bool {
        self.inherits != 0 && self.replay_complete == 0
    }

    fn inherited_ordinal(&mut self, row: &Record) -> bool {
        if self.replaying()
            && self.has_boundary != 0
            && row.has_ordinal != 0
            && row.ordinal > self.boundary
        {
            self.replay_complete = 1;
        }
        self.replaying()
    }

    fn excluded(&self, time: f64) -> bool {
        self.has_cutoff != 0 && time <= self.cutoff
    }

    fn evidence(&self, time: f64) -> Effect {
        if self.excluded(time) {
            Effect::default()
        } else {
            Effect::action(APPEND_EVIDENCE)
        }
    }

    fn consume(&mut self, row: Record) -> Effect {
        match row.kind {
            METADATA => {
                if row.at_source_start == 0 {
                    if self.inherits != 0 {
                        self.replay_complete = 0;
                    }
                    return Effect::default();
                }
                self.inherits = row.inherits;
                self.replay_complete = u8::from(row.inherits == 0);
                self.boundary = row.ordinal;
                self.has_boundary = row.has_ordinal;
                self.started = row.started;
                self.has_started = row.has_started;
                Effect {
                    action: REPLACE_METADATA,
                    reload_counters: u8::from(
                        row.has_session != 0 && row.loaded_session_matches == 0,
                    ),
                    ..Effect::default()
                }
            }
            TASK => {
                if self.inherited_ordinal(&row)
                    && self.has_boundary == 0
                    && self.has_started != 0
                    && row.has_started != 0
                    && row.started.floor() >= self.started.floor()
                {
                    self.replay_complete = 1;
                }
                Effect::default()
            }
            CONTEXT => Effect::action(MERGE_CONTEXT),
            IMAGES => {
                if !self.inherited_ordinal(&row) && !self.excluded(row.sample.at) {
                    self.images = self.images.checked_add(row.images).unwrap_or(i64::MAX);
                }
                Effect::default()
            }
            TOKEN => self.token(row),
            MALFORMED => {
                self.counters.quality = PARTIAL;
                self.evidence(row.sample.at)
            }
            _ => Effect::default(),
        }
    }

    fn token(&mut self, row: Record) -> Effect {
        let inherited = self.inherited_ordinal(&row);
        let prior = self.counters.high_water;
        if self.counters.has_high_water != 0
            && (prior.input < 0
                || prior.cached < 0
                || prior.output < 0
                || (prior.has_written != 0 && prior.written < 0))
        {
            // A corrupt watermark survives reopen and inherited or stale rows.
            // Re-anchor at a strictly newer local cumulative without charging the gap.
            if !inherited
                && row.sample.has_cumulative != 0
                && (self.counters.has_at == 0 || row.sample.at > self.counters.at)
            {
                self.counters = RawState {
                    high_water: row.sample.cumulative,
                    at: row.sample.at,
                    has_high_water: 1,
                    has_at: 1,
                    quality: PARTIAL,
                };
                return self.evidence(row.sample.at);
            }
            return Effect::default();
        }
        let Some(delta) = self.normalized_delta(row.sample) else {
            return Effect::default();
        };
        if inherited || self.excluded(row.sample.at) || delta.is_zero() {
            return Effect::default();
        }
        let pricing = if delta.input <= row.high_context_threshold {
            0
        } else if row.sample.has_last != 0 && TokenUsage::from(row.sample.last) == delta {
            1
        } else {
            -1
        };
        Effect {
            delta: delta.into(),
            action: APPEND_EVENT,
            pricing,
            ..Effect::default()
        }
    }

    fn normalized_delta(&mut self, sample: RawObservation<f64>) -> Option<TokenUsage> {
        // Ordinary cumulative increments need no recovery diagnostics. Use the same
        // checked four-counter arithmetic as the standalone normalizer's native caller.
        let current = TokenUsage::from(sample.cumulative);
        if self.counters.has_high_water != 0
            && sample.has_cumulative != 0
            && (self.counters.has_at == 0
                || sample.at.partial_cmp(&self.counters.at) != Some(Ordering::Less))
            && let Some(delta) = current.valid_increment_from(self.counters.high_water.into())
        {
            self.counters.high_water = sample.cumulative;
            self.counters.at = sample.at;
            self.counters.has_at = 1;
            return Some(delta);
        }
        let result = cr_normalize_apple(self.counters, sample);
        self.counters = result.state;
        (result.has_delta != 0).then(|| result.delta.into())
    }
}

/// # Safety
/// state is the caller's live, uniquely borrowed, initialized ledger for this
/// call. Only fixed-layout values cross the boundary; no address is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_codex_ledger_consume(state: &mut Ledger, row: Record) -> Effect {
    state.consume(row)
}

#[repr(C)]
#[derive(Default)]
pub struct ParsedLedgerEvent {
    event: super::event_json::ParsedEvent,
    effect: Effect,
    at: f64,
    reduced: u8,
}

/// Parse the existing bounded event grammar and apply recognized token observations
/// before crossing the ABI. Unsupported timestamps retain their original native
/// conversion. Other recognized event types return the already-validated record.
///
/// # Safety
/// The state must be initialized and uniquely borrowed. An input of supported length
/// must be readable and immutable for this call, disjoint from state.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_parse_codex_ledger_event(
    state: &mut Ledger,
    bytes: *const u8,
    length: usize,
    high_context_threshold: i64,
) -> ParsedLedgerEvent {
    // SAFETY: same borrowed byte contract as the existing single-event reader.
    unsafe {
        super::token_json::decode_borrowed(bytes, length, |line| {
            let event = super::event_json::parse_event(line)?;
            if let Some((sample, ordinal)) = event.token().and_then(|token| token.observation(line))
            {
                let effect = state.token(Record {
                    sample,
                    has_ordinal: u8::from(ordinal.is_some()),
                    ordinal: ordinal.unwrap_or_default(),
                    high_context_threshold,
                    ..Record::default()
                });
                return Some(ParsedLedgerEvent {
                    event,
                    effect,
                    at: sample.at,
                    reduced: 1,
                });
            }
            Some(ParsedLedgerEvent {
                event,
                ..ParsedLedgerEvent::default()
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(at: f64, n: i64, ordinal: i64) -> Record {
        let counts = RawUsage {
            input: n,
            ..RawUsage::default()
        };
        Record {
            sample: RawObservation {
                cumulative: counts,
                last: counts,
                at,
                has_cumulative: 1,
                has_last: 1,
            },
            kind: TOKEN,
            ordinal,
            has_ordinal: 1,
            high_context_threshold: 272_000,
            ..Record::default()
        }
    }

    #[test]
    fn inherited_watermark_survives_cutoff_and_repeated_metadata() {
        let mut ledger = Ledger {
            cutoff: 1.0,
            has_cutoff: 1,
            ..Ledger::default()
        };
        let meta = Record {
            kind: METADATA,
            at_source_start: 1,
            inherits: 1,
            has_ordinal: 1,
            ordinal: 5,
            has_session: 1,
            ..Record::default()
        };
        assert_eq!(ledger.consume(meta).reload_counters, 1);
        assert_eq!(ledger.consume(sample(1.0, 300, 4)).action, 0);
        assert_eq!(ledger.consume(sample(1.0, 350, 6)).action, 0);
        let charge = ledger.consume(sample(2.0, 410, 7));
        assert_eq!((charge.action, charge.delta.input), (APPEND_EVENT, 60));
        ledger.consume(Record {
            kind: METADATA,
            ..Record::default()
        });
        assert!(ledger.replaying());
        ledger.consume(sample(3.0, 411, 5));
        assert_eq!(ledger.counters.high_water.input, 411);
    }

    #[test]
    fn newer_local_record_reanchors_negative_restore_without_charging() {
        let mut ledger = Ledger {
            counters: RawState {
                high_water: RawUsage {
                    input: 4,
                    written: -1,
                    has_written: 1,
                    ..RawUsage::default()
                },
                has_high_water: 1,
                at: 10.0,
                has_at: 1,
                quality: 4,
            },
            ..Ledger::default()
        };
        for time in [9.0, 10.0, f64::NAN] {
            assert_eq!(ledger.consume(sample(time, 90, 4)).action, 0);
            assert_eq!(ledger.counters.high_water.written, -1);
        }
        assert_eq!(ledger.consume(sample(10.01, 93, 5)).action, APPEND_EVIDENCE);
        assert_eq!(ledger.counters.quality, PARTIAL);
        let next = ledger.consume(sample(11.0, 97, 6));
        assert_eq!((next.action, next.delta.input), (APPEND_EVENT, 4));
    }

    #[test]
    fn retained_unknown_write_presence_and_high_context_price() {
        let mut ledger = Ledger::default();
        let first = ledger.consume(sample(1.0, 272_001, 1));
        assert_eq!((first.action, first.pricing), (APPEND_EVENT, 1));
        let mut second = sample(2.0, 544_003, 2);
        second.sample.cumulative.has_written = 1;
        second.sample.cumulative.written = 1;
        let unknown = ledger.consume(second);
        assert_eq!(
            (unknown.action, unknown.pricing, unknown.delta.has_written),
            (APPEND_EVENT, -1, 0)
        );
    }
}
