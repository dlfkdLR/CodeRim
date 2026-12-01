//! Accumulate validated Windows provider-account history in its original row order.
#[repr(C)]
pub struct Row {
    amounts: [f64; 2],
    counters: [i64; 4],
}

#[repr(C)]
#[derive(Default)]
struct Money {
    total: f64,
    known: i64,
}

#[repr(C)]
#[derive(Default)]
struct Count {
    total: i64,
    known: i64,
}

#[repr(C)]
#[derive(Default)]
pub struct Totals {
    amounts: [Money; 2],
    counters: [Count; 4],
    has_estimates: i64,
}

/// # Safety
/// The caller exclusively owns a zero-initialized accumulator, reused for at most
/// 10,000 validated rows, and provides `length` contiguous read-only rows that do
/// not alias it. Neither pointer is retained.
/// The host has validated finite money values and nonnegative counts. It uses NaN
/// for absent money values and -1 for absent counts.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_add_cost_activity(
    totals: *mut Totals,
    rows: *const Row,
    length: usize,
) {
    if totals.is_null() || rows.is_null() || length > 64 {
        return;
    }
    // SAFETY: the host passes one initialized stack batch and its separate accumulator.
    let (out, batch) = unsafe { (&mut *totals, core::slice::from_raw_parts(rows, length)) };
    for row in batch {
        if row.amounts[1] > 0.0 {
            out.has_estimates = 1;
        }
        for (sum, value) in out.amounts.iter_mut().zip(row.amounts) {
            if !value.is_nan() {
                sum.total += value;
                sum.known += 1;
            }
        }
        for (sum, value) in out.counters.iter_mut().zip(row.counters) {
            if value >= 0 {
                sum.known += 1;
                // A nonnegative total cannot become representable after overflowing.
                // The caller reports overflow in the original window presentation order.
                if sum.total >= 0 {
                    sum.total = sum.total.checked_add(value).unwrap_or(-1);
                }
            }
        }
    }
}

#[path = "../../windows_calendar.rs"]
pub(super) mod calendar;

/// # Safety
/// `dates` must point to `length` contiguous, initialized ten-unit UTF-16 dates
/// and remain readable until return. The bridge retains no reference to them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_canonical_cost_dates(
    dates: *const [u16; 10],
    length: usize,
) -> i32 {
    if dates.is_null() || length > 64 {
        return 0;
    }
    // SAFETY: the caller supplies a stack batch of length × 10 UTF-16 units.
    let dates = unsafe { core::slice::from_raw_parts(dates, length) };
    i32::from(
        dates
            .iter()
            .all(|date| calendar::days_since_origin(date).is_some()),
    )
}
