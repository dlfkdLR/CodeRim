//! One official Codex limit group in primary/secondary order. Hosts retain
//! group identity, localized display and dates. NaN means absent. A zero
//! duration on return marks an omitted slot.
use std::slice;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Slot {
    pub duration: i64,
    pub used: f64,
    pub remaining: f64,
    pub reset: f64,
}

#[derive(Clone, Copy)]
pub(crate) enum Desktop {
    #[cfg(any(target_os = "macos", test))]
    Mac,
    Windows,
}

impl Desktop {
    fn same_reset(self, a: f64, b: f64) -> bool {
        match self {
            // The published Mac key uses -1 for missing and distinguishes signed zero.
            #[cfg(any(target_os = "macos", test))]
            Self::Mac => {
                let bits = |t: f64| (if t.is_finite() { t } else { -1.0 }).to_bits();
                bits(a) == bits(b)
            }
            // Nullable Double treats both zeros alike and keeps -1 distinct from missing.
            Self::Windows => a == b || (!a.is_finite() && !b.is_finite()),
        }
    }

    pub(crate) fn normalize(self, pair: &mut [Slot; 2]) {
        for s in pair.iter_mut() {
            if !s.used.is_finite() {
                s.used = 100.0 - s.remaining;
            }
            if s.duration <= 0
                || (matches!(self, Self::Windows) && s.duration > i32::MAX as i64)
                || !s.used.is_finite()
            {
                s.duration = 0;
            } else {
                s.used = s.used.clamp(0.0, 100.0);
            }
        }
        let [first, second] = pair;
        if first.duration == second.duration && self.same_reset(first.reset, second.reset) {
            second.duration = 0;
        }
    }
}

/// # Safety
/// The caller exclusively borrows a pinned, aligned array of count initialized
/// primary/secondary pairs for this call. No pointer survives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_codex_quota_windows_v1(groups: *mut [Slot; 2], count: usize) -> u8 {
    if count == 0 {
        return 1;
    }
    if groups.is_null() || count > isize::MAX as usize / size_of::<[Slot; 2]>() {
        return 0;
    }
    // SAFETY: the host supplies an exclusive slice of complete pairs.
    for pair in unsafe { slice::from_raw_parts_mut(groups, count) } {
        Desktop::Windows.normalize(pair);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(reset: f64) -> Slot {
        Slot {
            duration: 300,
            used: 12.5,
            remaining: 50.0,
            reset,
        }
    }

    #[test]
    fn published_reset_identities_are_distinct() {
        for (a, b, mac, windows) in [
            (f64::NAN, -1.0, 0, 300),
            (0.0, -0.0, 300, 0),
            (f64::NAN, f64::NAN, 0, 0),
            (1.0, 1.0_f64.next_up(), 300, 300),
        ] {
            for (host, expected) in [(Desktop::Mac, mac), (Desktop::Windows, windows)] {
                let mut pair = [slot(a), slot(b)];
                host.normalize(&mut pair);
                assert_eq!(pair[1].duration, expected);
                assert_eq!(pair[0].used, 12.5);
            }
        }
    }

    #[test]
    fn rejected_primary_does_not_hide_secondary_or_affect_other_groups() {
        let mut groups = [[slot(3.0); 2]; 3];
        groups[0][0].used = f64::NAN;
        groups[0][0].remaining = f64::NAN;
        groups[0][1].used = f64::NAN;
        groups[0][1].remaining = 22.5;
        groups[1][0].duration = i32::MAX as i64 + 1;
        groups[1][1].used = -0.0;
        groups[2][0].used = 101.0;
        let mut mac = groups[1];
        Desktop::Mac.normalize(&mut mac);
        assert_eq!(mac[0].duration, i32::MAX as i64 + 1);
        // SAFETY: only this test owns the three initialized pairs.
        let ok = unsafe { cr_codex_quota_windows_v1(groups.as_mut_ptr(), groups.len()) };
        assert_eq!(ok, 1);
        assert_eq!(
            groups.map(|g| g.map(|s| s.duration)),
            [[0, 300], [0, 300], [300, 0]]
        );
        assert_eq!(groups[0][1].used, 77.5);
        assert_eq!(groups[1][1].used.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(groups[2][0].used, 100.0);
    }
}
