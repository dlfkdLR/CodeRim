//! Tool calls retained for a live Claude session, in transcript order.
use crate::json_compat::{Object, supported_strings};
use memchr::{memchr, memmem, memrchr};
use serde::Deserialize;
use serde::de::{SeqAccess, Visitor};
use std::{
    ffi::c_void,
    fmt,
    fs::File,
    io::{Read, Seek, SeekFrom},
    mem::ManuallyDrop,
    os::fd::FromRawFd,
    ptr, slice,
};

const CHUNK: usize = 8 * 1024 * 1024;
const NEEDLE: &[u8] = br#""tool_use""#;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ToolRun {
    date: f64,
    count: usize,
}
type Fallback = unsafe extern "C" fn(*const u8, usize) -> ToolRun;
type Emit = unsafe extern "C" fn(*mut c_void, ToolRun);

#[derive(Deserialize)]
struct Header<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
    #[serde(rename = "isSidechain")]
    sidechain: Option<bool>,
    timestamp: Option<&'a str>,
    message: Option<Object<Message>>,
}
#[derive(Deserialize)]
struct Message {
    #[serde(default, deserialize_with = "count_blocks")]
    content: usize,
}
#[derive(Deserialize)]
struct Block<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
}

fn count_blocks<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    struct Blocks;
    impl<'de> Visitor<'de> for Blocks {
        type Value = usize;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an array of content objects")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<usize, A::Error> {
            let mut calls = 0;
            while let Some(Object(block)) = seq.next_element::<Object<Block<'_>>>()? {
                calls += usize::from(block.kind == Some("tool_use"));
            }
            Ok(calls)
        }
    }
    d.deserialize_seq(Blocks)
}

fn parse(line: &[u8]) -> Option<ToolRun> {
    if !supported_strings::<true>(line, |s| str::from_utf8(s).is_ok()) {
        return None;
    }
    let Object(row): Object<Header<'_>> = serde_json::from_slice(line).ok()?;
    let count = row.message.map_or(0, |m| m.0.content);
    if row.kind != Some("assistant") || row.sidechain == Some(true) || count == 0 {
        return Some(ToolRun::default());
    }
    let date = crate::log_timestamp::parse(row.timestamp?.as_bytes(), true)?;
    Some(ToolRun { date, count })
}

// Match the original raw marker check, including when the only occurrence is
// in an unrelated property. One fallback receives exactly one complete record.
fn visit(data: &[u8], fallback: Fallback, mut emit: impl FnMut(ToolRun)) {
    let finder = memmem::Finder::new(NEEDLE);
    let mut next = 0;
    while let Some(at) = finder.find(&data[next..]) {
        let hit = next + at;
        let start = memrchr(b'\n', &data[next..hit]).map_or(next, |i| next + i + 1);
        let end = memchr(b'\n', &data[hit..]).map_or(data.len(), |i| hit + i);
        let line = &data[start..end];
        let run = parse(line).unwrap_or_else(|| unsafe { fallback(line.as_ptr(), line.len()) });
        if run.count != 0 && run.count <= line.len() && run.date.is_finite() {
            emit(run);
        }
        if end == data.len() {
            break;
        }
        next = end + 1;
    }
}

/// # Safety
/// The byte span is readable through all callbacks. Neither callback retains a borrowed pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_tool_runs(
    data: *const u8,
    length: usize,
    context: *mut c_void,
    fallback: Option<Fallback>,
    emit: Option<Emit>,
) {
    let (Some(fallback), Some(emit)) = (fallback, emit) else {
        return;
    };
    if data.is_null() || length == 0 || length > isize::MAX as usize {
        return;
    }
    visit(
        unsafe { slice::from_raw_parts(data, length) },
        fallback,
        |run| unsafe { emit(context, run) },
    );
}

#[derive(Clone, Copy)]
struct Entry {
    date: f64,
    through: usize,
}
#[derive(Default)]
pub struct History {
    entries: Vec<Entry>,
    total: usize,
    ordered: bool,
    oldest: Option<f64>,
}
impl History {
    fn append(&mut self, run: ToolRun) {
        self.total += run.count;
        self.oldest = Some(self.oldest.map_or(run.date, |d| d.min(run.date)));
        if let Some(last) = self.entries.last_mut() {
            if last.date.to_bits() == run.date.to_bits() {
                last.through = self.total;
                return;
            }
            if last.date > run.date {
                self.ordered = false;
            }
        } else {
            self.ordered = true;
        }
        self.entries.push(Entry {
            date: run.date,
            through: self.total,
        });
    }
    fn runs(&self) -> impl Iterator<Item = ToolRun> + '_ {
        let mut previous = 0;
        self.entries.iter().map(move |e| {
            let count = e.through - previous;
            previous = e.through;
            ToolRun {
                date: e.date,
                count,
            }
        })
    }
    fn count(&self, since: f64) -> usize {
        if since.is_nan() {
            return 0;
        }
        if self.oldest.is_some_and(|d| since <= d) {
            return self.total;
        }
        if self.ordered {
            let i = self.entries.partition_point(|r| r.date < since);
            return self.total - i.checked_sub(1).map_or(0, |j| self.entries[j].through);
        }
        self.runs()
            .filter(|r| r.date >= since)
            .map(|r| r.count)
            .sum()
    }
}

/// # Safety
/// The history and output callback stay live through the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_tool_history_visit(
    history: *const History,
    ctx: *mut c_void,
    emit: Option<Emit>,
) {
    if let (Some(h), Some(emit)) = (unsafe { history.as_ref() }, emit) {
        for r in h.runs() {
            unsafe { emit(ctx, r) }
        }
    }
}

/// # Safety
/// A non-null pointer must denote a live immutable history.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_tool_history_count(
    history: *const History,
    since: f64,
) -> usize {
    unsafe { history.as_ref() }.map_or(0, |h| h.count(since))
}

/// # Safety
/// Every non-null owned history is freed exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_tool_history_free(history: *mut History) {
    if !history.is_null() {
        drop(unsafe { Box::from_raw(history) });
    }
}

/// # Safety
/// The caller lends a regular, exclusively used descriptor and immutable old history.
/// The offset and new-history slot are valid, exclusive and nonoverlapping. A changed
/// history transfers ownership to the caller, who also still owns the old snapshot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_tool_history_read(
    fd: i32,
    offset: *mut u64,
    observed_size: u64,
    old: *const History,
    fallback: Option<Fallback>,
    cutoff: Option<extern "C" fn() -> f64>,
    output: *mut *mut History,
) -> i32 {
    let (Some(offset), Some(output), Some(fallback), Some(cutoff)) = (
        unsafe { offset.as_mut() },
        unsafe { output.as_mut() },
        fallback,
        cutoff,
    ) else {
        return 0;
    };
    if fd < 0 || *offset >= observed_size {
        return 0;
    }
    let mut input = ManuallyDrop::new(unsafe { File::from_raw_fd(fd) });
    if input.seek(SeekFrom::Start(*offset)).is_err() {
        return 0;
    }
    let reserve = (observed_size - *offset).min(CHUNK as u64) as usize;
    let mut bytes = Vec::with_capacity(reserve);
    // The file can grow after stat. Read up to the shipping per-poll limit.
    if (&*input)
        .take(CHUNK as u64)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return 0;
    }
    let Some(lf) = memrchr(b'\n', &bytes) else {
        return 0;
    };
    let consumed = lf + 1;
    let Some(next) = offset.checked_add(consumed as u64) else {
        return 0;
    };
    let mut appended: Vec<ToolRun> = Vec::new();
    visit(&bytes[..consumed], fallback, |run| {
        if let Some(last) = appended.last_mut()
            && last.date.to_bits() == run.date.to_bits()
        {
            last.count += run.count;
        } else {
            appended.push(run);
        }
    });
    let cutoff = cutoff();
    let cutoff = if cutoff.is_nan() {
        f64::NEG_INFINITY
    } else {
        cutoff
    };
    let old = unsafe { old.as_ref() };
    appended.retain(|r| r.date >= cutoff);
    let expired = old.and_then(|h| h.oldest).is_some_and(|x| x < cutoff);
    *offset = next;
    if !expired && appended.is_empty() {
        return 0;
    }
    let mut history = History::default();
    if let Some(old) = old {
        if expired {
            for run in old.runs().filter(|r| r.date >= cutoff) {
                history.append(run);
            }
        } else {
            history.entries.reserve(old.entries.len() + appended.len());
            history.entries.extend_from_slice(&old.entries);
            history.total = old.total;
            history.oldest = old.oldest;
            history.ordered = old.ordered;
        }
    }
    for run in appended {
        history.append(run);
    }
    *output = if history.total == 0 {
        ptr::null_mut()
    } else {
        Box::into_raw(Box::new(history))
    };
    1
}
