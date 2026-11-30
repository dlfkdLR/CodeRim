//! Extract the two flat catalogs emitted by Relay.response. Only compact, unescaped
//! id/name pairs take this path. Foundation still decodes every other snapshot field.
use super::alloc::{boxed::Box, vec::Vec};
use core::{ptr, slice};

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

    // These bytes are copied verbatim for JSONDecoder. We need the end of the field,
    // including nested structures and quoted delimiters, without interpreting its value.
    fn skip_field(&mut self) -> Option<()> {
        let mut depth = 0_usize;
        let mut quoted = false;
        while let Some(&b) = self.bytes.get(self.pos) {
            match b {
                b'\\' if quoted => {
                    self.bytes.get(self.pos + 1)?;
                    self.pos += 2;
                    continue;
                }
                b'"' => quoted = !quoted,
                b'{' | b'[' if !quoted => depth += 1,
                b',' | b'}' if !quoted && depth == 0 => return Some(()),
                b'}' | b']' if !quoted => depth = depth.checked_sub(1)?,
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
