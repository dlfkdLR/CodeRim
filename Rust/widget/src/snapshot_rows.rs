//! Record boundaries for the sorted, compact JSON written by the Mac app.
//! Swift decodes the changed records in a complete snapshot envelope. A row
//! can be reused only when it is byte-identical to a previously decoded row.

const MAX_BYTES: usize = 1_048_576;
const MAX_ROWS: usize = 128;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Row {
    offset: usize,
    length: usize,
    unchanged: bool,
}

fn body(bytes: &[u8]) -> Option<(usize, &[u8])> {
    const START: &[u8] = br#"{"generatedAt":""#;
    const ARRAY: &[u8] = br#"","providers":["#;
    const END: &[u8] = br#"],"schemaVersion":1}"#;
    let rest = bytes.strip_prefix(START)?.strip_suffix(END)?;
    // An escaped date or another envelope layout keeps the full Swift decoder.
    let date_end = rest.iter().position(|&b| b == b'"' || b == b'\\')?;
    let body = rest[date_end..].strip_prefix(ARRAY)?;
    let base = START.len() + date_end + ARRAY.len();
    Some((base, body))
}

// Consume the separator along with the row so a trailing comma cannot appear as an empty array.
fn take_row<'a>(remaining: &mut &'a [u8], length: usize) -> Option<&'a [u8]> {
    let (row, tail) = remaining.split_at_checked(length)?;
    *remaining = if tail.is_empty() {
        tail
    } else {
        let rest = tail.strip_prefix(b",")?;
        if rest.is_empty() {
            return None;
        }
        rest
    };
    Some(row)
}

fn scan_row<'a>(remaining: &mut &'a [u8]) -> Option<&'a [u8]> {
    let bytes = *remaining;
    if bytes.first() != Some(&b'{') {
        return None;
    }
    let mut i = 1;
    let mut depth = 1;
    while depth > 0 {
        match *bytes.get(i)? {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b'"' => {
                i += 1;
                loop {
                    match *bytes.get(i)? {
                        b'"' => break,
                        b'\\' => i += 1,
                        _ => {}
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    take_row(remaining, i)
}

fn compare_objects(
    mut previous: &[u8],
    old_count: usize,
    mut next: &[u8],
    mut offset: usize,
    capacity: usize,
    mut emit: impl FnMut(usize, Row),
) -> Option<usize> {
    let mut count = 0;
    let mut reused = false;
    while !next.is_empty() {
        if count == capacity.min(MAX_ROWS) {
            return None;
        }
        let before = if count < old_count {
            Some(scan_row(&mut previous)?)
        } else {
            None
        };
        let (row, unchanged) = match before {
            // The previous row was already scanned. Matching bytes must have the same closing brace.
            Some(old) if next.starts_with(old) => (take_row(&mut next, old.len())?, true),
            _ => (scan_row(&mut next)?, false),
        };
        emit(
            count,
            Row {
                offset,
                length: row.len(),
                unchanged,
            },
        );
        reused |= unchanged;
        count += 1;
        offset += row.len() + 1;
    }
    for _ in count..old_count {
        scan_row(&mut previous)?;
    }
    (previous.is_empty() && reused).then_some(count)
}

/// # Safety
/// Each input must contain its specified number of readable bytes. The output
/// must have space for capacity rows and must not overlap either input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_widget_changed_rows(
    old: *const u8,
    old_len: usize,
    old_count: usize,
    new: *const u8,
    new_len: usize,
    compare_rows: bool,
    output: *mut Row,
    capacity: usize,
) -> isize {
    if old.is_null()
        || new.is_null()
        || output.is_null()
        || old_len > MAX_BYTES
        || new_len > MAX_BYTES
        || capacity == 0
        || old_count > MAX_ROWS
    {
        return -1;
    }
    let old = unsafe { std::slice::from_raw_parts(old, old_len) };
    let new = unsafe { std::slice::from_raw_parts(new, new_len) };
    let Some((_, old_body)) = body(old) else {
        return -1;
    };
    let Some((start, next_body)) = body(new) else {
        return -1;
    };
    if next_body == old_body {
        unsafe {
            output.write(Row {
                offset: start,
                length: next_body.len(),
                unchanged: true,
            });
        }
        return -2;
    }
    if !compare_rows || old_count <= 1 {
        return -1;
    }
    // On fallback, the caller discards all scratch rows, including any already filled here.
    compare_objects(old_body, old_count, next_body, start, capacity, |i, row| {
        unsafe { output.add(i).write(row) };
    })
    .map_or(-1, |count| count as isize)
}
