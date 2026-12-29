//! Codex rollout metadata and cumulative token observations.

use crate::{
    Batch, Checkpoint, Context, Continuation, ImageEvent, MAX_LINE_BYTES, Observation, Platform,
    identity, normalize, wire,
};
use coderim_domain::{Usage, UsageEvent, pricing::HIGH_CONTEXT_THRESHOLD};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use sha2::{Digest, Sha256};
use std::borrow::Cow;

#[derive(Deserialize)]
struct Row<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(default)]
    timestamp: Value,
    #[serde(default)]
    ordinal: Value,
    #[serde(borrow)]
    payload: Option<&'a RawValue>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Metadata {
    id: Value,
    turn_id: Value,
    effort: Value,
    timestamp: Value,
    model: Value,
    cwd: Value,
    parent_thread_id: Value,
    source: Value,
    forked_from_id: Value,
    subagent_history_start_ordinal: Value,
}

#[derive(Deserialize)]
struct Message<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(default)]
    started_at: Value,
    #[serde(borrow)]
    info: Option<&'a RawValue>,
    #[serde(borrow)]
    thread_settings: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Info<'a> {
    #[serde(borrow)]
    last_token_usage: Option<&'a RawValue>,
    #[serde(borrow)]
    total_token_usage: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Counts {
    input_tokens: Value,
    cached_input_tokens: Value,
    output_tokens: Value,
    #[serde(default, deserialize_with = "wire::present")]
    cache_write_input_tokens: Option<Value>,
}

fn usage(raw: Option<&RawValue>, platform: Platform) -> Option<Usage> {
    let counts = wire::decode::<Counts>(raw)?;
    let cache_write = match counts.cache_write_input_tokens {
        Some(value) if platform == Platform::Mac => Some(wire::integer(&value, platform)?),
        Some(value) => wire::integer(&value, platform),
        None => None,
    };
    let usage = Usage {
        input: wire::integer(&counts.input_tokens, platform)?,
        cached: wire::integer(&counts.cached_input_tokens, platform)?,
        output: wire::integer(&counts.output_tokens, platform)?,
        cache_write,
    };
    usage.is_valid().then_some(usage)
}

#[derive(Deserialize)]
struct Response<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(default, borrow)]
    role: Cow<'a, str>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct ContentKind<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
}

fn images(
    response: &Response<'_>,
    platform: Platform,
    ordinal: Option<i64>,
) -> Option<(i64, String)> {
    if response.kind != "message" || response.role != "user" {
        return None;
    }
    let items: Vec<&RawValue> = serde_json::from_str(response.content?.get()).ok()?;
    let mut count = 0;
    let mut references = Sha256::new();
    for raw in items {
        if wire::decode::<ContentKind>(Some(raw)).is_some_and(|v| v.kind == "input_image") {
            count += 1;
            if ordinal.is_some() {
                continue;
            }
            // Text parts were skipped without decoding their bodies. Only a
            // digest of image references survives this function.
            if count > 1 {
                references.update(b"|");
            }
            let mut image: Value = serde_json::from_str(raw.get()).ok()?;
            let key = ["image_url", "url"].iter().find_map(|k| {
                let value = &image[*k];
                value.as_str().or_else(|| value["url"].as_str())
            });
            if let Some(reference) = key {
                references.update(reference.as_bytes());
            } else {
                // Do not depend on serde_json's preserve_order feature.
                image.sort_all_objects();
                references.update(image.to_string());
            }
        }
    }
    (count != 0).then(|| {
        (
            count,
            ordinal.map_or_else(
                || identity::hex(&references.finalize(), platform),
                |n| n.to_string(),
            ),
        )
    })
}

enum Parsed {
    Ignored,
    Session(Metadata, Option<i64>),
    Turn(Metadata, Option<jiff::Timestamp>, Option<i64>),
    Tier(String, jiff::Timestamp, Option<i64>),
    Task {
        started_ms: Option<i64>,
        ordinal: Option<i64>,
    },
    Response {
        image: Option<(i64, String)>,
        activity: Option<crate::conversation::Item>,
        stamp: jiff::Timestamp,
        ordinal: Option<i64>,
    },
    Token(Observation),
}

type ParseResult = Result<Parsed, &'static str>;

fn parse_event(row: &Row<'_>, platform: Platform) -> ParseResult {
    let Some(message) = wire::decode::<Message<'_>>(row.payload) else {
        return Ok(Parsed::Ignored);
    };
    let ordinal = wire::integer(&row.ordinal, platform);
    match message.kind.as_ref() {
        "thread_settings_applied" => {
            let tier = crate::conversation::speed(message.thread_settings);
            let time = wire::timestamp(&row.timestamp, platform);
            Ok(match tier.zip(time) {
                Some((tier, time)) => Parsed::Tier(tier, time, ordinal),
                None => Parsed::Ignored,
            })
        }
        "task_started" => {
            wire::timestamp(&row.timestamp, platform)
                .ok_or("task start is missing a valid timestamp")?;
            let started_ms = message
                .started_at
                .as_f64()
                .filter(|seconds| (0.0..253_402_300_800.0).contains(seconds))
                .map(|seconds| (seconds * 1000.0).floor() as i64);
            Ok(Parsed::Task {
                started_ms,
                ordinal,
            })
        }
        "token_count" => {
            let stamp = wire::timestamp(&row.timestamp, platform)
                .ok_or("token event is missing a valid timestamp")?;
            let info = wire::decode::<Info<'_>>(message.info)
                .ok_or("token event is missing usage info")?;
            let last = usage(info.last_token_usage, platform);
            let cumulative = usage(info.total_token_usage, platform);
            if last.is_none() && cumulative.is_none() {
                return Err("token event has no supported usage object");
            }
            Ok(Parsed::Token(Observation {
                occurred_ms: wire::milliseconds(stamp),
                sub_ms_ns: wire::sub_ms_ns(stamp),
                ordinal,
                last,
                cumulative,
            }))
        }
        _ => Ok(Parsed::Ignored),
    }
}

fn parse(line: &[u8], platform: Platform) -> ParseResult {
    if line.is_empty() {
        return Ok(Parsed::Ignored);
    }
    if line.len() > MAX_LINE_BYTES {
        return Err("line exceeds the 1 MiB safety limit");
    }
    if !wire::is_object(line) {
        return if serde_json::from_slice::<serde::de::IgnoredAny>(line).is_ok() {
            Err("missing event type")
        } else {
            Err("invalid JSON")
        };
    }
    let row: Row<'_> = serde_json::from_slice(line).map_err(|error| {
        if error.is_data() {
            "missing event type"
        } else {
            "invalid JSON"
        }
    })?;
    match row.kind.as_ref() {
        "session_meta" => {
            let metadata: Metadata =
                wire::decode(row.payload).ok_or("session metadata is missing payload")?;
            let time = wire::timestamp(&row.timestamp, platform)
                .or_else(|| wire::timestamp(&metadata.timestamp, platform))
                .map(wire::milliseconds);
            Ok(Parsed::Session(metadata, time))
        }
        "turn_context" => wire::decode(row.payload)
            .map(|metadata| {
                Parsed::Turn(
                    metadata,
                    wire::timestamp(&row.timestamp, platform),
                    wire::integer(&row.ordinal, platform),
                )
            })
            .ok_or("turn context is missing payload"),
        "event_msg" => parse_event(&row, platform),
        "response_item" => {
            let ordinal = match platform {
                Platform::Windows => row.ordinal.as_i64(),
                Platform::Mac => wire::integer(&row.ordinal, platform),
            };
            let Some(response) = wire::decode::<Response<'_>>(row.payload) else {
                return Ok(Parsed::Ignored);
            };
            let image = images(&response, platform, ordinal);
            let activity = crate::conversation::Item::codex(
                &response.kind,
                &response.role,
                response.content,
                row.payload,
            );
            if image.is_none() && activity.is_none() {
                return Ok(Parsed::Ignored);
            }
            let Some(stamp) = wire::timestamp(&row.timestamp, platform) else {
                return if image.is_some() {
                    Err("image metadata is missing a valid timestamp")
                } else {
                    Ok(Parsed::Ignored)
                };
            };
            let image = if let Some((count, key)) = image {
                let date = wire::image_time(stamp, &row.timestamp, platform)
                    .ok_or("image metadata is missing a valid timestamp")?;
                Some((count, format!("{date}|{key}")))
            } else {
                None
            };
            Ok(Parsed::Response {
                image,
                activity,
                stamp,
                ordinal,
            })
        }
        _ => Ok(Parsed::Ignored),
    }
}

/// Parse one token observation for contract consumers. The batch reader uses
/// the same decoder but also processes session, turn and replay boundaries.
pub fn parse_codex_token(
    line: &[u8],
    platform: Platform,
) -> Result<Option<Observation>, &'static str> {
    match parse(line, platform)? {
        Parsed::Token(sample) => Ok(Some(sample)),
        _ => Ok(None),
    }
}

fn identifier(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.contains('\0'))
}

fn parent_identity(value: &Value, owner: Option<&str>, platform: Platform) -> Option<String> {
    let parent = identifier(value)?;
    if !parent
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    let id = identity::digest(parent, platform);
    (Some(id.as_str()) != owner).then_some(id)
}

/// Spawn metadata can be embedded or serialized into the source field.
/// It links owners but does not itself mark a transcript as inherited.
fn spawned_by(source: &Value, owner: Option<&str>, platform: Platform) -> Option<String> {
    let decoded;
    let source = match source {
        Value::String(s) if s.trim_start().starts_with('{') => {
            decoded = serde_json::from_str::<Value>(s).ok()?;
            &decoded
        }
        value => value,
    };
    parent_identity(
        source.pointer("/subagent/thread_spawn/parent_thread_id")?,
        owner,
        platform,
    )
}

fn apply_metadata(
    checkpoint: &mut Checkpoint,
    metadata: &Metadata,
    context: &Context<'_>,
    platform: Platform,
) {
    if let Some(model) = identifier(&metadata.model).map(str::trim).filter(|m| {
        !m.is_empty()
            && m.len() <= 128
            && m.chars()
                .all(|ch| ch.is_alphanumeric() || ".-_".contains(ch))
    }) {
        checkpoint.model = Some(model.to_lowercase());
    }
    if let Some((id, name)) = metadata
        .cwd
        .as_str()
        .and_then(|cwd| identity::project(cwd, context.project_key, platform))
    {
        checkpoint.project_id = Some(id);
        checkpoint.project_name = Some(name);
    }
}

fn apply_session(
    checkpoint: &mut Checkpoint,
    metadata: &Metadata,
    started_ms: Option<i64>,
    context: &Context<'_>,
    platform: Platform,
) {
    if checkpoint.saw_metadata {
        // A nested session header starts a replay, not a change of owner.
        checkpoint.replay_complete = !checkpoint.inherits_history;
        return;
    }
    checkpoint.saw_metadata = true;
    if let Some(id) = identifier(&metadata.id) {
        checkpoint.session_id = Some(identity::digest(id, platform));
    }
    let owner = checkpoint.session_id.as_deref();
    let explicit_parent = parent_identity(&metadata.parent_thread_id, owner, platform);
    checkpoint.session_started_ms = started_ms;
    checkpoint.history_end_ordinal =
        wire::integer(&metadata.subagent_history_start_ordinal, platform);
    checkpoint.inherits_history = checkpoint.history_end_ordinal.is_some()
        || explicit_parent.is_some()
        || identifier(&metadata.forked_from_id).is_some();
    checkpoint.parent_id =
        explicit_parent.or_else(|| spawned_by(&metadata.source, owner, platform));
    checkpoint.replay_complete = !checkpoint.inherits_history;
    apply_metadata(checkpoint, metadata, context, platform);
}

enum Boundary {
    Task(i64),
    Image(i64),
}

fn inherited(
    checkpoint: &mut Checkpoint,
    ordinal: Option<i64>,
    boundary: Option<Boundary>,
) -> bool {
    if !checkpoint.inherits_history || checkpoint.replay_complete {
        return false;
    }
    checkpoint.replay_complete =
        match checkpoint.history_end_ordinal {
            Some(last) => ordinal.is_some_and(|value| value > last),
            None => checkpoint
                .session_started_ms
                .zip(boundary)
                .is_some_and(|(session, time)| match time {
                    Boundary::Task(task) => task.div_euclid(1000) >= session.div_euclid(1000),
                    Boundary::Image(image) => image >= session,
                }),
        };
    !checkpoint.replay_complete
}

pub(crate) fn consume(batch: &mut Batch, line: &[u8], context: &Context<'_>, platform: Platform) {
    let state = &mut batch.checkpoint;
    match parse(line, platform) {
        Ok(Parsed::Ignored) => {}
        Ok(Parsed::Session(metadata, started_ms)) => {
            apply_session(state, &metadata, started_ms, context, platform);
        }
        Ok(Parsed::Turn(metadata, time, ordinal)) => {
            apply_metadata(state, &metadata, context, platform);
            if let Some(time) = time
                && let Some(model) = metadata.model.as_str()
                && let Some(item) = crate::conversation::Item::turn(
                    model,
                    metadata.turn_id.as_str(),
                    metadata.effort.as_str(),
                )
            {
                item.apply(batch, context, platform, time, ordinal);
            }
        }
        Ok(Parsed::Tier(tier, time, ordinal)) => {
            crate::conversation::Item::tier(tier).apply(batch, context, platform, time, ordinal);
        }
        Ok(Parsed::Task {
            started_ms,
            ordinal,
        }) => {
            inherited(state, ordinal, started_ms.map(Boundary::Task));
        }
        Ok(Parsed::Response {
            image,
            activity,
            stamp,
            ordinal,
        }) => {
            if let Some(item) = activity {
                item.apply(batch, context, platform, stamp, ordinal);
            }
            let Some((count, id_part)) = image else {
                return;
            };
            let state = &mut batch.checkpoint;
            let occurred_ms = wire::milliseconds(stamp);
            let sub_ms_ns = wire::sub_ms_ns(stamp);
            let image_boundary =
                (platform == Platform::Windows).then_some(Boundary::Image(occurred_ms));
            if inherited(state, ordinal, image_boundary)
                || context.excluded(occurred_ms, sub_ms_ns, batch.cutoff_ns)
            {
                return;
            }
            let session = state.session_id.as_deref().unwrap_or("unknown");
            state.image_count = state.image_count.saturating_add(count);
            batch.images.push(ImageEvent {
                id: identity::digest(&format!("images|{session}|{id_part}"), platform),
                session_id: state.session_id.clone(),
                occurred_ms,
                sub_ms_ns,
                count,
                position: state.offset,
            });
        }
        Ok(Parsed::Token(sample)) => consume_token(batch, sample, context, platform),
        Err(reason) => {
            let time = serde_json::from_slice::<Row<'_>>(line)
                .ok()
                .and_then(|row| wire::timestamp(&row.timestamp, platform))
                .map(|at| (wire::milliseconds(at), wire::sub_ms_ns(at)));
            batch.record(context, time, reason);
        }
    }
}

fn same_counters(a: Usage, b: Usage) -> bool {
    (a.input, a.cached, a.output) == (b.input, b.cached, b.output)
}

fn enrich(batch: &mut Batch, sample: Observation, previous: Option<Usage>, context: &Context<'_>) {
    // Repeated cumulative snapshots can fill an unknown cache-write count on
    // exactly the last delta. Never increment usage for the enrichment.
    let Some(enriched) = sample.last else {
        return;
    };
    let Some(event) = batch.checkpoint.last_event.as_mut() else {
        return;
    };
    if context.excluded(event.occurred_ms, event.sub_ms_ns, batch.cutoff_ns)
        || event.session_id != batch.checkpoint.session_id
        || !same_counters(event.usage, enriched)
        || !sample
            .cumulative
            .zip(previous)
            .is_some_and(|(a, b)| same_counters(a, b))
    {
        return;
    }
    let writes = event.usage.cache_write.or(enriched.cache_write);
    let high = event.high_context.or_else(|| {
        (writes == enriched.cache_write).then_some(event.usage.input > HIGH_CONTEXT_THRESHOLD)
    });
    if writes == event.usage.cache_write && high == event.high_context {
        return;
    }
    event.usage.cache_write = writes;
    event.high_context = high;
    if let Some(last) = batch.events.last_mut().filter(|last| last.id == event.id) {
        last.usage = event.usage;
        last.high_context = high;
    } else {
        // Re-emit the same key for the database to update across batches.
        batch.events.push(event.clone());
    }
}

fn consume_token(
    batch: &mut Batch,
    sample: Observation,
    context: &Context<'_>,
    platform: Platform,
) {
    let state = &mut batch.checkpoint;
    let replay = inherited(state, sample.ordinal, None);
    let before = state.normalization;
    let previous = before.high_water;
    // Inherited observations and cleared history still seed the counter so
    // only the next newly attributable delta can be counted.
    let result = normalize(&mut state.normalization, &sample, platform);
    if replay || context.excluded(sample.occurred_ms, sample.sub_ms_ns, batch.cutoff_ns) {
        return;
    }
    let crosses_clear = before
        .last_observed_ms
        .is_some_and(|at| context.excluded(at, before.last_sub_ms_ns, batch.cutoff_ns));
    if (crosses_clear || previous.is_none())
        && sample.last.is_none_or(|last| last.total() == 0)
        && let Some(total) = sample.cumulative
        && total.is_valid()
        && total.total() > 0
        && (result.delta.is_some() || previous.is_none())
    {
        // A pre-clear prefix may omit the last deleted turn. Keep this
        // observation outside the visible ledger until the database can
        // verify its predecessor, even if the prefix is the first file read.
        state.last_event = None;
        batch.boundary = Some(crate::BoundaryCandidate {
            event: project_token(state, &sample, platform, Usage::ZERO),
            total,
            ordinal: sample.ordinal,
            before,
        });
        if context.cutoff_ms.is_none() {
            batch.record(
                context,
                Some((sample.occurred_ms, sample.sub_ms_ns)),
                crate::UNRESOLVED_BASELINE,
            );
        }
        return;
    }
    if let Some(reason) = result.diagnostic
        && reason != "out-of-order token snapshot ignored"
    {
        batch.record(
            context,
            Some((sample.occurred_ms, sample.sub_ms_ns)),
            reason,
        );
    }
    let Some(mut delta) = result.delta else {
        if platform == Platform::Mac && previous.is_none() && result.diagnostic.is_some() {
            batch.continuation = continuation(&batch.checkpoint, &sample);
        } else if result.diagnostic.is_none() {
            enrich(batch, sample, previous, context);
        }
        return;
    };
    // If a file skips observations across a clear, its full delta can
    // contain already deleted turns. Attribute only the explicit final
    // turn. Any intermediate post-clear turn can still arrive on its own
    // ID in a more complete copy. Keep the full counter as the watermark.
    if crosses_clear
        && result.diagnostic.is_none()
        && let Some(last) = sample.last
        && preceding_usage(delta, last).is_some()
    {
        delta = last;
    }
    let state = &mut batch.checkpoint;
    let event = project_token(state, &sample, platform, delta);
    if result.diagnostic.is_none()
        && let Some(total) = sample.cumulative
    {
        batch.counters.push(crate::CounterStep {
            index: batch.events.len(),
            before,
            total,
            last: sample.last,
            ordinal: sample.ordinal,
        });
    }
    state.last_event =
        (delta.cache_write.is_none() || event.high_context.is_none()).then(|| event.clone());
    batch.events.push(event);
}

fn preceding_usage(cumulative: Usage, last: Usage) -> Option<Usage> {
    if !cumulative.is_valid() || !last.is_valid() || last.total() == 0 {
        return None;
    }
    let required_previous = Usage {
        input: cumulative.input - last.input,
        cached: cumulative.cached - last.cached,
        cache_write: cumulative
            .cache_write
            .zip(last.cache_write)
            .map(|(a, b)| a - b),
        output: cumulative.output - last.output,
    };
    (required_previous.is_valid() && required_previous.total() > 0).then_some(required_previous)
}

fn continuation(state: &Checkpoint, sample: &Observation) -> Option<Continuation> {
    state.session_id.as_ref()?;
    let last = sample.last?;
    let required_previous = preceding_usage(sample.cumulative?, last)?;
    Some(Continuation {
        event: project_token(state, sample, Platform::Mac, last),
        required_previous,
        sub_ms_ns: sample.sub_ms_ns,
        without_last: Some(identity::codex_event(
            state.session_id.as_deref(),
            &Observation {
                last: None,
                ..*sample
            },
            Platform::Mac,
        )),
    })
}

fn project_token(
    state: &Checkpoint,
    sample: &Observation,
    platform: Platform,
    delta: Usage,
) -> UsageEvent {
    UsageEvent {
        id: identity::codex_event(state.session_id.as_deref(), sample, platform),
        provider: "codex".to_owned(),
        occurred_ms: sample.occurred_ms,
        sub_ms_ns: sample.sub_ms_ns,
        session_id: state.session_id.clone(),
        parent_id: state.parent_id.clone(),
        model: state.model.clone(),
        project_id: state.project_id.clone(),
        project_name: state.project_name.clone(),
        usage: delta,
        high_context: if delta.input <= HIGH_CONTEXT_THRESHOLD {
            Some(false)
        } else {
            (sample.last == Some(delta)).then_some(true)
        },
        position: state.offset,
    }
}
