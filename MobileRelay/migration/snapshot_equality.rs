//! Compare the numeric fields of a desktop report in batches. The Worker keeps
//! V8 strings and object property order on the host. Reports use NaN for null.
const PAIRS: usize = 64;
static mut VALUES: [[f64; 2]; PAIRS] = [[0.0; 2]; PAIRS];

#[unsafe(no_mangle)]
pub extern "C" fn report_equality_buffer() -> *mut f64 {
    (&raw mut VALUES).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn report_equal_numbers(count: u32) -> bool {
    if count as usize > PAIRS {
        return false;
    }
    // The synchronous Worker fills these pairs, then calls here. This module
    // has no imports or shared memory and cannot re-enter the host.
    let values = unsafe {
        core::slice::from_raw_parts((&raw const VALUES).cast::<[f64; 2]>(), count as usize)
    };
    values
        .iter()
        .all(|[before, after]| before == after || (before.is_nan() && after.is_nan()))
}
