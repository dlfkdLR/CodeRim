//! Raw JSONL hints used by the Windows importer before its complete parsers.
//! Escaped and nested quotes participate exactly as in the original byte searches.
const IMAGE: u8 = 1;
const CONTEXT: u8 = 2;
const ACCOUNTING: u8 = 4;

fn markers(line: &[u8]) -> u8 {
    let mut found = 0;
    // Every marker has one underscore. Prose and repeated JSON values can
    // contain hundreds of quotes per line but usually have few underscores.
    for (index, at) in memchr::memchr_iter(b'_', line).enumerate() {
        // Dense identifiers can contain many underscores but no marker. Every
        // word also contains 't', at most eleven bytes from its opening quote.
        if index == 8 {
            let tail = &line[at.saturating_sub(8)..];
            let Some(first_t) = memchr::memchr(b't', tail) else {
                return found;
            };
            let tail = &tail[first_t.saturating_sub(11)..];
            for (word, mask) in [
                (b"\"input_image\"".as_slice(), IMAGE),
                (b"\"session_meta\"", CONTEXT | ACCOUNTING),
                (b"\"turn_context\"", CONTEXT),
                (b"\"token_count\"", ACCOUNTING),
                (b"\"task_started\"", ACCOUNTING),
            ] {
                if found & mask != mask && memchr::memmem::find(tail, word).is_some() {
                    found |= mask;
                }
            }
            return found;
        }
        let before = &line[..at];
        let after = &line[at + 1..];
        found |= match after.first() {
            Some(b'i') if after.starts_with(b"image\"") && before.ends_with(b"\"input") => IMAGE,
            Some(b'm') if after.starts_with(b"meta\"") && before.ends_with(b"\"session") => {
                CONTEXT | ACCOUNTING
            }
            Some(b'c') if after.starts_with(b"context\"") && before.ends_with(b"\"turn") => CONTEXT,
            Some(b'c') if after.starts_with(b"count\"") && before.ends_with(b"\"token") => {
                ACCOUNTING
            }
            Some(b's') if after.starts_with(b"started\"") && before.ends_with(b"\"task") => {
                ACCOUNTING
            }
            _ => 0,
        };
        if found == IMAGE | CONTEXT | ACCOUNTING {
            break;
        }
    }
    found
}

/// # Safety
/// For lengths from one through one MiB, a non-null pointer must refer to a
/// readable slice for this call. No pointer is retained. The caller handles
/// longer records through its original parser.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_usage_markers(bytes: *const u8, length: usize) -> u8 {
    // SAFETY: the caller supplies the bounded loan documented above.
    unsafe { super::token_json::decode_borrowed(bytes, length, |line| Some(markers(line))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_text_keeps_markers_on_both_sides_of_the_search_switch() {
        for underscores in [0, 1, 7, 8, 9, 10, 29, 31, 32, 33, 35] {
            let filler = "_".repeat(underscores);
            for (word, expected) in [
                ("input_image", IMAGE),
                ("session_meta", CONTEXT | ACCOUNTING),
                ("turn_context", CONTEXT),
                ("token_count", ACCOUNTING),
                ("task_started", ACCOUNTING),
            ] {
                let input = format!(r#"{filler}"{word}"{filler}"#);
                assert_eq!(markers(input.as_bytes()), expected);
                let late = format!(r#"{filler}{}"{word}""#, "x".repeat(128));
                assert_eq!(markers(late.as_bytes()), expected);
                let partial = format!(r#"{filler}{word}"{filler}"{word}x""#);
                assert_eq!(markers(partial.as_bytes()), 0);
            }
            let all = format!(r#""turn_context"{filler}"input_image"{filler}"task_started""#);
            assert_eq!(markers(all.as_bytes()), IMAGE | CONTEXT | ACCOUNTING);
            assert_eq!(markers(format!("{filler}t{filler}").as_bytes()), 0);
        }
    }

    #[test]
    fn marker_strings_keep_delimiters_and_need_no_valid_json() {
        assert_eq!(markers(br#"{"x":"input_image"}"#), IMAGE);
        assert_eq!(markers(br#"garbage "session_meta" then "input_image""#), 7);
        assert_eq!(
            markers(br#"xx"turn_context""token_count""#),
            CONTEXT | ACCOUNTING
        );
        assert_eq!(
            markers(br#""task_startedX" "token_count" "session_m\u0065ta""#),
            ACCOUNTING
        );
        assert_eq!(markers(br#"xsession_meta" task_started"#), 0);
    }
}
