//! Admission for a frozen Windows usage file and its optional prefix re-read.
//! A first file may start after the scan deadline. Individual file limits still apply.
const OVERSIZED: i32 = -1;
const DEFER: i32 = -2;

#[unsafe(no_mangle)]
pub extern "C" fn cr_windows_scan_capacity(
    length: i64,
    file_limit: i64,
    bytes_read: i64,
    scan_limit: i64,
    remaining_events: i32,
    file_events: i32,
    deadline_reached: i32,
) -> i32 {
    if length > file_limit {
        return OVERSIZED;
    }
    if bytes_read > 0 && (bytes_read.wrapping_add(length) > scan_limit || deadline_reached != 0) {
        return DEFER;
    }
    remaining_events.clamp(0, file_events.max(0))
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_windows_scan_can_verify(
    prefix: i64,
    after: i64,
    bytes_read: i64,
    scan_limit: i64,
    same_creation: i32,
) -> i32 {
    i32::from(
        after >= prefix && same_creation != 0 && bytes_read.wrapping_add(prefix) <= scan_limit,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_limit_precedes_deferral_and_remaining_events() {
        assert_eq!(cr_windows_scan_capacity(11, 10, 9, 10, 0, 7, 1), OVERSIZED);
        assert_eq!(cr_windows_scan_capacity(10, 10, 1, 10, 0, 7, 0), DEFER);
        assert_eq!(cr_windows_scan_capacity(10, 10, 0, 10, 9, 7, 1), 7);
        assert_eq!(cr_windows_scan_capacity(0, 10, 1, 10, 1, 7, 1), DEFER);
        assert_eq!(cr_windows_scan_capacity(4, 10, 6, 10, 0, 7, 0), 0);
        assert_eq!(cr_windows_scan_capacity(4, 10, 6, 10, 2, 7, 0), 2);
    }

    #[test]
    fn prefix_may_use_exactly_the_remaining_budget() {
        assert_eq!(cr_windows_scan_can_verify(5, 5, 5, 10, 1), 1);
        assert_eq!(cr_windows_scan_can_verify(5, 6, 6, 10, 1), 0);
        assert_eq!(cr_windows_scan_can_verify(5, 4, 5, 10, 1), 0);
        assert_eq!(cr_windows_scan_can_verify(5, 6, 5, 10, 0), 0);
    }
}
