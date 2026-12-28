//! Transient projections for local conversation charts. No message text,
//! tool arguments, paths, account data or raw event identifiers reach Batch.
use crate::{Batch, Context, Platform, identity, wire};
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::value::RawValue;
use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Message,
    Tool,
    Skill,
    /// One model turn, not a second user message or a tool invocation.
    Turn {
        effort: Option<String>,
        speed: Option<String>,
    },
    /// A Codex speed change applies to later turns in this source.
    Tier,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub kind: Kind,
    pub id: String,
    /// Legacy Claude response tombstone shared by every streamed block.
    pub owner: Option<String>,
    pub session: String,
    pub label: String,
    pub occurred_ms: i64,
    pub sub_ms_ns: u32,
    pub agent: bool,
}

fn name(value: &str) -> Option<&str> {
    (!value.is_empty()
        && value.len() <= 128
        && value.chars().any(char::is_alphanumeric)
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || "._:-".contains(c)))
    .then_some(value)
}

fn preference(raw: &str) -> Option<String> {
    let raw = name(raw)?;
    if raw.len() > 32 || !raw.is_ascii() {
        return None;
    }
    let mut label = raw.to_ascii_lowercase();
    label[..1].make_ascii_uppercase();
    Some(match label.as_str() {
        "Priority" | "Fast" => "Fast".into(),
        "Default" | "Standard" => "Standard".into(),
        "Xhigh" => "Extra High".into(),
        _ => label,
    })
}

#[derive(Deserialize)]
struct Settings<'a> {
    #[serde(borrow)]
    service_tier: Option<Cow<'a, str>>,
    #[serde(borrow)]
    speed: Option<Cow<'a, str>>,
}

pub(crate) fn speed(settings: Option<&RawValue>) -> Option<String> {
    let settings = wire::decode::<Settings<'_>>(settings)?;
    preference(&settings.speed.or(settings.service_tier)?)
}

fn tool(raw: &str) -> Option<&str> {
    let value = if let Some(rest) = raw.strip_prefix("mcp__") {
        let server = rest.split("__").next()?;
        server.strip_prefix("claude_ai_").unwrap_or(server)
    } else {
        raw
    };
    name(value)
}

fn skill(value: &RawValue) -> Option<&str> {
    let raw = value.get();
    // Windows paths inside a JSON-encoded command may escape a directory
    // separator twice. Extract only the name directly above SKILL.md.
    let separators = ['/', '\\'];
    raw.match_indices("skills").find_map(|(start, marker)| {
        let path = &raw[start + marker.len()..];
        if !raw[..start].ends_with(separators) || !path.starts_with(separators) {
            return None;
        }
        let (label, rest) = path.trim_start_matches(separators).split_once(separators)?;
        let tail = rest
            .trim_start_matches(separators)
            .strip_prefix("SKILL.md")?;
        if tail
            .trim_start_matches('\\')
            .starts_with(|c: char| c.is_alphanumeric() || "_-./".contains(c))
        {
            return None;
        }
        name(label)
    })
}

// Parse only the discriminator and the first text prefix. No transcript
// fragment is included in a deduplication key or checkpoint.
#[derive(Deserialize)]
struct Part<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(default, borrow)]
    text: Option<Cow<'a, str>>,
}
fn user_text(content: Option<&RawValue>, codex: bool) -> bool {
    let Some(raw) = content.map(RawValue::get) else {
        return false;
    };
    if raw.starts_with('"') {
        return !codex && raw.len() > 2;
    }
    let Ok(items) = serde_json::from_str::<Vec<&RawValue>>(raw) else {
        return false;
    };
    let mut person = None;
    for item in items {
        let Some(part) = wire::decode::<Part<'_>>(Some(item)) else {
            continue;
        };
        if part.kind == "tool_result" {
            return false;
        }
        if matches!(part.kind.as_ref(), "text" | "input_text")
            && person.is_none()
            && let Some(value) = part.text
        {
            let text = value.trim_start();
            person = Some(
                !text.is_empty()
                    && (!codex || (!text.starts_with('<') && !text.starts_with("# AGENTS"))),
            );
        }
    }
    person.unwrap_or(false)
}

pub(crate) struct Row<'a> {
    pub session: Option<&'a str>,
    pub platform: Platform,
    pub time: Timestamp,
    pub agent: bool,
    pub ordinal: Option<i64>,
}

impl Row<'_> {
    pub(crate) fn push(
        &self,
        batch: &mut Batch,
        context: &Context<'_>,
        kind: Kind,
        label: &str,
        id: Option<&str>,
        block: usize,
    ) {
        let ms = wire::milliseconds(self.time);
        let ns = wire::sub_ms_ns(self.time);
        let excluded = context.excluded(ms, ns, batch.cutoff_ns);
        if excluded && kind == Kind::Tier {
            return;
        }
        let session = self
            .session
            .map(str::to_owned)
            .or_else(|| {
                // A Claude user row may omit the session. The store associates
                // it with the following answer before deduplicating archives.
                (context.source == crate::Source::Claude && kind == Kind::Message).then(String::new)
            })
            .unwrap_or_else(|| identity::digest(context.filename, self.platform));
        let id = if kind == Kind::Tier {
            String::new()
        } else {
            let key = if let Some(raw) = id.filter(|v| !v.is_empty() && v.len() <= 256) {
                format!("id:{raw}")
            } else if let Some(n) = self.ordinal {
                format!("ordinal:{n}:{block}")
            } else {
                format!("line:{ms}:{ns}:{}:{block}", batch.checkpoint.offset)
            };
            let category = match kind {
                Kind::Message => "message",
                Kind::Turn { .. } => "turn",
                _ => "call",
            };
            identity::digest(
                &format!("conversation-v1|{session}|{category}|{key}"),
                self.platform,
            )
        };
        if excluded {
            batch.conversation_excluded.push(id);
            return;
        }
        batch.conversation.push(Event {
            kind,
            id,
            owner: None,
            session: if self.session.is_none() && context.source == crate::Source::Claude {
                String::new()
            } else {
                session
            },
            label: label.into(),
            occurred_ms: ms,
            sub_ms_ns: ns,
            agent: self.agent,
        });
    }
}

#[derive(Deserialize)]
struct ToolCall<'a> {
    #[serde(borrow)]
    name: Cow<'a, str>,
    #[serde(borrow)]
    id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    call_id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    arguments: Option<&'a RawValue>,
    #[serde(borrow)]
    input: Option<&'a RawValue>,
}

pub(crate) struct Item {
    kind: Kind,
    label: String,
    id: Option<String>,
    skill: Option<String>,
}
impl Item {
    pub(crate) fn tier(speed: String) -> Self {
        Self {
            kind: Kind::Tier,
            label: speed,
            id: None,
            skill: None,
        }
    }

    pub(crate) fn turn(model: &str, id: Option<&str>, effort: Option<&str>) -> Option<Self> {
        Some(Self {
            kind: Kind::Turn {
                effort: effort.and_then(preference),
                speed: None,
            },
            label: name(model)?.to_string(),
            id: id.filter(|s| s.len() <= 256).map(str::to_owned),
            skill: None,
        })
    }
    pub(crate) fn codex(
        kind: &str,
        role: &str,
        content: Option<&RawValue>,
        payload: Option<&RawValue>,
    ) -> Option<Self> {
        match kind {
            "message" if role == "user" && user_text(content, true) => Some(Self {
                kind: Kind::Message,
                label: String::new(),
                id: None,
                skill: None,
            }),
            "function_call" | "custom_tool_call" => {
                let call: ToolCall<'_> = wire::decode(payload)?;
                Some(Self {
                    kind: Kind::Tool,
                    label: tool(&call.name)?.into(),
                    id: call
                        .call_id
                        .or(call.id)
                        .filter(|s| s.len() <= 256)
                        .map(Cow::into_owned),
                    skill: call
                        .arguments
                        .or(call.input)
                        .and_then(skill)
                        .map(str::to_string),
                })
            }
            _ => None,
        }
    }
    pub(crate) fn apply(
        self,
        batch: &mut Batch,
        context: &Context<'_>,
        platform: Platform,
        time: Timestamp,
        ordinal: Option<i64>,
    ) {
        let state = &batch.checkpoint;
        let agent = state.parent_id.is_some();
        if self.kind == Kind::Message && agent {
            return;
        }
        // Ignore copied parent history without advancing the accounting
        // parser's replay fence. A tool generated by a child is still real.
        if state.inherits_history
            && !state.replay_complete
            && (state
                .history_end_ordinal
                .zip(ordinal)
                .is_some_and(|(end, n)| n <= end)
                || state
                    .session_started_ms
                    .is_some_and(|start| wire::milliseconds(time) < start))
        {
            return;
        }
        let session = state.session_id.clone();
        let row = Row {
            session: session.as_deref(),
            agent,
            platform,
            time,
            ordinal,
        };
        let label = if self.kind == Kind::Message {
            state.model.clone().unwrap_or_else(|| "Unknown".into())
        } else {
            self.label
        };
        row.push(batch, context, self.kind, &label, self.id.as_deref(), 0);
        if let Some(skill) = self.skill {
            row.push(batch, context, Kind::Skill, &skill, self.id.as_deref(), 0);
        }
    }
}

#[derive(Deserialize)]
struct Skill<'a> {
    #[serde(borrow)]
    skill: Cow<'a, str>,
}

impl Row<'_> {
    pub(crate) fn claude_user(
        &self,
        batch: &mut Batch,
        context: &Context<'_>,
        content: Option<&RawValue>,
        id: Option<&str>,
    ) {
        if !self.agent && user_text(content, false) {
            self.push(batch, context, Kind::Message, "Unknown", id, 0);
        }
    }
    pub(crate) fn claude_answer(
        &self,
        batch: &mut Batch,
        context: &Context<'_>,
        content: Option<&RawValue>,
        model: Option<&str>,
        id: Option<&str>,
        usage: Option<&RawValue>,
    ) {
        if !self.agent
            && let Some(label) = model.and_then(name)
        {
            self.push(
                batch,
                context,
                Kind::Turn {
                    effort: None,
                    speed: speed(usage),
                },
                label,
                id,
                0,
            );
        }
        let Some(raw) = content
            .map(RawValue::get)
            .filter(|s| s.contains("tool_use"))
        else {
            return;
        };
        let Ok(items) = serde_json::from_str::<Vec<&RawValue>>(raw) else {
            return;
        };
        for (index, block) in items.into_iter().enumerate() {
            if !wire::decode::<Part<'_>>(Some(block)).is_some_and(|p| p.kind == "tool_use") {
                continue;
            }
            let Some(call) = wire::decode::<ToolCall<'_>>(Some(block)) else {
                continue;
            };
            let Some(label) = tool(&call.name) else {
                continue;
            };
            self.push(batch, context, Kind::Tool, label, call.id.as_deref(), index);
            if call.name == "Skill"
                && let Some(info) = wire::decode::<Skill<'_>>(call.input)
                && let Some(label) = name(&info.skill)
            {
                self.push(
                    batch,
                    context,
                    Kind::Skill,
                    label,
                    call.id.as_deref(),
                    index,
                );
            }
        }
    }
}
