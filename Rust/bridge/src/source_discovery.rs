//! Order session paths without repeatedly asking Foundation to construct strings.
#[cfg(target_os = "macos")]
#[path = "source_directory_scan.rs"]
mod directory;

use std::slice;

const MAX_FILES: usize = 50_000;
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// # Safety
/// The two nonoverlapping buffers must be valid for the specified lengths.
/// The output contains aligned u32 slots. No pointer outlives this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_order_session_paths(
    bytes: *const u8,
    length: usize,
    indices: *mut u32,
    count: usize,
) -> u8 {
    if bytes.is_null()
        || indices.is_null()
        || !(1..=MAX_FILES).contains(&count)
        || length < count
        || length > MAX_BYTES
    {
        return 0;
    }
    // SAFETY: the caller lends bounded input and separate output during sorting.
    let bytes = unsafe { slice::from_raw_parts(bytes, length) };
    let Some(packed) = bytes.strip_suffix(&[0]) else {
        return 0;
    };
    let mut names = packed.split(|b| *b == 0);
    let Some(first) = names.next() else { return 0 };
    // A shared Unicode directory cancels from every comparison. The slash
    // ends that component, so distinct names retain Swift's ASCII ordering.
    let prefix = match first.iter().rposition(|b| !b.is_ascii()) {
        Some(i) => match first[i..].iter().position(|b| *b == b'/') {
            Some(j) => &first[..=i + j],
            None => return 0,
        },
        None => &first[..0],
    };
    let mut entries = Vec::with_capacity(count);
    for (i, name) in std::iter::once(first).chain(names).enumerate() {
        let Some(suffix) = name.strip_prefix(prefix) else {
            return 0;
        };
        if i >= count || name.is_empty() || !suffix.is_ascii() {
            return 0;
        }
        entries.push((suffix, i as u32));
    }
    if entries.len() != count {
        return 0;
    }
    // The original position resolves duplicate paths from overlapping roots.
    entries.sort_unstable();
    // SAFETY: all input was checked before the first output write.
    let output = unsafe { slice::from_raw_parts_mut(indices, count) };
    for (out, (_, index)) in output.iter_mut().zip(entries) {
        *out = index;
    }
    1
}

/// Return 1 for a source directory, its parent, or a descendant. ASCII paths
/// have the same separator boundaries in Swift and Rust. Other paths retain
/// Swift's canonical-equivalence and grapheme-aware prefix comparisons.
///
/// # Safety
/// Each non-empty buffer must be readable for the supplied length. The first
/// buffer contains NUL-terminated ASCII roots prepared by the watcher. No
/// pointer is retained. A return value of 2 requests the Swift comparison.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_watch_path(
    roots: *const u8,
    roots_len: usize,
    path: *const u8,
    path_len: usize,
) -> u8 {
    if roots_len == 0 {
        return 0;
    }
    if roots.is_null()
        || path.is_null()
        || roots_len > isize::MAX as usize
        || path_len > isize::MAX as usize
    {
        return 2;
    }
    let roots = unsafe { slice::from_raw_parts(roots, roots_len) };
    let path = unsafe { slice::from_raw_parts(path, path_len) };
    let Some(roots) = roots.strip_suffix(&[0]) else {
        return 2;
    };
    if !path.is_ascii() {
        return 2;
    }
    fn child_of(path: &[u8], parent: &[u8]) -> bool {
        path.strip_prefix(parent)
            .is_some_and(|tail| tail.first() == Some(&b'/'))
    }
    u8::from(
        roots
            .split(|&b| b == 0)
            .any(|root| root == path || child_of(path, root) || child_of(root, path)),
    )
}

/// Per-invocation state stays on the actor's async frame while a source is processed.
#[derive(Default)]
#[repr(C)]
pub struct SourceRefreshPass {
    cursor: usize,
    visited: usize,
    preferred_plus_one: usize,
    processed: i64,
    fingerprint: i64,
    has_more: u8,
}

#[derive(Default)]
#[repr(C)]
pub struct SourceRefreshStep {
    index: usize,
    byte_limit: i64,
}

/// # Safety
/// The caller grants exclusive access to a live, initialized pass during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_source_refresh_next(
    pass: *mut SourceRefreshPass,
    count: usize,
    maximum_bytes: i64,
    minimum_source_bytes: i64,
    before_deadline: u8,
) -> SourceRefreshStep {
    let Some(p) = (unsafe { pass.as_mut() }) else {
        return SourceRefreshStep::default();
    };
    if p.visited >= count || p.cursor >= count || minimum_source_bytes < 0 {
        return SourceRefreshStep::default();
    }
    let remaining = maximum_bytes
        .saturating_sub(p.processed)
        .saturating_sub(p.fingerprint);
    // A slow discovery must still leave the first source a chance to make progress.
    if remaining <= 0 || (p.visited != 0 && before_deadline == 0) {
        p.has_more = 1;
        return SourceRefreshStep::default();
    }
    let index = p.cursor;
    p.visited += 1;
    p.cursor = if index + 1 == count { 0 } else { index + 1 };
    // Reserve a complete-line read for another source, even during prefix verification.
    let reserve = if p.visited < count && remaining / 2 >= minimum_source_bytes {
        minimum_source_bytes
    } else {
        0
    };
    SourceRefreshStep {
        index,
        byte_limit: remaining - reserve,
    }
}

/// # Safety
/// The caller grants exclusive access to the same pass after processing its selected index.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_source_refresh_complete(
    pass: *mut SourceRefreshPass,
    index: usize,
    processed: i64,
    fingerprint: i64,
    has_more: u8,
) {
    let Some(p) = (unsafe { pass.as_mut() }) else {
        return;
    };
    if processed < 0 || fingerprint < 0 {
        return;
    }
    if has_more != 0 {
        p.has_more = 1;
        // Only a source reached after earlier work received a reduced allowance.
        if p.preferred_plus_one == 0 && (p.processed != 0 || p.fingerprint != 0) {
            p.preferred_plus_one = index.saturating_add(1);
        }
    }
    p.processed = p.processed.saturating_add(processed);
    p.fingerprint = p.fingerprint.saturating_add(fingerprint);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(bytes: &[u8], count: usize) -> (u8, Vec<u32>) {
        let mut indices = vec![u32::MAX; count];
        // SAFETY: these are aligned, disjoint buffers, live across the call.
        let code = unsafe {
            cr_order_session_paths(bytes.as_ptr(), bytes.len(), indices.as_mut_ptr(), count)
        };
        (code, indices)
    }

    #[test]
    fn identical_paths_keep_enumeration_order() {
        assert_eq!(order(b"/a/z\0/a/a\0/a/z\0", 3), (1, vec![1, 0, 2]));
        assert_eq!(
            order("/한글/z\0/한글/7\0/한글/a\0".as_bytes(), 3),
            (1, vec![1, 2, 0])
        );
    }

    #[test]
    fn unsupported_batches_leave_destination_untouched() {
        for names in [
            "/a\0/b",
            "/a\0\0",
            "/a\0/b\0/c\0",
            "/a\0",
            "/한글/가\0/한글/a\0",
            "/한글/a\0/다른/b\0",
            "/a\0/é\0",
        ] {
            assert_eq!(order(names.as_bytes(), 2), (0, vec![u32::MAX; 2]));
        }
        assert_eq!(order(b"/z\0", 0), (0, vec![]));
    }
}
