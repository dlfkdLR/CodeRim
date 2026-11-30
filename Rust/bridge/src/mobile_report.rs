//! Decide whether two desktop reports would produce different sorted Foundation JSON.
use core::slice;

#[repr(C)]
pub struct ReportNumberPair {
    before: u64,
    after: u64,
}

const ABSENT: u64 = u64::MAX;
const MAX_NUMBERS: usize = 100 * 5 + 64;

/// The producer sends at most 100 providers with two quota windows, and 64 sessions.
/// An absent optional value uses ABSENT. A nonfinite value uses positive infinity.
///
/// # Safety
/// For a nonempty batch, `pairs` points to `count` initialized, aligned pairs for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_mobile_report_changed(
    pairs: *const ReportNumberPair,
    count: usize,
    same_fields: bool,
) -> u8 {
    if count > MAX_NUMBERS || (count != 0 && pairs.is_null()) {
        return 2;
    }
    let numbers = if count == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(pairs, count) }
    };
    let mut equal = same_fields;
    let mut before_valid = true;
    let mut after_valid = true;
    for &ReportNumberPair { before, after } in numbers {
        before_valid &= before == ABSENT || f64::from_bits(before).is_finite();
        after_valid &= after == ABSENT || f64::from_bits(after).is_finite();
        // JSONEncoder distinguishes +0 from -0. Every finite value round-trips.
        equal &= before == after;
    }
    // The released comparison uses two optional encodings. Two failed encodings are equal.
    u8::from(before_valid != after_valid || (before_valid && !equal))
}
