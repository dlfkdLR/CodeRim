//! Analytics range and bucket policy. Foundation supplies civil-time operations
//! for the caller's calendar and zone, including DST and non-Gregorian months.
use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub enum Operation {
    StartDay,
    StartMonth,
    StartYear,
    MonthCount,
    AddHour,
    AddDay,
    AddMonth,
    AddYear,
}
use Operation::*;
type Step = extern "C" fn(*mut c_void, Operation, f64, f64, *mut f64) -> bool;
type Emit = extern "C" fn(*mut c_void, f64, f64);

#[unsafe(no_mangle)]
pub extern "C" fn cr_analytics_calendar(
    range: u8,
    through: f64,
    oldest: f64,
    context: *mut c_void,
    step: Option<Step>,
    emit: Option<Emit>,
) -> f64 {
    let Some(step) = step else { return through };
    let date = |op, from, value| {
        let mut result = 0.0;
        step(context, op, from, value, &mut result).then_some(result)
    };
    let today = || date(StartDay, through, 0.0).unwrap_or(through);
    let long_span = |from| date(MonthCount, from, through).unwrap_or(0.0) > 120.0;
    let start = match range {
        0 => today(),
        1 | 2 => {
            let day = today();
            date(AddDay, day, if range == 1 { -6.0 } else { -29.0 }).unwrap_or(day)
        }
        3 => {
            let month = date(StartMonth, oldest, 0.0).unwrap_or_else(today);
            let op = if long_span(month) {
                StartYear
            } else {
                StartMonth
            };
            date(op, month, 0.0).unwrap_or_else(today)
        }
        _ => return through,
    };
    let Some(emit) = emit else { return start };
    let (op, fallback) = match range {
        0 => (AddHour, 3600.0),
        1 | 2 => (AddDay, 86400.0),
        _ if long_span(start) => (AddYear, 2678400.0),
        _ => (AddMonth, 2678400.0),
    };
    let limit = through + 0.000_001;
    let mut cursor = start;
    while cursor <= through {
        let next = date(op, cursor, 1.0).unwrap_or(cursor + fallback);
        // Foundation min keeps its first date on equal or unordered comparisons.
        emit(context, cursor, if limit < next { limit } else { next });
        if !(next > cursor && next <= through) {
            break;
        }
        cursor = next;
    }
    start
}
