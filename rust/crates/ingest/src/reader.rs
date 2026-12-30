use crate::{Batch, Checkpoint, Context, Platform, Source, claude, codex, identity};
use std::io::{self, BufRead};

pub const MAX_LINE_BYTES: usize = 1_048_576;
/// Stable evidence recorded when a row exceeds the reader's size bound.
pub const OVERSIZED_RECORD: &str = "line exceeds the 1 MiB safety limit";
pub const MAX_BATCH_LINES: usize = 4096;
/// Soft boundary between records. A final line may add up to MAX_LINE_BYTES
/// before terminating or entering quarantine.
pub const MAX_BATCH_BYTES: usize = 8 * MAX_LINE_BYTES;

/// Read a source already positioned at start.offset. Freeze the file size at
/// the caller (for example with Read::take). Resume with the returned offset,
/// not the reader's physical position after buffering or an unfinished tail.
pub fn read_batch(
    reader: &mut impl BufRead,
    start: &Checkpoint,
    context: &Context<'_>,
    limit: usize,
) -> io::Result<Batch> {
    read_batch_for(reader, start, context, limit, Platform::native())
}

pub fn read_batch_for(
    reader: &mut impl BufRead,
    start: &Checkpoint,
    context: &Context<'_>,
    limit: usize,
    platform: Platform,
) -> io::Result<Batch> {
    // Existing native deletion operations cover the entire millisecond.
    read_batch_precise(reader, start, context, limit, platform, 999_999)
}

/// Restore the sub-millisecond part of a Swift v18 deletion boundary.
pub fn read_batch_precise(
    reader: &mut impl BufRead,
    start: &Checkpoint,
    context: &Context<'_>,
    limit: usize,
    platform: Platform,
    cutoff_ns: u32,
) -> io::Result<Batch> {
    if cutoff_ns >= 1_000_000 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid cutoff fraction",
        ));
    }
    if limit == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty line budget",
        ));
    }
    let mut batch = Batch {
        checkpoint: start.clone(),
        cutoff_ns,
        ..Default::default()
    };
    if context.source == Source::Codex && batch.checkpoint.session_id.is_none() {
        batch.checkpoint.session_id = identity::filename_session(context.filename, platform);
    }
    let mut revisions = std::collections::HashMap::new();
    let mut line = Vec::new();
    let mut consumed = 0usize;
    'lines: while batch.lines < limit.min(MAX_BATCH_LINES) && consumed < MAX_BATCH_BYTES {
        line.clear();
        let position = batch.checkpoint.offset;
        let mut next = position;
        loop {
            let buf = reader.fill_buf()?;
            if buf.is_empty() {
                batch.incomplete = next != position || batch.checkpoint.skipping_oversized;
                if batch.checkpoint.skipping_oversized {
                    batch.checkpoint.offset = next;
                }
                break 'lines;
            }
            // A Cursor or memory-mapped reader may expose the entire source
            // at once. Never copy or examine an unbounded chunk.
            let chunk = &buf[..buf.len().min(64 * 1024)];
            let end = chunk.iter().position(|b| *b == b'\n');
            let len = end.unwrap_or(chunk.len());
            let used = len + usize::from(end.is_some());
            next = next.checked_add(used as u64).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "source offset overflow")
            })?;
            if !batch.checkpoint.skipping_oversized {
                if line.len() + len > MAX_LINE_BYTES {
                    batch.record(context, None, OVERSIZED_RECORD);
                    batch.checkpoint.skipping_oversized = true;
                } else if end.is_none() || !line.is_empty() {
                    line.extend_from_slice(&chunk[..len]);
                }
            }
            if end.is_some() && !batch.checkpoint.skipping_oversized {
                let row = if line.is_empty() {
                    &chunk[..len]
                } else {
                    &line
                };
                let row = row.strip_suffix(b"\r").unwrap_or(row);
                // Only the initial position can have an encoding marker.
                let row = if position == 0 {
                    row.strip_prefix(b"\xef\xbb\xbf").unwrap_or(row)
                } else {
                    row
                };
                if !row.iter().all(u8::is_ascii_whitespace) {
                    match context.source {
                        Source::Codex => codex::consume(&mut batch, row, context, platform),
                        Source::Claude => {
                            claude::consume(&mut batch, row, context, platform, &mut revisions)
                        }
                    }
                }
            }
            reader.consume(used);
            consumed += used;

            if end.is_some() {
                batch.checkpoint.skipping_oversized = false;
                batch.checkpoint.offset = next;
                batch.lines += 1;
                break;
            }
            if batch.checkpoint.skipping_oversized && consumed >= MAX_BATCH_BYTES {
                batch.checkpoint.offset = next;
                break 'lines;
            }
        }
    }
    if !batch.excluded_ids.is_empty() {
        batch.excluded_ids.sort_unstable();
        batch.excluded_ids.dedup();
        batch
            .events
            .retain(|event| batch.excluded_ids.binary_search(&event.id).is_err());
    }
    batch.project_changed = context.source == Source::Codex
        && batch.checkpoint.project_id.is_some()
        && (start.project_id != batch.checkpoint.project_id
            || start.project_name != batch.checkpoint.project_name);
    Ok(batch)
}
