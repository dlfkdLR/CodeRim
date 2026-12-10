// Swift JSONEncoder uses fixed notation through 2^53 and scientific notation
// below 1e-4. Darwin's to_chars supplies shortest round-to-even digits in either mode.
unsafe extern "C" {
    fn cr_status_number(out: *mut u8, capacity: usize, value: f64, scientific: bool) -> usize;
}

pub fn encode(value: f64, out: &mut [u8]) -> Option<&[u8]> {
    let scientific = value != 0.0 && !(0.0001..=9_007_199_254_740_992.0).contains(&value.abs());
    // to_chars writes at most the supplied capacity and does not add a terminator.
    let count = unsafe { cr_status_number(out.as_mut_ptr(), out.len(), value, scientific) };
    if count == 0 { None } else { out.get(..count) }
}
