//! Classify Windows activity records while borrowing the original timestamp for .NET's date parser.
use crate::json_compat::Object;
use memchr::{memchr2_iter, memmem};
use serde::{
    Deserialize, Deserializer,
    de::{SeqAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{fmt, slice};

#[derive(Deserialize)]
struct Row<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
    timestamp: Option<&'a str>,
    subtype: Option<&'a str>,
    #[serde(rename = "isSidechain")]
    sidechain: Option<bool>,
    #[serde(borrow)]
    payload: Option<Object<Payload<'a>>>,
    #[serde(borrow)]
    message: Option<Object<Message<'a>>>,
}

#[derive(Deserialize)]
struct Payload<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
}

#[derive(Deserialize)]
struct Message<'a> {
    stop_reason: Option<&'a str>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Block<'a> {
    text: Option<&'a str>,
}

fn valid_text(text: &str) -> bool {
    !text.is_empty()
        && text.encode_utf16().take(513).count() <= 512
        && !text.chars().any(char::is_control)
}

const INTERRUPTED: &str = "[Request interrupted by user";

struct Interrupted(bool);

impl<'de> Deserialize<'de> for Interrupted {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Blocks;
        impl<'de> Visitor<'de> for Blocks {
            type Value = Interrupted;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("Claude message blocks")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut found = false;
                while let Some(block) = seq.next_element::<&RawValue>()? {
                    // JsonFields.Text ignores non-objects; .NET stops inspecting blocks after the first interruption.
                    if found || !block.get().starts_with('{') {
                        continue;
                    }
                    let Object(block): Object<Block<'_>> =
                        serde_json::from_str(block.get()).map_err(serde::de::Error::custom)?;
                    found = block
                        .text
                        .is_some_and(|text| text.starts_with(INTERRUPTED) && valid_text(text));
                }
                Ok(Interrupted(found))
            }
        }
        deserializer.deserialize_seq(Blocks)
    }
}

fn interrupted(content: Option<&RawValue>) -> Option<bool> {
    let Some(raw) = content.map(RawValue::get) else {
        return Some(false);
    };
    match raw.as_bytes().first() {
        Some(b'"') => Some(
            serde_json::from_str::<&str>(raw)
                .ok()?
                .starts_with(INTERRUPTED),
        ),
        Some(b'[') => Some(serde_json::from_str::<Interrupted>(raw).ok()?.0),
        _ => Some(false),
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Boundary {
    // -1 asks the host to use JsonDocument, 0 is ignored, 1 idle and 2 busy.
    kind: i32,
    start: u32,
    length: u32,
}

fn classify(bytes: &[u8], claude: bool) -> Option<Boundary> {
    // JsonDocument enforces a depth of 64 even in an ignored subtree. Unknown
    // surrogate escape handling also belongs to the host's accessed-field policy.
    if memchr2_iter(b'[', b'{', bytes).nth(64).is_some() || memmem::find(bytes, br"\u").is_some() {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let Object(row): Object<Row<'_>> = serde_json::from_str(text).ok()?;
    let running = if claude {
        if row.sidechain == Some(true) {
            return Some(Boundary::default());
        }
        match row.kind {
            Some("continued-in") => false,
            Some("system") if row.subtype == Some("turn_duration") => false,
            Some("assistant") => row
                .message
                .is_some_and(|Object(message)| message.stop_reason == Some("tool_use")),
            // A missing or non-object message uses the original exception/out-value behavior.
            Some("user") => !interrupted(row.message?.0.content)?,
            _ => return Some(Boundary::default()),
        }
    } else {
        if row.kind != Some("event_msg") {
            return Some(Boundary::default());
        }
        match row.payload.and_then(|Object(payload)| payload.kind) {
            Some("task_started") => true,
            Some("task_complete" | "turn_aborted") => false,
            _ => return Some(Boundary::default()),
        }
    };
    let mut result = Boundary {
        kind: if running { 2 } else { 1 },
        ..Default::default()
    };
    if let Some(timestamp) = row.timestamp.filter(|value| valid_text(value)) {
        result.start = (timestamp.as_ptr() as usize).checked_sub(bytes.as_ptr() as usize)? as u32;
        result.length = timestamp.len() as u32;
    }
    Some(result)
}

/// # Safety
/// `data` borrows `length` initialized bytes for this synchronous call. The returned
/// range addresses the same input, and no pointer or allocation survives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_activity_boundary(
    data: *const u8,
    length: usize,
    claude: u8,
) -> Boundary {
    if length == 0 || length > 1_048_576 {
        return Boundary::default();
    }
    let fallback = Boundary {
        kind: -1,
        ..Default::default()
    };
    if data.is_null() || claude > 1 {
        return fallback;
    }
    let bytes = unsafe { slice::from_raw_parts(data, length) };
    classify(bytes, claude != 0).unwrap_or(fallback)
}
