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

fn ranges(base: usize, body: &[u8]) -> Option<Vec<std::ops::Range<usize>>> {
    let mut rows = Vec::new();
    let mut i = 0;
    while i < body.len() {
        if rows.len() == MAX_ROWS || body[i] != b'{' {
            return None;
        }
        let start = i;
        i += 1;
        let mut objects = 1;
        while objects > 0 {
            match *body.get(i)? {
                b'{' => objects += 1,
                b'}' => objects -= 1,
                b'"' => {
                    i += 1;
                    loop {
                        match *body.get(i)? {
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
        rows.push(base + start..base + i);
        if i != body.len() {
            if body[i] != b',' || i + 1 == body.len() {
                return None;
            }
            i += 1;
        }
    }
    Some(rows)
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
    let Some((old_start, old_body)) = body(old) else {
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
    let Some(previous) = ranges(old_start, old_body) else {
        return -1;
    };
    if previous.len() != old_count {
        return -1;
    }
    let Some(next) = ranges(start, next_body) else {
        return -1;
    };
    if next.is_empty() || next.len() > capacity {
        return -1;
    }
    let mut reused = false;
    for (index, range) in next.iter().enumerate() {
        let unchanged = previous
            .get(index)
            .is_some_and(|before| old[before.clone()] == new[range.clone()]);
        reused |= unchanged;
        unsafe {
            output.add(index).write(Row {
                offset: range.start,
                length: range.len(),
                unchanged,
            })
        };
    }
    if reused { next.len() as isize } else { -1 }
}
