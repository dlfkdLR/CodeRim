//! Read official Claude hook JSON and render its status. The selected CodeRim account
//! can receive the same quota only after the official CLI confirms the session owner.
use crate::INVALID;
use serde_json::value::RawValue;
use std::fmt::Write as _;
use std::io::{self, Read};

const LIMIT: usize = 524_288;
const BLOCK: usize = 1024;

#[derive(Clone, Copy)]
enum Encoding {
    Utf8 { replace: bool },
    Utf16 { little: bool },
    Utf32 { little: bool },
}

fn encoding(b: &[u8]) -> (Encoding, usize) {
    match b {
        [0xff, 0xfe, 0, 0, ..] => (Encoding::Utf32 { little: true }, 4),
        [0, 0, 0xfe, 0xff, ..] => (Encoding::Utf32 { little: false }, 4),
        [0xff, 0xfe, ..] => (Encoding::Utf16 { little: true }, 2),
        [0xfe, 0xff, ..] => (Encoding::Utf16 { little: false }, 2),
        [0xef, 0xbb, 0xbf, ..] => (Encoding::Utf8 { replace: true }, 3),
        _ => (Encoding::Utf8 { replace: false }, 0),
    }
}

// A prefix at the end of a read belongs to the next decoding call. Its position
// can consequently be negative in StreamReader's strict UTF-8 error message.
fn decode(
    b: &[u8],
    kind: Encoding,
    previous: usize,
    eof: bool,
    text: &mut String,
) -> Result<usize, String> {
    match kind {
        Encoding::Utf8 { replace } => {
            let mut pos = 0;
            while pos < b.len() {
                match std::str::from_utf8(&b[pos..]) {
                    Ok(valid) => {
                        text.push_str(valid);
                        return Ok(b.len());
                    }
                    Err(error) => {
                        let end = pos + error.valid_up_to();
                        text.push_str(std::str::from_utf8(&b[pos..end]).expect("validated prefix"));
                        if error.error_len().is_none() && !eof {
                            return Ok(end);
                        }
                        let length = error.error_len().unwrap_or(b.len() - end);
                        if !replace {
                            let mut bytes = String::new();
                            for v in &b[end..end + length] {
                                let _ = write!(bytes, "[{v:02X}]");
                            }
                            let index = end as isize - previous as isize;
                            return Err(format!(
                                "Unable to translate bytes {bytes} at index {index} from specified code page to Unicode."
                            ));
                        }
                        text.push(char::REPLACEMENT_CHARACTER);
                        pos = end + length;
                    }
                }
            }
            Ok(pos)
        }
        Encoding::Utf16 { little } => {
            let unit = |b: [u8; 2]| {
                if little {
                    u16::from_le_bytes(b)
                } else {
                    u16::from_be_bytes(b)
                }
            };
            let mut end = b.len() / 2 * 2;
            if !eof && end >= 2 && (0xd800..=0xdbff).contains(&unit([b[end - 2], b[end - 1]])) {
                end -= 2;
            }
            for c in char::decode_utf16(b[..end].as_chunks::<2>().0.iter().copied().map(unit)) {
                text.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
            }
            if eof && end < b.len() {
                text.push(char::REPLACEMENT_CHARACTER);
                return Ok(b.len());
            }
            Ok(end)
        }
        Encoding::Utf32 { little } => {
            let (words, tail) = b.as_chunks::<4>();
            for &word in words {
                let value = if little {
                    u32::from_le_bytes(word)
                } else {
                    u32::from_be_bytes(word)
                };
                text.push(char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER));
            }
            if eof && !tail.is_empty() {
                text.push(char::REPLACEMENT_CHARACTER);
                return Ok(b.len());
            }
            Ok(b.len() - tail.len())
        }
    }
}

fn read_text(mut input: impl Read) -> Result<String, String> {
    let mut text = String::new();
    let mut units = 0;
    let mut bytes = [0; BLOCK + 4];
    let mut pending = 0;
    let mut kind = Encoding::Utf8 { replace: false };
    let mut detect = true;
    loop {
        let count = loop {
            match input.read(&mut bytes[pending..pending + BLOCK]) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                r => break r.map_err(|_| INVALID.to_owned())?,
            }
        };
        let mut n = pending + count;
        if detect && count >= 2 {
            // StreamReader looks for a preamble in one physical read. A split
            // preamble already passed to its decoder remains ordinary input.
            let (detected, skip) = encoding(&bytes[pending..n]);
            detect = skip == 0 && count == 2;
            if skip != 0 {
                kind = detected;
                bytes.copy_within(pending + skip..n, 0);
                n = count - skip;
                pending = 0;
            }
        }
        let start = text.len();
        let read = decode(&bytes[..n], kind, pending, count == 0, &mut text)?;
        units += text[start..].encode_utf16().count();
        if units > LIMIT {
            return Err(INVALID.to_owned());
        }
        if count == 0 {
            return Ok(text);
        }
        bytes.copy_within(read..n, 0);
        pending = n - read;
    }
}

fn supported_depth(bytes: &[u8]) -> bool {
    let mut quoted = false;
    let mut escaped = false;
    let mut depth = 0usize;
    for &b in bytes {
        if quoted {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                quoted = false;
            }
        } else {
            match b {
                b'"' => quoted = true,
                b'[' | b'{' => {
                    depth += 1;
                    if depth > 64 {
                        return false;
                    }
                }
                b']' | b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    true
}

fn whitespace(b: &[u8]) -> &[u8] {
    b.trim_ascii_start()
}

// Inspect validated JSON members without decoding unrelated strings. JsonDocument
// accepts unpaired Unicode escapes in skipped fields and returns the last duplicate.
fn member<'a>(object: &'a RawValue, key: &str) -> Option<&'a RawValue> {
    let mut bytes = object.get().as_bytes().strip_prefix(b"{")?;
    let mut selected = None;
    loop {
        bytes = whitespace(bytes);
        if bytes.first() == Some(&b'}') {
            return selected;
        }
        let mut key_stream = serde_json::Deserializer::from_slice(bytes).into_iter::<&RawValue>();
        let name = key_stream.next()?.ok()?;
        bytes = whitespace(&bytes[key_stream.byte_offset()..]).strip_prefix(b":")?;
        let mut values = serde_json::Deserializer::from_slice(bytes).into_iter::<&RawValue>();
        let value = values.next()?.ok()?;
        let raw = name.get().as_bytes();
        if raw.get(1..raw.len().checked_sub(1)?) == Some(key.as_bytes())
            || raw.contains(&b'\\')
                && serde_json::from_str::<String>(name.get()).is_ok_and(|s| s == key)
        {
            selected = Some(value);
        }
        bytes = whitespace(&bytes[values.byte_offset()..]);
        if bytes.first() == Some(&b'}') {
            return selected;
        }
        bytes = bytes.strip_prefix(b",")?;
    }
}

fn read_string(object: &RawValue, key: &str) -> Result<(), String> {
    if let Some(v) = member(object, key)
        && v.get().starts_with('"')
        && v.get().as_bytes().windows(2).any(|bytes| bytes == br"\u")
    {
        serde_json::from_str::<String>(v.get()).map_err(|_| INVALID.to_owned())?;
    }
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
fn hook_session(body: &RawValue) -> Option<String> {
    serde_json::from_str(member(body, "session_id")?.get()).ok()
}

#[cfg(any(windows, target_os = "macos"))]
fn reset(raw: Option<&RawValue>) -> serde_json::Value {
    use serde_json::Value;
    let Some(raw) = raw else {
        return Value::Null;
    };
    if raw.get().starts_with('"') {
        let Ok(text) = serde_json::from_str::<String>(raw.get()) else {
            return Value::Null;
        };
        // DateTimeOffset.TryParse can round fractional seconds across the next second.
        // The companion JSON timestamp decoder truncates fractions beyond seven digits.
        let extended_fraction = text.as_bytes().get(19) == Some(&b'.')
            && text.as_bytes().get(27).is_some_and(u8::is_ascii_digit);
        if !extended_fraction && let Some(stamp) = crate::date::parse_explicit(&text) {
            return Value::from(stamp.utc / 10_000_000 - 62_135_596_800);
        }
        // Keep ordinary fallback strings for the dashboard's invariant date parser. On
        // very large inputs only whitespace and ASCII can occur unboundedly in an
        // invariant date. Month/day names, eras, Hebrew numerals and CJK field suffixes
        // occupy a bounded number of tokens. Limit UTF-8 expansion of the captured JSON.
        if text.len() > 256 * 1024 {
            if text
                .chars()
                .filter(|c| !c.is_ascii() && !c.is_whitespace())
                .nth(256)
                .is_some()
            {
                return Value::Null;
            }
            return Value::String(
                text.chars()
                    .map(|c| {
                        if !c.is_ascii() && c.is_whitespace() {
                            ' '
                        } else {
                            c
                        }
                    })
                    .collect(),
            );
        }
        return Value::String(text);
    }
    let Ok(value) = raw.get().parse::<f64>() else {
        return Value::Null;
    };
    let seconds = if value > 10_000_000_000.0 {
        value / 1000.0
    } else {
        value
    };
    if seconds > 0.0 && seconds < 253_402_300_800.0 {
        Value::from(seconds as i64)
    } else {
        Value::Null
    }
}

pub(super) fn run(command: &str, input: impl Read) -> Result<Option<String>, String> {
    #[cfg(any(windows, target_os = "macos"))]
    // A session's identity must stay verified while its callback is still arriving.
    let owner = crate::hook_owner::Selection::capture()
        .filter(|s| command != "claude-session-start" || s.official_matches());
    let text = read_text(input)?;
    if !supported_depth(text.as_bytes()) {
        return Err(INVALID.to_owned());
    }
    let body = serde_json::from_str::<&RawValue>(&text).map_err(|_| INVALID.to_owned())?;
    if command == "claude-session-start" {
        read_string(body, "session_id")?;
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(owner) = &owner
            && let Some(session) = hook_session(body)
        {
            owner
                .apply(&session, None)
                .map_err(|_| INVALID.to_owned())?;
        }
        return Ok(None);
    }
    let Some(limits) = member(body, "rate_limits") else {
        return Ok(None);
    };
    let mut windows = Vec::with_capacity(2);
    #[cfg(any(windows, target_os = "macos"))]
    let mut quotas = serde_json::Map::new();
    for (id, label) in [("five_hour", "5 hours"), ("seven_day", "Weekly")] {
        let Some(window) = member(limits, id) else {
            continue;
        };
        let Some(used) = member(window, "used_percentage")
            .and_then(|v| v.get().parse::<f64>().ok())
            .filter(|p| (0.0..=100.0).contains(p))
        else {
            continue;
        };
        read_string(window, "resets_at")?;
        #[cfg(any(windows, target_os = "macos"))]
        if owner.is_some() {
            quotas.insert(
                id.to_owned(),
                serde_json::json!({
                    "used_percentage": used, "resets_at": reset(member(window, "resets_at"))
                }),
            );
        }
        // CLR custom numeric formats first round to fifteen significant digits.
        let normalized = format!("{used:.14e}")
            .parse::<f64>()
            .expect("formatted percentage");
        let value = if used.is_sign_negative() {
            format!("{}0", crate::system::negative_sign())
        } else {
            format!("{:.0}", normalized.round())
        };
        windows.push(format!("{label} {value}%"));
    }
    if windows.is_empty() {
        return Ok(None);
    }
    read_string(body, "session_id")?;
    #[cfg(any(windows, target_os = "macos"))]
    if let Some(owner) = &owner
        && let Some(session) = hook_session(body)
    {
        owner
            .apply(&session, Some(quotas))
            .map_err(|_| INVALID.to_owned())?;
    }
    Ok(Some(windows.join(" · ")))
}
