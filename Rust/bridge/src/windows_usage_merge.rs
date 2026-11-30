//! Reconcile repeated accounting events found in active logs and their copies.
use crate::RawUsage;

fn written(usage: RawUsage) -> i64 {
    if usage.has_written != 0 {
        usage.written
    } else {
        0
    }
}

fn uncached(usage: RawUsage) -> i64 {
    usage
        .input
        .wrapping_sub(usage.cached)
        .wrapping_sub(written(usage))
        .max(0)
}

#[repr(C)]
pub struct ClaudeRevision {
    usage: RawUsage,
    next_owner: i32,
    next_time: i32,
    repaired: i32,
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_windows_claude_revision_v1(
    first: RawUsage,
    next: RawUsage,
    first_time: i64,
    next_time: i64,
    first_has_parent: i32,
    next_parent_matches_first: i32,
    first_repaired: i32,
    next_repaired: i32,
) -> ClaudeRevision {
    let cached = first.cached.max(next.cached);
    let written = written(first).max(written(next));
    let input = uncached(first).max(uncached(next));
    ClaudeRevision {
        usage: RawUsage {
            input: input.wrapping_add(cached).wrapping_add(written),
            cached,
            output: first.output.max(next.output),
            written,
            has_written: 1,
        },
        next_owner: i32::from(first_has_parent == 0 && next_parent_matches_first != 0),
        next_time: i32::from(next_time <= first_time),
        repaired: i32::from(first_repaired != 0 || next_repaired != 0),
    }
}

#[repr(C)]
pub struct CodexRevision {
    next_usage: i32,
    accept_price: i32,
    repaired: i32,
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_windows_codex_revision_v1(
    first: RawUsage,
    next: RawUsage,
    first_repaired: i32,
    next_repaired: i32,
) -> CodexRevision {
    let same = (first.input, first.cached, first.output) == (next.input, next.cached, next.output);
    CodexRevision {
        next_usage: i32::from(same && first.has_written == 0 && next.has_written != 0),
        accept_price: i32::from(same),
        repaired: i32::from(first_repaired != 0 || next_repaired != 0),
    }
}
