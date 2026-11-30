//! Stored Codex v2 event keys. Each host supplies its original timestamp integer.
use std::io::{self, Write};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Usage {
    input: i64,
    cached: i64,
    output: i64,
}

#[repr(C)]
pub struct Event {
    time_value: u64,
    ordinal: i64,
    last: Usage,
    cumulative: Usage,
    has_ordinal: u8,
    has_last: u8,
    has_cumulative: u8,
}

fn write_usage(out: &mut impl Write, usage: Usage, present: bool) -> io::Result<()> {
    if present {
        write!(out, "{},{},{}", usage.input, usage.cached, usage.output)
    } else {
        out.write_all(b"none")
    }
}

pub(super) fn encode(out: &mut impl Write, session: &[u8], event: Event) -> io::Result<()> {
    out.write_all(b"event-v2|session:")?;
    out.write_all(session)?;
    write!(out, "|time:{}|ordinal:", event.time_value)?;
    if event.has_ordinal == 0 {
        out.write_all(b"none")?;
    } else {
        write!(out, "{}", event.ordinal)?;
    }
    out.write_all(b"|last:")?;
    write_usage(out, event.last, event.has_last != 0)?;
    out.write_all(b"|cumulative:")?;
    write_usage(out, event.cumulative, event.has_cumulative != 0)
}

/// The Windows importer already owns an uppercase, 64-character SHA-256 session ID.
/// For this case the numeric representation and digest both fit in fixed buffers.
/// Other inputs use the managed formatter, including any culture-specific minus sign.
///
/// # Safety
/// The identifier points to 64 aligned UTF-16 code units when length is 64.
/// The digest points to a writable, nonoverlapping 32-byte array for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_codex_event_key(
    id: *const u16,
    length: usize,
    event: Event,
    digest: *mut [u8; 32],
) -> bool {
    if length != 64 || id.is_null() || digest.is_null() {
        return false;
    }
    let nonnegative = |u: Usage| u.input >= 0 && u.cached >= 0 && u.output >= 0;
    if (event.has_ordinal != 0 && event.ordinal < 0)
        || (event.has_last != 0 && !nonnegative(event.last))
        || (event.has_cumulative != 0 && !nonnegative(event.cumulative))
    {
        return false;
    }
    let mut session = [0u8; 64];
    for (out, &unit) in session
        .iter_mut()
        .zip(unsafe { std::slice::from_raw_parts(id, 64) })
    {
        let Ok(byte) = u8::try_from(unit) else {
            return false;
        };
        if !byte.is_ascii_digit() && !matches!(byte, b'A'..=b'F') {
            return false;
        }
        *out = byte;
    }

    // Seven signed decimal fields, the UTC ticks, literal separators and the ID
    // require fewer than 304 bytes even at the full integer range.
    let mut material = [0; 304];
    let mut writer = io::Cursor::new(&mut material[..]);
    if encode(&mut writer, &session, event).is_err() {
        return false;
    }
    let size = writer.position() as usize;
    let Some(value) = crate::desktop_sha256::sha256(&material[..size]) else {
        return false;
    };
    unsafe { digest.write(value) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Event {
        Event {
            time_value: 638800000000000007,
            ordinal: 23,
            last: Usage {
                input: 12,
                cached: 0,
                output: 3,
            },
            cumulative: Usage {
                input: 100,
                cached: 2,
                output: 9,
            },
            has_ordinal: 1,
            has_last: 1,
            has_cumulative: 0,
        }
    }

    #[test]
    fn writes_only_the_original_nonnullable_counters_and_optional_fields() {
        let mut bytes = Vec::new();
        encode(&mut bytes, b"abc", sample()).unwrap();
        assert_eq!(
            bytes,
            b"event-v2|session:abc|time:638800000000000007|ordinal:23|last:12,0,3|cumulative:none"
        );
        let mut event = sample();
        event.has_ordinal = 0;
        event.has_last = 0;
        event.has_cumulative = 1;
        bytes.clear();
        encode(&mut bytes, b"", event).unwrap();
        assert_eq!(
            bytes,
            b"event-v2|session:|time:638800000000000007|ordinal:none|last:none|cumulative:100,2,9"
        );
    }

    #[test]
    fn windows_key_accepts_a_managed_session_hash_and_leaves_rejected_outputs_intact() {
        let mut id = [u16::from(b'A'); 64];
        let mut output = [0x1b; 32];
        assert!(unsafe { cr_windows_codex_event_key(id.as_ptr(), 64, sample(), &mut output) });
        let mut material = Vec::new();
        encode(&mut material, &[b'A'; 64], sample()).unwrap();
        assert_eq!(Some(output), crate::desktop_sha256::sha256(&material));
        let saved = output;
        id[0] = u16::from(b'a');
        assert!(!unsafe { cr_windows_codex_event_key(id.as_ptr(), 64, sample(), &mut output) });
        id[0] = u16::from(b'B');
        let mut negative = sample();
        negative.last.cached = -1;
        assert!(!unsafe { cr_windows_codex_event_key(id.as_ptr(), 64, negative, &mut output) });
        assert_eq!(output, saved);
    }
}
