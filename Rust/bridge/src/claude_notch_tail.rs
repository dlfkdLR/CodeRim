//! Resolve the latest visible Claude turn and model in a bounded, locally supplied tail.
//! Foundation handles individual records with platform-specific string, number or JSON behavior.
#[path = "claude_subagents.rs"]
mod children;
#[path = "claude_session_registry.rs"]
mod registry;
#[path = "claude_tool_history.rs"]
mod tool_history;

use crate::json_compat::{Object, supported_strings};
use memchr::memmem;
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{ffi::c_void, slice};

const EVENT: u8 = 1;
const MODEL: u8 = 2;
const QUEUED: u8 = 4;

#[derive(Deserialize)]
struct Row<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
    #[serde(rename = "isSidechain")]
    sidechain: Option<bool>,
    timestamp: Option<&'a str>,
    subtype: Option<&'a str>,
    #[serde(borrow)]
    message: Option<Object<Message<'a>>>,
}

#[derive(Deserialize)]
struct Message<'a> {
    model: Option<&'a str>,
    stop_reason: Option<&'a str>,
    #[serde(borrow)]
    usage: Option<Object<Speed<'a>>>,
    content: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Speed<'a> {
    speed: Option<&'a str>,
}

#[derive(Deserialize)]
struct Block<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
    text: Option<&'a str>,
}

#[derive(Deserialize)]
struct QueueRow<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
    operation: Option<&'a str>,
    timestamp: Option<&'a str>,
}

enum QueueReading {
    Skip,
    Date(f64),
}

fn queued(line: &[u8]) -> Option<QueueReading> {
    if !supported_strings::<true>(line, |part| std::str::from_utf8(part).is_ok()) {
        return None;
    }
    let Object(row): Object<QueueRow<'_>> = serde_json::from_slice(line).ok()?;
    if row.kind != Some("queue-operation") || row.operation != Some("enqueue") {
        return Some(QueueReading::Skip);
    }
    let Some(stamp) = row.timestamp else {
        return Some(QueueReading::Skip);
    };
    // The released queue uses ISO8601DateFormatter with fractional seconds.
    // Keep every other spelling with the OS, including whole seconds.
    let bytes = stamp.as_bytes();
    if bytes.get(19) != Some(&b'.') {
        return None;
    }
    crate::log_timestamp::parse(bytes, true).map(QueueReading::Date)
}

#[derive(Default)]
struct Reading<'a> {
    // 0 means no event, 1 means in flight and 2 means finished.
    turn: u8,
    timestamp: Option<&'a str>,
    model: Option<&'a str>,
    fast: bool,
}

fn interrupted(text: &str) -> Option<bool> {
    const PREFIX: &str = "[Request interrupted by user";
    match text.strip_prefix(PREFIX) {
        // Swift compares Characters. A combining scalar at the end of the prefix
        // can change whether it is a prefix of the displayed string.
        Some(rest) if !rest.as_bytes().first().is_none_or(u8::is_ascii) => None,
        Some(_) => Some(true),
        None => Some(false),
    }
}

fn finished(kind: &str, message: Option<&Message<'_>>) -> Option<bool> {
    let Some(msg) = message else {
        return Some(false);
    };
    let content = msg.content.map(RawValue::get);
    if kind == "user" {
        return match content {
            Some(s) if s.starts_with('"') => interrupted(serde_json::from_str::<&str>(s).ok()?),
            Some(s) if s.starts_with('[') => {
                let blocks: Vec<Object<Block<'_>>> = serde_json::from_str(s).ok()?;
                for Object(block) in blocks {
                    if interrupted(block.text.unwrap_or(""))? {
                        return Some(true);
                    }
                }
                Some(false)
            }
            _ => Some(false),
        };
    }
    if !matches!(
        msg.stop_reason,
        Some("end_turn" | "stop_sequence" | "max_tokens")
    ) {
        return Some(false);
    }
    if let Some(s) = content.filter(|s| s.starts_with('[')) {
        let blocks: Vec<Object<Block<'_>>> = serde_json::from_str(s).ok()?;
        return Some(!matches!(
            blocks.last().and_then(|b| b.0.kind),
            Some("thinking" | "redacted_thinking" | "tool_use")
        ));
    }
    Some(true)
}

fn project(line: &[u8], wanted: u8) -> Option<Reading<'_>> {
    let mut result = Reading::default();
    if !supported_strings::<true>(line, |part| std::str::from_utf8(part).is_ok()) {
        return None;
    }
    let Object(row): Object<Row<'_>> = serde_json::from_slice(line).ok()?;
    if row.sidechain == Some(true) {
        return Some(result);
    }
    let message = row.message.as_ref().map(|m| &m.0);
    if wanted & EVENT != 0 {
        result.turn = match row.kind {
            Some("continued-in") => 2,
            Some("system") if row.subtype == Some("turn_duration") => 2,
            Some(kind @ ("assistant" | "user")) => {
                if finished(kind, message)? {
                    2
                } else {
                    1
                }
            }
            _ => 0,
        };
        result.timestamp = row.timestamp;
    }
    if wanted & MODEL != 0
        && row.kind == Some("assistant")
        && let Some(m) = message
        && let Some(model) = m.model
    {
        // Preserve Swift's Character-prefix test for combining marks after "<".
        if model.starts_with('<') && !model.as_bytes().get(1).is_none_or(u8::is_ascii) {
            return None;
        }
        if !model.starts_with('<') {
            result.model = Some(model);
            result.fast = m.usage.as_ref().and_then(|u| u.0.speed) == Some("fast");
        }
    }
    Some(result)
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    offset: usize,
    count: usize,
}
impl Text {
    fn new(source: &[u8], field: Option<&str>) -> Self {
        match field {
            // Option distinguishes a present empty string from absent metadata.
            Some("") => Self {
                offset: 0,
                count: 0,
            },
            Some(s) => Self {
                offset: s.as_ptr() as usize - source.as_ptr() as usize,
                count: s.len(),
            },
            None => Self {
                offset: usize::MAX,
                count: 0,
            },
        }
    }
}
type Fallback = unsafe extern "C" fn(*mut c_void, u8, usize, usize) -> u8;
type Accept = unsafe extern "C" fn(*mut c_void, u8, Text, Text, bool);
type Enqueue = unsafe extern "C" fn(*mut c_void, f64);

/// # Safety
/// Input is readable for length bytes. The callbacks and their context remain live for
/// this synchronous call. Returned offsets refer to that input. No pointers are retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_notch_tail(
    data: *const u8,
    length: usize,
    fields: u8,
    context: *mut c_void,
    fallback: Option<Fallback>,
    accept: Option<Accept>,
    enqueue: Option<Enqueue>,
) {
    let (Some(fallback), Some(accept), Some(enqueue)) = (fallback, accept, enqueue) else {
        return;
    };
    if data.is_null() || context.is_null() || length > isize::MAX as usize {
        return;
    }
    // SAFETY: the host lends this exact buffer through the callbacks.
    let bytes = unsafe { slice::from_raw_parts(data, length) };
    let mut wanted = fields & (EVENT | MODEL);
    let mut end = length;
    while wanted != 0 && end > 0 {
        let start = memchr::memrchr(b'\n', &bytes[..end]).map_or(0, |i| i + 1);
        let line = &bytes[start..end];
        if !line.is_empty() {
            match project(line, wanted) {
                Some(value) => {
                    if value.turn != 0 || value.model.is_some() {
                        // SAFETY: both texts borrow the same validated input bytes.
                        unsafe {
                            accept(
                                context,
                                value.turn,
                                Text::new(bytes, value.timestamp),
                                Text::new(bytes, value.model),
                                value.fast,
                            )
                        };
                    }
                    if value.turn != 0 {
                        wanted &= !EVENT;
                    }
                    if value.model.is_some() {
                        wanted &= !MODEL;
                    }
                }
                // SAFETY: this range lies inside the original host data.
                None => wanted &= !unsafe { fallback(context, wanted, start, line.len()) },
            }
        }
        end = start.saturating_sub(1);
    }
    // The released queue reader uses a literal byte gate, including on restored data.
    // Seek directly to those few records and preserve their original chronological order.
    if fields & QUEUED == 0 {
        return;
    }
    let needle = memmem::Finder::new(b"queue-operation");
    let mut offset = 0;
    while let Some(found) = needle.find(&bytes[offset..]) {
        let pos = offset + found;
        let start = memchr::memrchr(b'\n', &bytes[offset..pos]).map_or(offset, |i| offset + i + 1);
        let end = memchr::memchr(b'\n', &bytes[pos..]).map_or(length, |n| pos + n);
        match queued(&bytes[start..end]) {
            // SAFETY: the host keeps the projection live until this call returns.
            Some(QueueReading::Date(date)) => unsafe { enqueue(context, date) },
            Some(QueueReading::Skip) => {}
            None => {
                // SAFETY: the host receives a complete in-range record without its newline.
                unsafe { fallback(context, QUEUED, start, end - start) };
            }
        };
        if end == length {
            break;
        }
        offset = end + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_requires_fractional_formatter_and_keeps_sidechain_entries() {
        let stamp = br#"{"type":"queue-operation","operation":"enqueue","isSidechain":true,"timestamp":"2001-01-01T00:00:00.100456Z"}"#;
        let Some(QueueReading::Date(date)) = queued(stamp) else {
            panic!("missing queued date")
        };
        assert_eq!(
            date.to_bits(),
            (978_307_200.100_f64 - 978_307_200.0).to_bits()
        );
        assert!(queued(br#"{"type":"queue-operation","operation":"enqueue","timestamp":"2001-01-01T00:00:00Z"}"#).is_none());
        assert!(matches!(
            queued(br#"{"type":"queue-operation","operation":"dequeue"}"#),
            Some(QueueReading::Skip)
        ));
    }

    #[test]
    fn a_finished_assistant_turn_and_an_empty_model_are_independent() {
        let line = br#"{"type":"assistant","message":{"model":"","stop_reason":"end_turn","content":[{"type":"thinking"}]}}"#;
        let found = project(line, EVENT | MODEL).unwrap();
        assert_eq!((found.turn, found.model), (1, Some("")));
        assert_eq!(Text::new(line, found.model).offset, 0);
        assert_eq!(Text::new(line, None).offset, usize::MAX);
        assert!(
            project(
                br#"{"type":"assistant","message":{"model":"a","model":"b"}}"#,
                MODEL
            )
            .is_none()
        );
    }
}
