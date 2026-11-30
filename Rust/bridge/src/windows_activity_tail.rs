//! Locate the newest complete activity boundary and the first Codex metadata in a frozen prefix.
use core::ffi::c_void;
use memchr::{memchr, memmem, memrchr_iter};

const BLOCK: usize = 65_536;
const MAX_LINE: u64 = 1_048_576;

fn may_be_boundary(line: &[u8], claude: bool) -> bool {
    let contains = |key: &[u8]| memmem::find(line, key).is_some();
    let relevant = if claude {
        contains(br#""assistant""#)
            || contains(br#""user""#)
            || contains(br#""continued-in""#)
            || contains(br#""turn_duration""#)
    } else {
        contains(br#""event_msg""#)
            && (contains(br#""task_started""#)
                || contains(br#""task_complete""#)
                || contains(br#""turn_aborted""#))
    };
    // The platform parser owns escaped names, UTF-8 error handling and date parsing.
    relevant || memchr(b'\\', line).is_some() || !line.is_ascii()
}

fn scan(
    lower: u64,
    length: u64,
    claude: bool,
    mut read: impl FnMut(u64, &mut [u8]) -> Result<(), ()>,
    mut inspect: impl FnMut(&[u8]) -> Result<bool, ()>,
) -> Result<Option<u64>, ()> {
    let mut position = length;
    let mut line_end = None;
    let mut complete = None;
    let mut block = vec![0; (length - lower).min(BLOCK as u64) as usize];
    let mut crossing = Vec::new();
    while position > lower {
        let start = position.saturating_sub(BLOCK as u64).max(lower);
        let chunk = &mut block[..(position - start) as usize];
        read(start, chunk)?;
        // Include the start of the frozen input as an implicit separator.
        // Read across a block boundary only for a complete record within the size limit.
        let beginnings = memrchr_iter(b'\n', chunk)
            .map(|i| (start + i as u64 + 1, Some(start + i as u64)))
            .chain((start == lower).then_some((lower, None)));
        for (begin, newline) in beginnings {
            if let Some(end) = line_end {
                let size = end - begin;
                if (1..=MAX_LINE).contains(&size) {
                    let line = if end <= position {
                        &chunk[(begin - start) as usize..(end - start) as usize]
                    } else {
                        crossing.resize(size as usize, 0);
                        read(begin, &mut crossing)?;
                        &crossing
                    };
                    if may_be_boundary(line, claude) && inspect(line)? {
                        return Ok(complete);
                    }
                }
            }
            if let Some(newline) = newline {
                complete.get_or_insert(newline + 1);
                line_end = Some(newline);
            }
        }
        position = start;
    }
    Ok(complete)
}

type Read = unsafe extern "C" fn(*mut c_void, i64, *mut u8, u32) -> u8;
type Inspect = unsafe extern "C" fn(*mut c_void, *const u8, u32) -> u8;

/// # Safety
/// Both callbacks and context must remain valid throughout the synchronous call.
/// Read fills exactly count writable bytes or returns zero. Inspect borrows the
/// read-only line for this call and returns 0 to continue, 1 to stop, 2 on error.
/// Neither callback may retain a pointer or unwind through this boundary.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_activity_tail(
    lower: i64,
    length: i64,
    claude: u8,
    context: *mut c_void,
    read: Option<Read>,
    inspect: Option<Inspect>,
) -> i64 {
    let (Some(read), Some(inspect)) = (read, inspect) else {
        return i64::MIN;
    };
    if lower < 0 || lower > length || claude > 1 || context.is_null() {
        return i64::MIN;
    }
    let result = scan(
        lower as u64,
        length as u64,
        claude != 0,
        |position, bytes| {
            // SAFETY: the host owns its live stream and may fill only this borrowed slice.
            match unsafe {
                read(
                    context,
                    position as i64,
                    bytes.as_mut_ptr(),
                    bytes.len() as u32,
                )
            } {
                1 => Ok(()),
                _ => Err(()),
            }
        },
        |line| {
            // SAFETY: scan retains the buffer for the entire synchronous callback.
            match unsafe { inspect(context, line.as_ptr(), line.len() as u32) } {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(()),
            }
        },
    );
    match result {
        Ok(Some(offset)) => offset as i64,
        Ok(None) => -1,
        Err(()) => i64::MIN,
    }
}

fn find_metadata(
    length: u64,
    mut read: impl FnMut(u64, &mut [u8]) -> Result<usize, ()>,
    mut inspect: impl FnMut(&[u8]) -> Result<bool, ()>,
) -> Result<bool, ()> {
    let mut offset = 0;
    let mut block = Vec::new();
    let mut partial = Vec::new();
    let mut oversized = false;
    let needle = memmem::Finder::new(br#""session_meta""#);
    while offset < length {
        let limit = if offset == 0 { 4096 } else { BLOCK };
        let size = (length - offset).min(limit as u64) as usize;
        block.resize(size, 0);
        let n = read(offset, &mut block)?;
        if n > size {
            return Err(());
        }
        if n == 0 {
            break;
        }
        let bytes = &block[..n];
        let mut start = 0;
        for end in memchr::memchr_iter(b'\n', bytes) {
            let segment = &bytes[start..end];
            if !oversized && partial.len() + segment.len() <= MAX_LINE as usize {
                let line = if partial.is_empty() {
                    segment
                } else {
                    partial.extend_from_slice(segment);
                    &partial
                };
                if needle.find(line).is_some() && inspect(line)? {
                    return Ok(true);
                }
            }
            partial.clear();
            oversized = false;
            start = end + 1;
        }
        let tail = &bytes[start..];
        if !oversized && !tail.is_empty() {
            if partial.len() + tail.len() <= MAX_LINE as usize {
                partial.extend_from_slice(tail);
            } else {
                partial.clear();
                oversized = true;
            }
        }
        offset += n as u64;
    }
    Ok(false)
}

type ReadSome = unsafe extern "C" fn(*mut c_void, i64, *mut u8, u32) -> i32;
type InspectHeader = unsafe extern "C" fn(*mut c_void, *const u8, u32, u8) -> u8;

unsafe fn scan_headers(
    length: i64,
    context: *mut c_void,
    read: Option<ReadSome>,
    mut inspect: impl FnMut(&[u8]) -> u8,
) -> i32 {
    let Some(read) = read else { return -1 };
    if context.is_null() || length < 0 {
        return -1;
    }
    let found = find_metadata(
        length as u64,
        |offset, bytes| {
            let n = unsafe {
                read(
                    context,
                    offset as i64,
                    bytes.as_mut_ptr(),
                    bytes.len() as u32,
                )
            };
            usize::try_from(n).map_err(|_| ())
        },
        |line| match inspect(line) {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(()),
        },
    );
    found.map_or(-1, i32::from)
}

/// Find the first complete line the existing session metadata parser accepts.
/// A small initial read covers ordinary rollout headers without scanning an
/// entire block of later activity records. Long and split lines stay bounded.
///
/// # Safety
/// The read callback fills up to the given capacity and returns the byte count
/// (negative for an error). The inspector borrows its line only for that call.
/// The caller owns the live context and callbacks until the scan returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_activity_metadata(
    length: i64,
    context: *mut c_void,
    read: Option<ReadSome>,
    inspect: Option<Inspect>,
) -> i32 {
    let Some(inspect) = inspect else { return -1 };
    unsafe {
        scan_headers(length, context, read, |line| {
            inspect(context, line.as_ptr(), line.len() as u32)
        })
    }
}

/// Scan the same complete lines, returning an already-decoded ASCII identifier
/// (kind 1) or the entire original record for platform parsing (kind 0).
///
/// # Safety
/// The callbacks and context must remain live throughout this synchronous call.
/// The visitor borrows at most the supplied length and must copy retained text.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_activity_session_id(
    length: i64,
    context: *mut c_void,
    read: Option<ReadSome>,
    inspect: Option<InspectHeader>,
) -> i32 {
    let Some(inspect) = inspect else { return -1 };
    unsafe {
        scan_headers(length, context, read, |line| {
            let id = crate::event_json::session_identifier(line);
            let bytes = id.unwrap_or(line);
            inspect(
                context,
                bytes.as_ptr(),
                bytes.len() as u32,
                u8::from(id.is_some()),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visit(input: &[u8], lower: usize, claude: bool) -> (Option<u64>, Vec<Vec<u8>>) {
        let mut visited = vec![];
        let complete = scan(
            lower as u64,
            input.len() as u64,
            claude,
            |offset, chunk| {
                let start = offset as usize;
                chunk.copy_from_slice(&input[start..start + chunk.len()]);
                Ok(())
            },
            |line| {
                visited.push(line.to_vec());
                Ok(false)
            },
        )
        .unwrap();
        (complete, visited)
    }

    #[test]
    fn metadata_reads_complete_lines_in_order_under_short_reads() {
        let mut input = br#""session_meta""#.to_vec();
        input.resize(MAX_LINE as usize + 1, b'x');
        input.extend_from_slice(b"\nignored\n");
        let mut exact = br#""session_meta""#.to_vec();
        exact.resize(MAX_LINE as usize, b' ');
        input.extend_from_slice(&exact);
        input.extend_from_slice(
            b"\nfalse \"session_meta\"\r\ntrue \"session_meta\"\npartial \"session_meta\"",
        );
        let mut seen = Vec::new();
        let read = |offset: u64, block: &mut [u8]| {
            let n = block.len().min(371);
            block[..n].copy_from_slice(&input[offset as usize..][..n]);
            Ok(n)
        };
        let matched = find_metadata(input.len() as u64, read, |line| {
            seen.push(line.len());
            Ok(line.starts_with(b"true"))
        });
        assert_eq!(matched, Ok(true));
        assert_eq!(seen, [MAX_LINE as usize, 21, 19]);
        let mut count = 0;
        let skipped = find_metadata(input.len() as u64, read, |_| {
            count += 1;
            Ok(false)
        });
        assert_eq!((skipped, count), (Ok(false), 3));
    }

    #[test]
    fn metadata_preserves_read_and_decode_errors_and_stops_at_eof() {
        let line = b"\"session_meta\"\n";
        assert_eq!(find_metadata(7, |_, _| Ok(0), |_| panic!()), Ok(false));
        assert_eq!(find_metadata(7, |_, _| Ok(8), |_| panic!()), Err(()));
        assert_eq!(find_metadata(7, |_, _| Err(()), |_| panic!()), Err(()));
        let read = |_: u64, buf: &mut [u8]| {
            buf.copy_from_slice(line);
            Ok(line.len())
        };
        assert_eq!(find_metadata(line.len() as u64, read, |_| Err(())), Err(()));
        assert_eq!(find_metadata(0, |_, _| panic!(), |_| panic!()), Ok(false));
    }

    #[test]
    fn returns_the_end_of_the_last_complete_record_within_the_cursor() {
        let input = b"prefix\n\"user\"\nignored\n\"assistant\"";
        assert_eq!(
            visit(input, 7, true),
            (Some(22), vec![b"\"user\"".to_vec()])
        );
        assert_eq!(visit(input, 22, true), (None, vec![]));
        assert_eq!(visit(input, 0, false), (Some(22), vec![]));
    }

    #[test]
    fn permits_a_cross_block_line_at_the_exact_limit_and_skips_the_oversized_line() {
        let mut input = vec![b' '; MAX_LINE as usize];
        input[..6].copy_from_slice(b"\"user\"");
        let allowed = input.clone();
        input.push(b'\n');
        input.extend_from_slice(&allowed);
        input.extend_from_slice(b" \n\\u1234\n");
        let (complete, records) = visit(&input, 0, true);
        assert_eq!(complete, Some(input.len() as u64));
        assert_eq!(records, [b"\\u1234".to_vec(), allowed]);
    }

    #[test]
    fn read_and_parser_failures_propagate_and_a_match_stops_before_older_input() {
        assert_eq!(scan(0, 1, false, |_, _| Err(()), |_| Ok(false)), Err(()));
        let input = b"\"user\"\n\"assistant\"\n";
        let read = |start: u64, dest: &mut [u8]| {
            dest.copy_from_slice(&input[start as usize..][..dest.len()]);
            Ok(())
        };
        assert_eq!(
            scan(0, input.len() as u64, true, read, |_| Err(())),
            Err(())
        );
        let mut records = 0;
        let complete = scan(0, input.len() as u64, true, read, |line| {
            records += 1;
            assert_eq!(line, br#""assistant""#);
            Ok(true)
        });
        assert_eq!((complete, records), (Ok(Some(input.len() as u64)), 1));
    }
}
