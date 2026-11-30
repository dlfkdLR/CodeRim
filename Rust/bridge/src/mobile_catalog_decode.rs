//! Extract the two flat catalogs emitted by Relay.response. Only compact, unescaped
//! id/name pairs take this path. Foundation still decodes every other snapshot field.
use super::alloc::{boxed::Box, vec::Vec};
use core::{ffi::c_int, ptr, slice};

unsafe extern "C" {
    fn memchr(bytes: *const u8, byte: c_int, count: usize) -> *const u8;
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
