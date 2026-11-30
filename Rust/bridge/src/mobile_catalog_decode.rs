//! Extract the two flat catalogs emitted by Relay.response. Only compact, unescaped
//! id/name pairs take this path. Foundation still decodes every other snapshot field.
use super::alloc::{boxed::Box, vec::Vec};
use core::{ffi::c_int, ptr, slice};

unsafe extern "C" {
    fn memchr(bytes: *const u8, byte: c_int, count: usize) -> *const u8;
}

// Work only on an already-decoded snapshot, and keep at most one moderate response
// per client. Tiny and very large bodies keep the ordinary decoder.
const REFRESH_BODY_LIMIT: usize = 32 * 1024;

fn refresh_seconds(field: &[u8]) -> Option<f64> {
    let (seconds, fraction) = field
        .iter()
        .position(|&ch| ch == b'.')
        .map_or((field, None), |dot| {
            (&field[..dot], Some(&field[dot + 1..]))
        });
    if seconds.is_empty() || seconds.len() > 10 || (seconds.len() > 1 && seconds[0] == b'0') {
        return None;
    }
    fn digits(bytes: &[u8]) -> Option<u64> {
        bytes.iter().try_fold(0, |value, &ch| {
            ch.is_ascii_digit()
                .then(|| value * 10 + u64::from(ch - b'0'))
        })
    }
    let whole = digits(seconds)?;
    let millis = match fraction {
        None => 0,
        Some(f) if (1..=3).contains(&f.len()) => digits(f)? * [100, 10, 1][f.len() - 1],
        _ => return None,
    };
    // Unix seconds from Date.now()/1000. This integer millisecond count is exact in a Double.
    Some((whole * 1000 + millis) as f64 / 1000.0)
}

// The two markers have rare anchor bytes in an ordinary relay response. Darwin's
// vectorized memchr skips whole provider lists between occurrences.
fn find_marker(bytes: &[u8], marker: &[u8], anchor: usize) -> Option<usize> {
    let mut cursor = anchor;
    while cursor < bytes.len() {
        let rest = &bytes[cursor..];
        // SAFETY: memchr is bounded by rest and returns a pointer within it or null.
        let found = unsafe { memchr(rest.as_ptr(), i32::from(marker[anchor]), rest.len()) };
        if found.is_null() {
            return None;
        }
        let position = cursor + unsafe { found.offset_from(rest.as_ptr()) } as usize;
        let start = position - anchor;
        if bytes[start..].starts_with(marker) {
            return Some(start);
        }
        cursor = position + 1;
    }
    None
}

fn refresh_span(bytes: &[u8], decoded: f64) -> Option<Span> {
    if !decoded.is_finite() {
        return None;
    }
    // Codable already found state.evaluatedAt in this document. With no Unicode
    // escapes, its ASCII property name must occur literally. A second occurrence
    // (including in an unrelated object or string) makes the location ambiguous.
    let key = br#""evaluatedAt""#;
    let pos = find_marker(bytes, key, 10)? + key.len();
    if bytes.get(pos) != Some(&b':')
        || find_marker(&bytes[pos..], key, 10).is_some()
        || find_marker(bytes, br"\u", 0).is_some()
    {
        return None;
    }
    let start = pos + 1;
    let count = bytes
        .get(start..)?
        .iter()
        .take_while(|b| b.is_ascii_digit() || **b == b'.')
        .count();
    let end = start + count;
    if !matches!(bytes.get(end), Some(b',' | b'}'))
        || refresh_seconds(&bytes[start..end])?.to_bits() != decoded.to_bits()
    {
        return None;
    }
    Some(Span {
        start: start as u32,
        end: end as u32,
    })
}

/// # Safety
/// The caller lends an initialized body already decoded as MobileSnapshotResponse
/// and its state.evaluatedAt value. No pointers are retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_refresh_clock_span(
    input: *const u8,
    length: usize,
    decoded: f64,
) -> Span {
    if input.is_null() || !(512..=REFRESH_BODY_LIMIT).contains(&length) {
        return Span::default();
    }
    refresh_span(unsafe { slice::from_raw_parts(input, length) }, decoded).unwrap_or_default()
}

/// # Safety
/// Both complete response spans are borrowed for this call. The range belongs to
/// the previously decoded response. All bytes outside the replaced number must match.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_refresh_clock(
    previous: *const u8,
    old_len: usize,
    span: Span,
    current: *const u8,
    len: usize,
) -> f64 {
    if previous.is_null()
        || current.is_null()
        || !(512..=REFRESH_BODY_LIMIT).contains(&old_len)
        || !(512..=REFRESH_BODY_LIMIT).contains(&len)
    {
        return f64::NAN;
    }
    let (start, end) = (span.start as usize, span.end as usize);
    if start == 0 || start >= end || end >= old_len {
        return f64::NAN;
    }
    let Some(next_end) = len.checked_sub(old_len - end) else {
        return f64::NAN;
    };
    if next_end <= start || next_end - start > 14 {
        return f64::NAN;
    }
    let old = unsafe { slice::from_raw_parts(previous, old_len) };
    let next = unsafe { slice::from_raw_parts(current, len) };
    if old[..start] != next[..start] || old[end..] != next[next_end..] {
        return f64::NAN;
    }
    refresh_seconds(&next[start..next_end]).unwrap_or(f64::NAN)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Span {
    start: u32,
    end: u32,
}

#[repr(C)]
pub struct Provider {
    id: Span,
    name: Span,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Catalog {
    content: Span,
    first: u32,
    count: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct Plan {
    providers: *mut Provider,
    count: usize,
    available: Catalog,
    display: Catalog,
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take(&mut self, prefix: &[u8]) -> bool {
        if self.bytes[self.pos..].starts_with(prefix) {
            self.pos += prefix.len();
            true
        } else {
            false
        }
    }

    fn plain_string(&mut self) -> Option<Span> {
        let start = self.pos;
        while let Some(&b) = self.bytes.get(self.pos) {
            self.pos += 1;
            match b {
                b'"' => {
                    return Some(Span {
                        start: start as u32,
                        end: (self.pos - 1) as u32,
                    });
                }
                b'\\' | 0..=31 => return None,
                _ => {}
            }
        }
        None
    }

    fn catalog(&mut self, rows: &mut Vec<Provider>) -> Option<Catalog> {
        if !self.take(b"[") {
            return None;
        }
        let start = self.pos as u32;
        let first = rows.len();
        if !self.take(b"]") {
            loop {
                if rows.len() == 1700 || !self.take(br#"{"id":""#) {
                    return None;
                }
                let id = self.plain_string()?;
                if !self.take(br#","name":""#) {
                    return None;
                }
                let name = self.plain_string()?;
                if !self.take(b"}") {
                    return None;
                }
                rows.push(Provider { id, name });
                if self.take(b"]") {
                    break;
                }
                if !self.take(b",") {
                    return None;
                }
            }
        }
        // Foundation sees the original bytes everywhere except this complete array.
        core::str::from_utf8(&self.bytes[start as usize..self.pos - 1]).ok()?;
        Some(Catalog {
            content: Span {
                start,
                end: (self.pos - 1) as u32,
            },
            first: first as u32,
            count: (rows.len() - first) as u32,
        })
    }

    // A notice or other retained string can be much larger than the catalogs. Darwin's
    // byte search jumps to the next quote. An odd run of backslashes escapes that quote.
    fn skip_quoted(&mut self) -> Option<()> {
        loop {
            let tail = &self.bytes[self.pos..];
            // SAFETY: memchr reads at most tail.len() bytes and returns a pointer into tail.
            let quote = unsafe { memchr(tail.as_ptr(), i32::from(b'"'), tail.len()) };
            if quote.is_null() {
                return None;
            }
            let index = unsafe { quote.offset_from(tail.as_ptr()) } as usize;
            let slashes = tail[..index]
                .iter()
                .rev()
                .take_while(|&&b| b == b'\\')
                .count();
            self.pos += index + 1;
            if slashes.is_multiple_of(2) {
                return Some(());
            }
        }
    }

    // These bytes are copied verbatim for JSONDecoder. We need the end of the field,
    // including nested structures and quoted delimiters, without interpreting its value.
    fn skip_field(&mut self) -> Option<()> {
        let mut depth = 0_usize;
        while let Some(&b) = self.bytes.get(self.pos) {
            match b {
                b'"' => {
                    self.pos += 1;
                    self.skip_quoted()?;
                    continue;
                }
                b'{' | b'[' => depth += 1,
                b',' | b'}' if depth == 0 => return Some(()),
                b'}' | b']' => depth = depth.checked_sub(1)?,
                _ => {}
            }
            self.pos += 1;
        }
        None
    }
}

fn parse(bytes: &[u8]) -> Option<Plan> {
    let mut reader = Reader { bytes, pos: 0 };
    let mut rows = Vec::new();
    let mut available = None;
    let mut display = None;
    if !reader.take(b"{") {
        return None;
    }
    loop {
        if !reader.take(b"\"") {
            return None;
        }
        let key = reader.plain_string()?;
        if !reader.take(b":") {
            return None;
        }
        match &bytes[key.start as usize..key.end as usize] {
            b"availableProviders" if available.is_none() => {
                available = Some(reader.catalog(&mut rows)?)
            }
            b"displayProviders" if display.is_none() => display = Some(reader.catalog(&mut rows)?),
            b"availableProviders" | b"displayProviders" => return None,
            _ => reader.skip_field()?,
        }
        if available.is_some() && display.is_some() && rows.len() < 24 {
            return None;
        }
        if reader.take(b"}") {
            break;
        }
        if !reader.take(b",") {
            return None;
        }
    }
    if reader.pos != bytes.len() || rows.len() < 24 {
        return None;
    }
    let available = available?;
    let count = rows.len();
    Some(Plan {
        providers: Box::into_raw(rows.into_boxed_slice()).cast(),
        count,
        available,
        display: display.unwrap_or_default(),
    })
}

/// # Safety
/// A nonnull input lends `length` bytes for the call. The plan contains byte ranges,
/// owns its row table and never retains the original allocation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_catalog_plan(input: *const u8, length: usize) -> Plan {
    if input.is_null() || !(2048..=524_288).contains(&length) {
        return Plan::default();
    }
    parse(unsafe { slice::from_raw_parts(input, length) }).unwrap_or_default()
}

/// # Safety
/// Pass a plan returned by cr_mobile_catalog_plan exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_catalog_free(plan: Plan) {
    if !plan.providers.is_null() {
        unsafe {
            drop(Box::from_raw(ptr::slice_from_raw_parts_mut(
                plan.providers,
                plan.count,
            )))
        };
    }
}

#[cfg(test)]
mod tests {
    use super::super::alloc::{format, string::String};
    use super::*;

    fn document(second: &str) -> String {
        let rows = core::iter::repeat_n(r#"{"id":"같은 ID","name":"Å 길게 쓴 이름"}"#, 80)
            .collect::<Vec<_>>()
            .join(",");
        format!(
            r#"{{"state":{{"nested":{{"availableProviders":[]}}}},"availableProviders":[{rows}]{second}}}"#
        )
    }

    #[test]
    fn refreshed_clock_requires_an_unambiguous_field_and_exact_surrounding_bytes() {
        let before = format!(
            r#"{{"state":{{"evaluatedAt":12.01}},"notice":"{}"}}"#,
            "x".repeat(512)
        );
        let span = refresh_span(before.as_bytes(), 12.01).unwrap();
        let update = |after: &str| unsafe {
            cr_mobile_refresh_clock(
                before.as_ptr(),
                before.len(),
                span,
                after.as_ptr(),
                after.len(),
            )
        };
        for millis in [0, 1, 10, 99, 100, 999] {
            let number = format!("1804000000.{millis:03}");
            let next = before.replace("12.01", &number);
            assert_eq!(
                update(&next).to_bits(),
                number.parse::<f64>().unwrap().to_bits()
            );
        }
        for replacement in ["01", "-0", "12e0", "1.", "0.1234", "0,1"] {
            assert!(update(&before.replace("12.01", replacement)).is_nan());
        }
        assert!(update(&before.replace('x', "y")).is_nan());
        assert!(refresh_span(before.replace("notice", "evaluatedAt").as_bytes(), 12.01).is_none());
        assert!(refresh_span(before.replace("notice", r"not\u0069ce").as_bytes(), 12.01).is_none());
        assert!(refresh_span(before.as_bytes(), 12.0).is_none());
    }

    #[test]
    fn owned_ranges_keep_duplicate_rows_and_the_original_utf8() {
        let input = document(r#","displayProviders":[{"id":"a","name":"b"}]"#);
        let plan = unsafe { cr_mobile_catalog_plan(input.as_ptr(), input.len()) };
        assert_eq!(
            (plan.available.count, plan.display.count, plan.count),
            (80, 1, 81)
        );
        let rows = unsafe { slice::from_raw_parts(plan.providers, plan.count) };
        for row in &rows[..80] {
            assert_eq!(
                &input[row.id.start as usize..row.id.end as usize],
                "같은 ID"
            );
            assert_eq!(
                &input[row.name.start as usize..row.name.end as usize],
                "Å 길게 쓴 이름"
            );
        }
        drop(input);
        assert_eq!(rows[80].id.end - rows[80].id.start, 1);
        unsafe { cr_mobile_catalog_free(plan) };
    }

    #[test]
    fn noncanonical_and_ambiguous_catalogs_return_to_the_native_decoder() {
        for field in [
            r#","availableProviders":[]"#,
            r#","displayProviders":null"#,
            r#","displayProviders":[{"id":"x","name":"y","isPinned":true}]"#,
            r#","displayProviders":[{"id":"x","name":"\u0061"}]"#,
            r#","displayProviders":[{"id":"x","name":"y","name":"z"}]"#,
            r#","display\u0050roviders":[]"#,
        ] {
            assert!(parse(document(field).as_bytes()).is_none(), "{field}");
        }
        let mut bytes = document("").into_bytes();
        let pos = bytes.iter().position(|&b| b >= 128).unwrap();
        bytes[pos] = 0xff;
        assert!(parse(&bytes).is_none());
    }
}
