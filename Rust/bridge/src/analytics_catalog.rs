//! Per-read join between an ordered Codex catalog and opaque IDs stored in CodeRim.
use crate::storage_identity::{DigestText, sha256_hex};
use std::{cmp::Ordering, collections::HashMap, ffi::c_void, slice};

struct Thread {
    digest: [u8; 64],
    first: usize,
    created: Option<f64>,
    updated: Option<f64>,
    indexed: bool,
    detailed: bool,
}

#[derive(Default)]
pub struct Catalog {
    rows: Vec<Thread>,
    first: HashMap<[u8; 64], usize>,
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_analytics_catalog_new() -> *mut Catalog {
    Box::into_raw(Box::default())
}

/// # Safety
/// The caller transfers one owning handle, or null. No outstanding borrow is allowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_analytics_catalog_free(handle: *mut Catalog) {
    if !handle.is_null() {
        // SAFETY: the original allocation is returned exactly once.
        drop(unsafe { Box::from_raw(handle) });
    }
}

/// # Safety
/// handle is an exclusive live handle; id is borrowed for length readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_analytics_catalog_add(
    handle: *mut Catalog,
    id: *const u8,
    length: usize,
    flags: u8,
    created: f64,
    updated: f64,
) -> i32 {
    if handle.is_null() || length > u32::MAX as usize || (length > 0 && id.is_null()) {
        return 0;
    }
    let bytes = if length == 0 {
        &[]
    } else {
        // SAFETY: caller lends the nonempty UTF-8 for this call.
        unsafe { slice::from_raw_parts(id, length) }
    };
    let Some(digest) = sha256_hex(bytes) else {
        return 0;
    };
    // SAFETY: caller exclusively borrows this request's handle.
    let catalog = unsafe { &mut *handle };
    let first = *catalog.first.entry(digest).or_insert(catalog.rows.len());
    catalog.rows.push(Thread {
        digest,
        first,
        created: (flags & 1 != 0).then_some(created),
        updated: (flags & 2 != 0).then_some(updated),
        indexed: flags & 4 != 0,
        detailed: false,
    });
    1
}

/// # Safety
/// The handle is exclusively borrowed; a length of 64 requires 64 readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_analytics_catalog_match(
    handle: *mut Catalog,
    id: *const u8,
    length: usize,
    detailed: bool,
) -> isize {
    if handle.is_null() || length != 64 || id.is_null() {
        return -1;
    }
    // SAFETY: [u8;64] needs byte alignment; the checked input and handle are disjoint.
    let (catalog, digest) = unsafe { (&mut *handle, &*id.cast::<[u8; 64]>()) };
    let Some(&index) = catalog.first.get(digest) else {
        return -1;
    };
    if detailed {
        catalog.rows[index].detailed = true;
    }
    index as isize
}

type Missing = extern "C" fn(*mut c_void, usize) -> bool;
type Emit = extern "C" fn(*mut c_void, usize, DigestText);

/// # Safety
/// The handle remains shared throughout both synchronous callbacks. Callbacks may
/// use context but must not mutate or release the handle. No pointer is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_analytics_catalog_indexed(
    handle: *const Catalog,
    cutoff: f64,
    has_cutoff: bool,
    through: f64,
    distant_past: f64,
    context: *mut c_void,
    missing: Option<Missing>,
    emit: Option<Emit>,
) -> i32 {
    let (Some(missing), Some(emit)) = (missing, emit) else {
        return 0;
    };
    if handle.is_null() {
        return 0;
    }
    // SAFETY: caller owns the handle for the duration of both callbacks.
    let rows = &unsafe { &*handle }.rows;
    let mut needs_foundation_order = false;
    let mut selected = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if !row.indexed
            || rows[row.first].detailed
            || (has_cutoff && !row.created.is_some_and(|t| t > cutoff))
            || row.updated.is_some_and(|t| t > through)
        {
            continue;
        }
        if missing(context, index) {
            selected.push(index);
            needs_foundation_order |= row.updated.is_some_and(|t| t.is_nan() || t <= distant_past);
        }
    }
    if !needs_foundation_order {
        selected.sort_by(|&a, &b| {
            let a = &rows[a];
            let b = &rows[b];
            let date = match (a.updated, b.updated) {
                (Some(a), Some(b)) => b.partial_cmp(&a).unwrap_or(Ordering::Equal),
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                _ => Ordering::Equal,
            };
            date.then_with(|| a.digest.cmp(&b.digest))
        });
    }
    for i in selected {
        emit(
            context,
            i,
            DigestText {
                ascii: rows[i].digest,
                valid: 1,
            },
        );
    }
    if needs_foundation_order { 2 } else { 1 }
}
