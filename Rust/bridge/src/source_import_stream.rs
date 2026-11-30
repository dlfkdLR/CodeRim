//! Stream the local usage source from its already-verified descriptor. Only
//! complete rows and quarantined bytes contribute to a committed fingerprint.
use memchr::{memchr, memmem};
use std::io;

const READ_SIZE: usize = 256 * 1024;
const COMMIT_LINES: usize = 1_000;
const COMMIT_EVENTS: usize = 256;

pub struct SourceStream {
    bytes: Vec<u8>,
    base: i64,
    remaining: i64,
    maximum_line: usize,
    codex: bool,
    skipping: bool,
    started: bool,
    reading: bool,
    consumed: usize,
    searched: usize,
    hashed: usize,
    lines: usize,
}

#[repr(C)]
#[derive(Default)]
pub struct SourceStep {
    kind: i32,
    skipping: u8,
    oversized: u8,
    evidence: u8,
    position: i64,
    committed: i64,
    row: *const u8,
    row_length: usize,
    hash: *const u8,
    hash_length: usize,
}

impl SourceStream {
    fn read(&mut self, fd: i32, expired: bool) -> i32 {
        if self.reading {
            return -1;
        }
        if self.remaining == 0 || (self.started && expired) {
            return -2;
        }
        self.base += self.consumed as i64;
        self.searched -= self.consumed;
        if self.consumed == self.bytes.len() {
            if self.bytes.capacity() > READ_SIZE * 2 {
                self.bytes = Vec::new();
            } else {
                self.bytes.clear();
            }
        } else if self.consumed != 0 {
            self.bytes.copy_within(self.consumed.., 0);
            self.bytes.truncate(self.bytes.len() - self.consumed);
        }
        self.consumed = 0;
        self.hashed = 0;
        let limit = self.remaining.min(READ_SIZE as i64) as usize;
        self.bytes.reserve(limit);
        let length = self.bytes.len();
        // read(2) initializes at most limit bytes of the reserved suffix.
        let count = loop {
            let result =
                unsafe { libc::read(fd, self.bytes.as_mut_ptr().add(length).cast(), limit) };
            if result >= 0 {
                break result as usize;
            }
            if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return -1;
            }
        };
        if count > 0 {
            unsafe { self.bytes.set_len(length + count) };
            self.remaining -= count as i64;
            self.started = true;
            self.reading = true;
        }
        count as i32
    }

    fn step(&mut self, kind: i32, flush_hash: bool) -> SourceStep {
        let mut step = SourceStep {
            kind,
            skipping: self.skipping.into(),
            committed: self.base + self.consumed as i64,
            ..Default::default()
        };
        if flush_hash && self.hashed < self.consumed {
            let span = &self.bytes[self.hashed..self.consumed];
            step.hash = span.as_ptr();
            step.hash_length = span.len();
            self.hashed = self.consumed;
        }
        step
    }

    fn next(&mut self, pending_events: usize) -> SourceStep {
        if !self.reading {
            return SourceStep::default();
        }
        if self.skipping {
            let newline = memchr(b'\n', &self.bytes);
            self.consumed = newline.map_or(self.bytes.len(), |at| at + 1);
            self.searched = self.consumed;
            self.skipping = newline.is_none();
        }
        while !self.skipping {
            if self.lines == COMMIT_LINES || pending_events >= COMMIT_EVENTS {
                self.lines = 0;
                return self.step(2, true);
            }
            let Some(delta) = memchr(b'\n', &self.bytes[self.searched..]) else {
                break;
            };
            let end = self.searched + delta;
            let start = self.consumed;
            self.consumed = end + 1;
            self.searched = self.consumed;
            self.lines += 1;
            let row = &self.bytes[start..end];
            if !self.codex || super::activity_fields::is_import_candidate(row) {
                let (pointer, length) = (row.as_ptr(), row.len());
                return SourceStep {
                    row: pointer,
                    row_length: length,
                    position: self.base + start as i64,
                    ..self.step(1, false)
                };
            }
        }
        let tail = &self.bytes[self.consumed..];
        let oversized = tail.len() > self.maximum_line;
        let position = self.base + self.consumed as i64;
        let mut evidence = false;
        if oversized {
            let marker: &[u8] = if self.codex {
                br#""token_count""#
            } else {
                br#""type":"assistant""#
            };
            evidence = memmem::find(tail, marker).is_some();
            self.skipping = true;
            self.consumed = self.bytes.len();
        }
        self.searched = self.bytes.len();
        self.reading = false;
        SourceStep {
            position,
            oversized: oversized.into(),
            evidence: evidence.into(),
            ..self.step(3, true)
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_open_source_stream(
    offset: i64,
    budget: i64,
    maximum_line: usize,
    codex: u8,
    skipping: u8,
) -> *mut SourceStream {
    if offset < 0 || budget < 0 || maximum_line > isize::MAX as usize {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(SourceStream {
        bytes: Vec::new(),
        base: offset,
        remaining: budget.min(i64::MAX - offset),
        maximum_line,
        codex: codex != 0,
        skipping: skipping != 0,
        started: false,
        reading: false,
        consumed: 0,
        searched: 0,
        hashed: 0,
        lines: 0,
    }))
}

/// # Safety
/// The caller owns the live stream exclusively during this call and holds the
/// supplied file descriptor open with its cursor at the next input position.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_read_source_stream(
    stream: *mut SourceStream,
    fd: i32,
    expired: u8,
) -> i32 {
    unsafe { stream.as_mut() }.map_or(-1, |s| s.read(fd, expired != 0))
}

/// # Safety
/// The caller owns the live stream exclusively and consumes borrowed output
/// before the next stream operation. Clear committed events after a commit step.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_next_source_step(
    stream: *mut SourceStream,
    pending_events: usize,
) -> SourceStep {
    unsafe { stream.as_mut() }.map_or_else(SourceStep::default, |s| s.next(pending_events))
}

/// # Safety
/// Pass a null pointer or the single owned handle returned by open.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_close_source_stream(stream: *mut SourceStream) {
    if !stream.is_null() {
        drop(unsafe { Box::from_raw(stream) });
    }
}
