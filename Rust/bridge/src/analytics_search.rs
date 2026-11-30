//! Search the usage window's sessions and indexed chats in their input order.
//! Foundation supplies the same localized matcher and formatted dates as the UI.
use objc2::rc::Retained;
use objc2_foundation::NSString;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap},
    ffi::c_void,
};

#[derive(Clone, Copy)]
struct Instant(f64);
impl PartialEq for Instant {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Instant {}
impl PartialOrd for Instant {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Instant {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

// Date text is cheap to recreate. A long history of unique instants must not pin
// a Foundation string for every session between keystrokes.
const MAX_CACHED_ISO_LABELS: usize = 1024;

struct IsoLabel {
    label: Retained<NSString>,
    matched: bool,
    generation: u64,
}

#[derive(Default)]
pub struct Search {
    // An ISO 8601 label uses UTC and Gregorian dates regardless of the current locale.
    iso: HashMap<u64, IsoLabel>,
    // Localized day labels and all boolean answers expire with the query.
    days: BTreeMap<Instant, (f64, bool)>,
    generation: u64,
    visible: Vec<usize>,
    limit: usize,
    total: usize,
}
#[repr(C)]
pub struct ResultRows {
    indices: *const usize,
    visible: usize,
    total: usize,
}
type Format = unsafe extern "C" fn(*const c_void, f64, u8, *mut f64, *mut f64) -> *mut NSString;

#[unsafe(no_mangle)]
pub extern "C" fn cr_analytics_search_new() -> *mut Search {
    Box::into_raw(Box::default())
}

/// # Safety
/// The handle is null or exclusively owned by the caller, with no outstanding result borrows.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_analytics_search_free(handle: *mut Search) {
    if !handle.is_null() {
        drop(unsafe { Box::from_raw(handle) });
    }
}

/// # Safety
/// The handle is live and exclusively borrowed for a synchronous UI search.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_analytics_search_begin(handle: *mut Search, limit: usize) {
    if let Some(s) = unsafe { handle.as_mut() } {
        s.generation = s.generation.wrapping_add(1);
        if s.generation == 0 {
            s.iso.clear();
        }
        s.days.clear();
        s.visible.clear();
        s.total = 0;
        s.limit = limit;
    }
}

impl Search {
    fn dates_match(
        &mut self,
        date: f64,
        query: &NSString,
        ctx: *const c_void,
        format: Format,
    ) -> bool {
        let key = date.to_bits();
        // An exact timestamp which did not match the localized day has its ISO answer already.
        if let Some(entry) = self.iso.get(&key)
            && entry.generation == self.generation
        {
            return entry.matched;
        }
        let day = self
            .days
            .range(..=Instant(date))
            .next_back()
            .and_then(|(_, &(end, matched))| (date < end).then_some(matched));
        let matches_day = day.unwrap_or_else(|| {
            let mut start = f64::NAN;
            let mut end = f64::NAN;
            // SAFETY: the synchronous formatter returns one owning reference to an immutable NSString.
            let label = unsafe { Retained::from_raw(format(ctx, date, 0, &mut start, &mut end)) };
            let matches = label.is_some_and(|s| s.localizedStandardContainsString(query));
            if start <= date && date < end {
                self.days.insert(Instant(start), (end, matches));
            }
            matches
        });
        if matches_day {
            return true;
        }
        let can_store = self.iso.len() < MAX_CACHED_ISO_LABELS;
        let entry = match self.iso.entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let mut unused = f64::NAN;
                let mut other = f64::NAN;
                // SAFETY: the callback contract transfers the newly formatted ISO label.
                let Some(label) =
                    (unsafe { Retained::from_raw(format(ctx, date, 1, &mut unused, &mut other)) })
                else {
                    return false;
                };
                if !can_store {
                    return label.localizedStandardContainsString(query);
                }
                e.insert(IsoLabel {
                    label,
                    matched: false,
                    generation: self.generation,
                })
            }
        };
        entry.matched = entry.label.localizedStandardContainsString(query);
        entry.generation = self.generation;
        entry.matched
    }
}

/// # Safety
/// The nonnull strings and formatter context remain live until this call returns. A positive
/// formatter result transfers a +1 NSString. The callback must not re-enter the search handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_analytics_search_row(
    handle: *mut Search,
    ordinal: usize,
    title: *const NSString,
    id: *const NSString,
    query: *const NSString,
    has_date: bool,
    date: f64,
    ctx: *const c_void,
    format: Option<Format>,
) {
    let (Some(s), Some(title), Some(id), Some(query), Some(format)) = (
        unsafe { handle.as_mut() },
        unsafe { title.as_ref() },
        unsafe { id.as_ref() },
        unsafe { query.as_ref() },
        format,
    ) else {
        return;
    };
    if title.localizedStandardContainsString(query)
        || id.localizedStandardContainsString(query)
        || (has_date && s.dates_match(date, query, ctx, format))
    {
        s.total += 1;
        if s.visible.len() < s.limit {
            s.visible.push(ordinal);
        }
    }
}

/// # Safety
/// Returned ordinals borrow the live handle until its next call or destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_analytics_search_finish(handle: *mut Search) -> ResultRows {
    let Some(s) = (unsafe { handle.as_mut() }) else {
        return ResultRows {
            indices: std::ptr::null(),
            visible: 0,
            total: 0,
        };
    };
    s.iso.retain(|_, entry| entry.generation == s.generation);
    if s.iso.capacity() > s.iso.len().saturating_mul(4).saturating_add(128) {
        s.iso.shrink_to_fit();
    }
    if s.visible.capacity() > s.visible.len().saturating_mul(4).saturating_add(128) {
        s.visible.shrink_to_fit();
    }
    s.days.clear();
    ResultRows {
        indices: s.visible.as_ptr(),
        visible: s.visible.len(),
        total: s.total,
    }
}
