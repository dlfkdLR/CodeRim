//! Claude usage is per response. Text and tool blocks may repeat the same
//! message, and stream revisions can advance individual counters separately.

use crate::{Batch, Context, Platform, identity, wire};
use coderim_domain::{Usage, UsageEvent};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use std::{borrow::Cow, collections::HashMap};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(default)]
    timestamp: Value,
    #[serde(default)]
    session_id: Value,
    #[serde(default)]
    agent_id: Value,
    #[serde(default)]
    cwd: Value,
    #[serde(default)]
    is_api_error_message: Value,
    #[serde(default)]
    is_sidechain: Value,
    #[serde(default)]
    is_meta: Value,
    #[serde(default)]
    uuid: Value,
    #[serde(borrow)]
    message: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Message<'a> {
    #[serde(default)]
    model: Value,
    #[serde(default)]
    role: Value,
    #[serde(default)]
    id: Value,
    #[serde(default, borrow, deserialize_with = "raw_usage")]
    usage: Option<&'a RawValue>,
    // Borrowed only to classify a human message or a tool block, never
    // retained in accounting events or checkpoints.
    #[serde(borrow)]
    content: Option<&'a RawValue>,
}

// Explicit null on an accounting row indicates lost data. A missing usage
// property is normal in intermediate stream blocks.
fn raw_usage<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<&'de RawValue>, D::Error> {
    <&RawValue>::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
struct Counts {
    input_tokens: i64,
    output_tokens: i64,
    #[serde(default, deserialize_with = "wire::present")]
    cache_read_input_tokens: Option<Value>,
    #[serde(default, deserialize_with = "wire::present")]
    cache_creation_input_tokens: Option<Value>,
}

impl Counts {
    fn usage(self, platform: Platform) -> Option<Usage> {
        let optional = |value: Option<Value>| match value {
            None => Some(0),
            Some(Value::Null) if platform == Platform::Mac => Some(0),
            Some(value) => value.as_i64(),
        };
        let read = optional(self.cache_read_input_tokens)?;
        let write = optional(self.cache_creation_input_tokens)?;
        let input = self.input_tokens;
        let output = self.output_tokens;
        if ![input, read, write, output]
            .iter()
            .all(|n| (0..=wire::MAX_COMPONENT).contains(n))
        {
            return None;
        }
        // Top-level cache counters are disjoint from input. Nested TTL and
        // thinking counters only describe parts of the top-level counts.
        Some(Usage {
            input: input + read + write,
            cached: read,
            cache_write: Some(write),
            output,
        })
    }
}

fn identifier(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

fn message_field(text: &str, platform: Platform) -> bool {
    match platform {
        Platform::Mac => identifier(text),
        Platform::Windows => {
            !text.is_empty() && text.len() <= 512 && !text.chars().any(char::is_control)
        }
    }
}

fn project_event(
    row: &Row<'_>,
    message: &Message<'_>,
    context: &Context<'_>,
    platform: Platform,
    position: u64,
    stamp: Option<jiff::Timestamp>,
) -> Option<UsageEvent> {
    let session = row.session_id.as_str().filter(|s| identifier(s))?;
    let message_id = message.id.as_str().filter(|s| message_field(s, platform))?;
    let model = message
        .model
        .as_str()
        .filter(|s| message_field(s, platform))?;
    if message.role != "assistant"
        || (platform == Platform::Mac
            && (!matches!(row.is_api_error_message, Value::Bool(_) | Value::Null)
                || !matches!(row.agent_id, Value::String(_) | Value::Null)
                || !matches!(row.cwd, Value::String(_) | Value::Null)))
    {
        return None;
    }
    let stamp = stamp?;
    let usage = wire::decode::<Counts>(message.usage)?.usage(platform)?;
    let agent = row.agent_id.as_str().filter(|s| identifier(s)).or_else(|| {
        let name = identity::stem(context.filename);
        (name.starts_with("agent-") && identifier(name)).then_some(name)
    });
    let (session_id, parent_id) = identity::claude_owner(session, agent, platform);
    let (project_id, project_name) = row
        .cwd
        .as_str()
        .and_then(|cwd| identity::project(cwd, context.project_key, platform))
        .unzip();
    Some(UsageEvent {
        id: identity::claude_message(message_id, platform),
        provider: "claude".to_owned(),
        occurred_ms: wire::milliseconds(stamp),
        sub_ms_ns: wire::sub_ms_ns(stamp),
        session_id: Some(session_id),
        parent_id,
        model: Some(model.to_ascii_lowercase()),
        project_id,
        project_name,
        usage,
        high_context: None,
        position,
    })
}

pub(crate) fn consume(
    batch: &mut Batch,
    line: &[u8],
    context: &Context<'_>,
    platform: Platform,
    revisions: &mut HashMap<String, usize>,
) {
    if !wire::is_object(line) {
        batch.record(context, None, "malformed Claude JSONL row");
        return;
    }
    let Ok(row) = serde_json::from_slice::<Row<'_>>(line) else {
        batch.record(context, None, "malformed Claude JSONL row");
        return;
    };
    if !matches!(row.kind.as_ref(), "assistant" | "user") || row.is_api_error_message == true {
        return;
    }
    let Some(message) = wire::decode::<Message<'_>>(row.message) else {
        return;
    };
    let stamp = wire::timestamp(&row.timestamp, platform);
    if let Some(time) = stamp {
        let agent = row.is_sidechain == true
            || row.agent_id.as_str().is_some_and(identifier)
            || identity::stem(context.filename).starts_with("agent-");
        let session = row
            .session_id
            .as_str()
            .filter(|id| identifier(id))
            .map(|id| identity::claude_owner(id, None, platform).0);
        let projection = crate::conversation::Row {
            session: session.as_deref(),
            agent,
            platform,
            time,
            ordinal: None,
        };
        if row.kind == "user" && row.is_meta != true && message.role == "user" {
            projection.claude_user(batch, context, message.content, row.uuid.as_str());
        } else if row.kind == "assistant" && message.role == "assistant" {
            let start = batch.conversation.len();
            projection.claude_answer(
                batch,
                context,
                message.content,
                message.model.as_str(),
                message.id.as_str(),
                message.usage,
            );
            if let Some(id) = message.id.as_str().filter(|id| message_field(id, platform)) {
                let owner = identity::claude_message(id, platform);
                for event in &mut batch.conversation[start..] {
                    event.owner = Some(owner.clone());
                }
            }
        }
    }
    if row.kind != "assistant" {
        return;
    }
    if !message
        .model
        .as_str()
        .is_some_and(|s| s.starts_with("claude-"))
    {
        return;
    }
    // Clearing a response must cover every streamed revision, even if its
    // oldest block predates token reporting or has damaged counters.
    if context.cutoff_ms.is_some()
        && message.role == "assistant"
        && let Some(id) = message.id.as_str().filter(|s| message_field(s, platform))
        && stamp.is_some_and(|at| {
            context.excluded(wire::milliseconds(at), wire::sub_ms_ns(at), batch.cutoff_ns)
        })
    {
        batch
            .excluded_ids
            .push(identity::claude_message(id, platform));
        return;
    }
    if message.usage.is_none() && platform == Platform::Mac {
        return;
    }
    let Some(mut event) = project_event(
        &row,
        &message,
        context,
        platform,
        batch.checkpoint.offset,
        stamp,
    ) else {
        batch.record(
            context,
            stamp.map(|at| (wire::milliseconds(at), wire::sub_ms_ns(at))),
            "rejected Claude accounting row",
        );
        return;
    };
    debug_assert!(!context.excluded(event.occurred_ms, event.sub_ms_ns, batch.cutoff_ns));
    let state = &mut batch.checkpoint;
    if state.session_id == event.session_id {
        event.project_id = event.project_id.or_else(|| state.project_id.clone());
        event.project_name = event.project_name.or_else(|| state.project_name.clone());
        state.session_started_ms = Some(
            state
                .session_started_ms
                .unwrap_or(event.occurred_ms)
                .min(event.occurred_ms),
        );
    } else {
        state.session_started_ms = Some(event.occurred_ms);
    }
    state.session_id.clone_from(&event.session_id);
    state.parent_id.clone_from(&event.parent_id);
    state.model.clone_from(&event.model);
    state.project_id.clone_from(&event.project_id);
    state.project_name.clone_from(&event.project_name);

    if let Some(index) = revisions.get(&event.id) {
        merge_claude(&mut batch.events[*index], &event);
    } else {
        revisions.insert(event.id.clone(), batch.events.len());
        batch.events.push(event);
    }
}

/// Upsert revisions of one response across batches or copied logs. Returns
/// whether the retained projection changed. A child can supersede exactly
/// its parent, never an unrelated owner with a colliding message ID.
pub fn merge_claude(first: &mut UsageEvent, next: &UsageEvent) -> bool {
    if first.id != next.id
        || first.provider != "claude"
        || next.provider != "claude"
        || !first.usage.is_valid()
        || !next.usage.is_valid()
    {
        return false;
    }
    let plain = |u: Usage| u.input - u.cached - u.cache_write.unwrap_or(0);
    let cached = first.usage.cached.max(next.usage.cached);
    let writes = first.usage.cache_write.max(next.usage.cache_write);
    let Some(input) = plain(first.usage)
        .max(plain(next.usage))
        .checked_add(cached)
        .and_then(|v| v.checked_add(writes.unwrap_or(0)))
    else {
        return false;
    };
    let usage = Usage {
        input,
        cached,
        cache_write: writes,
        output: first.usage.output.max(next.usage.output),
    };
    let earliest = first.instant().min(next.instant());
    let promote =
        first.parent_id.is_none() && next.parent_id.is_some() && first.session_id == next.parent_id;
    let mut changed = promote || first.usage != usage || first.instant() != earliest;
    if promote {
        let inherited = next
            .project_id
            .is_none()
            .then(|| (first.project_id.clone(), first.project_name.clone()));
        first.clone_from(next);
        if let Some((id, name)) = inherited {
            first.project_id = id;
            first.project_name = name;
        }
    } else if first.project_id.is_none()
        && next.project_id.is_some()
        && (first.session_id == next.session_id
            || (first.parent_id.is_some() && first.parent_id == next.session_id))
    {
        first.project_id.clone_from(&next.project_id);
        first.project_name.clone_from(&next.project_name);
        changed = true;
    }
    first.usage = usage;
    (first.occurred_ms, first.sub_ms_ns) = earliest;
    changed
}
