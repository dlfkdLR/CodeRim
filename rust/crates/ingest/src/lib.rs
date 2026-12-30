//! Bounded JSONL accounting projections for the local usage store.
//!
//! No files, database connections or clocks are opened here. The caller
//! supplies a stable byte range and commits each returned batch atomically
//! with its checkpoint. Only anonymous IDs and display metadata leave the
//! decoder, never conversation text, paths, image bytes or message bodies.

#![forbid(unsafe_code)]

mod claude;
mod codex;
pub mod conversation;
mod identity;
mod normalize;
mod reader;
mod wire;

use coderim_domain::{Usage, UsageEvent};
use serde::{Deserialize, Serialize};

pub use claude::merge_claude;
pub use codex::parse_codex_token;
pub use normalize::{NormalizationState, Normalized, Observation, UNRESOLVED_BASELINE, normalize};
pub use reader::{
    MAX_BATCH_BYTES, MAX_BATCH_LINES, MAX_LINE_BYTES, OVERSIZED_RECORD, read_batch, read_batch_for,
    read_batch_precise,
};

/// Keep existing IDs and explicit parsing differences when opening an older
/// store. New imports default to the native contract.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Platform {
    Mac,
    Windows,
}

impl Platform {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mac => "macos",
            Self::Windows => "windows",
        }
    }

    pub const fn native() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Mac
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Codex,
    Claude,
}

impl Source {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
        }
    }
}

/// The input path and installation key are borrowed for identity resolution
/// only. Neither is serialized or included in debug output.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub source: Source,
    pub filename: &'a str,
    pub project_key: &'a [u8],
    pub cutoff_ms: Option<i64>,
    pub now_ms: i64,
}

impl Context<'_> {
    fn excluded(&self, time: i64, fraction: u32, cutoff_ns: u32) -> bool {
        self.cutoff_ms
            .is_some_and(|cutoff| (time, fraction) <= (cutoff, cutoff_ns))
    }
}

#[derive(Default, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checkpoint {
    pub offset: u64,
    pub session_id: Option<String>,
    pub parent_id: Option<String>,
    pub session_started_ms: Option<i64>,
    pub model: Option<String>,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    /// Per-source counter, not additive across source copies. Use ImageEvent
    /// IDs for aggregation across multiple sources.
    pub image_count: i64,
    pub normalization: NormalizationState,
    pub saw_metadata: bool,
    pub inherits_history: bool,
    pub history_end_ordinal: Option<i64>,
    pub replay_complete: bool,
    pub skipping_oversized: bool,
    /// At most one projected Codex event, to allow a repeated counter at
    /// a batch boundary to supply previously unknown cache-write metadata.
    pub last_event: Option<UsageEvent>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub position: u64,
    pub occurred_ms: i64,
    #[serde(default)]
    pub sub_ms_ns: u32,
    pub reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ImageEvent {
    pub id: String,
    pub session_id: Option<String>,
    pub occurred_ms: i64,
    #[serde(default)]
    pub sub_ms_ns: u32,
    pub count: i64,
    pub position: u64,
}

/// The first observed counter of a rotated Codex log is not billable on its
/// own. A separate source may later prove the exact preceding session total.
/// This projection contains only accounting data and opaque identities.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Continuation {
    pub event: UsageEvent,
    pub required_previous: Usage,
    pub sub_ms_ns: u32,
    /// The same sample's original event-v2 ID if the last turn is omitted.
    /// Earlier persisted projections did not carry this extra evidence.
    #[serde(default)]
    pub without_last: Option<String>,
}

/// A leading or post-clear observation without a reported final turn. A sparse
/// file's previous counter is only a candidate, never a billable delta.
/// Do not persist the pre-clear candidate with the pending observation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BoundaryCandidate {
    pub event: UsageEvent,
    pub total: Usage,
    pub ordinal: Option<i64>,
    #[serde(skip)]
    pub before: NormalizationState,
}

/// Temporary evidence for one projected event. Copies can omit an
/// intermediate counter, so the per-file delta need not be the final one.
/// Index into the bounded batch rather than copying any event or source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CounterStep {
    pub index: usize,
    pub before: NormalizationState,
    pub total: Usage,
    pub last: Option<Usage>,
    pub ordinal: Option<i64>,
}

impl CounterStep {
    /// A copy can omit its optional final-turn breakdown. Verify a proposed
    /// counterpart against the *original* event-v2 key, including ordinal
    /// and the platform-specific timestamp representation.
    pub fn key_with_last(
        &self,
        event: &UsageEvent,
        last: Option<Usage>,
        platform: Platform,
    ) -> String {
        identity::codex_event(
            event.session_id.as_deref(),
            &Observation {
                occurred_ms: event.occurred_ms,
                sub_ms_ns: event.sub_ms_ns,
                ordinal: self.ordinal,
                last,
                cumulative: Some(self.total),
            },
            platform,
        )
    }
}

impl Continuation {
    pub fn follows(&self, state: &NormalizationState) -> bool {
        let Some(previous) = state.high_water else {
            return false;
        };
        let required = self.required_previous;
        previous.is_valid()
            && state.last_observed_ms.is_some_and(|at| {
                (at, state.last_sub_ms_ns) < (self.event.occurred_ms, self.sub_ms_ns)
            })
            && previous.input == required.input
            && previous.cached == required.cached
            && previous.output == required.output
            && required
                .cache_write
                .is_none_or(|w| previous.cache_write == Some(w))
    }
}

/// Event IDs must be upserted. Merge Claude revisions with merge_claude,
/// apply exclusions before events, and discard events whose ID was excluded
/// even if discovered from a later source copy.
#[derive(Default, Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Batch {
    pub checkpoint: Checkpoint,
    #[serde(skip)]
    pub conversation: Vec<conversation::Event>,
    #[serde(skip)]
    pub conversation_excluded: Vec<String>,
    #[serde(skip)]
    cutoff_ns: u32,
    /// Never part of the billable event list until the store establishes
    /// counter continuity. At most one candidate exists per physical source.
    #[serde(skip)]
    pub continuation: Option<Continuation>,
    #[serde(skip)]
    pub boundary: Option<BoundaryCandidate>,
    #[serde(skip)]
    pub counters: Vec<CounterStep>,
    /// Newly decoded project metadata, including a context-only append.
    #[serde(skip)]
    pub project_changed: bool,
    pub events: Vec<UsageEvent>,
    pub images: Vec<ImageEvent>,
    pub excluded_ids: Vec<String>,
    pub evidence: Vec<Evidence>,
    pub lines: usize,
    /// A final unfinished line. Retry at checkpoint.offset after the source grows.
    pub incomplete: bool,
}

impl Batch {
    fn record(&mut self, context: &Context<'_>, time: Option<(i64, u32)>, reason: &'static str) {
        let (occurred_ms, sub_ms_ns) = time.unwrap_or((context.now_ms, 0));
        if !context.excluded(occurred_ms, sub_ms_ns, self.cutoff_ns) {
            self.checkpoint.normalization.partial = true;
            self.evidence.push(Evidence {
                position: self.checkpoint.offset,
                occurred_ms,
                sub_ms_ns,
                reason: reason.to_owned(),
            });
        }
    }
}

/// Stable session identity shared by the private database and the ephemeral
/// activity catalogue. The caller must not persist the unprojected ID here.
pub fn session_key(source: Source, value: &str, platform: Platform) -> String {
    match source {
        Source::Codex => identity::digest(value, platform),
        Source::Claude => identity::claude_owner(value, None, platform).0,
    }
}

/// Share the collector's child identity without adding another usage event.
pub fn claude_agent_key(session: &str, agent: &str, platform: Platform) -> String {
    identity::claude_owner(session, Some(agent), platform).0
}
