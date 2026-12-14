//! Project desktop provider limits and freshness for the Mac relay report.

#[repr(C)]
pub struct ReportWindow {
    reset: f64,
    used: f64,
    matches_headline: bool,
}

#[repr(C)]
pub struct ProviderReading {
    local_updated: f64,
    limits_updated: f64,
    limit_age: f64,
    today: i64,
    age_local: bool,
    has_local_date: bool,
    age_limits: bool,
    partial_limits: bool,
    has_limit_date: bool,
}

#[repr(C)]
pub struct ProviderProjection {
    first: usize,
    second: usize,
    first_remaining: f64,
    second_remaining: f64,
    today: i64,
    stale_local: bool,
    stale_limits: bool,
}

/// The first matching headline precedes the first differently named window.
/// Without a matching headline, keep the original first two. A reset in any
/// window can expire the entire reading, even when that window is not sent.
#[unsafe(no_mangle)]
pub extern "C" fn cr_mac_mobile_provider(
    reading: ProviderReading,
    now: f64,
    count: usize,
    context: *const core::ffi::c_void,
    window: extern "C" fn(*const core::ffi::c_void, usize) -> ReportWindow,
) -> ProviderProjection {
    use coderim_usage_core::freshness::{stale_limits, stale_timestamp};
    let local_date = reading.has_local_date.then_some(reading.local_updated);
    let limits_date = reading.has_limit_date.then_some(reading.limits_updated);
    let mut stale = reading.age_limits
        && stale_limits(
            reading.partial_limits,
            limits_date,
            reading.limit_age,
            now,
            false,
        );
    let empty = (usize::MAX, f64::NAN);
    let mut original = [empty; 2];
    let mut headline = None;
    let mut alternative = None;
    for index in 0..count {
        let row = window(context, index);
        let remaining = if (0.0..=100.0).contains(&row.used) {
            100.0 - row.used
        } else {
            f64::NAN
        };
        let choice = (index, remaining);
        if let Some(slot) = original.get_mut(index) {
            *slot = choice;
        }
        if row.matches_headline {
            headline.get_or_insert(choice);
        } else {
            alternative.get_or_insert(choice);
        }
        stale |= reading.age_limits && row.reset <= now;
        if headline.is_some() && alternative.is_some() && (!reading.age_limits || stale) {
            break;
        }
    }
    let [first, second] = headline.map_or(original, |h| [h, alternative.unwrap_or(empty)]);
    ProviderProjection {
        first: first.0,
        second: second.0,
        first_remaining: first.1,
        second_remaining: second.1,
        today: if (0..=9_007_199_254_740_991).contains(&reading.today) {
            reading.today
        } else {
            -1
        },
        stale_local: reading.age_local && stale_timestamp(local_date, now, 300.0),
        stale_limits: stale,
    }
}
