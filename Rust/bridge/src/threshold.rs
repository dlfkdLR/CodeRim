//! The desktop quota notifier's per-provider, per-account crossing state.
//! Hosts retain account and window identity, mute lookup and delivery.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Memory {
    reset: f64,
    level: u8,
    has_reset: bool,
}

#[repr(C)]
pub struct Transition {
    memory: Memory,
    used_percent: u16,
    alerts: u8,
}

const FIRST: u8 = 80;
const FINAL: u8 = 100;
const NEW_PERIOD_SECONDS: i64 = 30 * 60;

#[repr(C)]
pub struct Crossings {
    level: u8,
    alerts: u8,
}

fn crossings(previous: u8, percent: f64, new_period: bool) -> Crossings {
    if !percent.is_finite() {
        return Crossings {
            level: previous,
            alerts: 0,
        };
    }
    let level = if percent >= f64::from(FINAL) {
        FINAL
    } else if percent >= f64::from(FIRST) {
        FIRST
    } else {
        0
    };
    let last = if new_period { 0 } else { previous };
    let alerts =
        u8::from(last < FIRST && level >= FIRST) | (u8::from(last < FINAL && level >= FINAL) << 1);
    Crossings { level, alerts }
}

/// Windows supplies percentages directly. Keep the reset shift in signed 100 ns ticks
/// so one tick past the boundary remains distinct even for distant calendar dates.
#[unsafe(no_mangle)]
pub extern "C" fn cr_threshold_windows(
    previous: u8,
    percent: f64,
    reset_shift_ticks: i64,
) -> Crossings {
    crossings(
        previous,
        percent,
        reset_shift_ticks > NEW_PERIOD_SECONDS * 10_000_000,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_threshold_observe(
    previous: Memory,
    fraction: f64,
    reset: f64,
    has_reset: bool,
    same_window: bool,
) -> Transition {
    if !fraction.is_finite() {
        return Transition {
            memory: previous,
            alerts: 0,
            used_percent: 0,
        };
    }
    // A finite fraction may overflow on multiplication. The original clamps before converting.
    let percent = (fraction * 100.0).clamp(0.0, 1_000.0);
    let rolled_over =
        has_reset && previous.has_reset && reset - previous.reset > NEW_PERIOD_SECONDS as f64;
    let Crossings { level, alerts } = crossings(previous.level, percent, rolled_over);
    Transition {
        memory: Memory {
            reset: if has_reset { reset } else { previous.reset },
            has_reset: has_reset || (same_window && previous.has_reset),
            level,
        },
        used_percent: if alerts != 0 {
            percent.round() as u16
        } else {
            0
        },
        alerts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_percentage_and_reset_thresholds_are_exact() {
        assert_eq!(std::mem::size_of::<Crossings>(), 2);
        assert_eq!(cr_threshold_windows(0, 80.0_f64.next_down(), 0).alerts, 0);
        assert_eq!(cr_threshold_windows(0, 80.0, 0).alerts, 1);
        assert_eq!(cr_threshold_windows(80, 100.0_f64.next_down(), 0).alerts, 0);
        assert_eq!(cr_threshold_windows(80, 100.0, 0).alerts, 2);
        assert_eq!(cr_threshold_windows(100, 100.0, 18_000_000_000).alerts, 0);
        assert_eq!(cr_threshold_windows(100, 100.0, 18_000_000_001).alerts, 3);
        assert_eq!(cr_threshold_windows(100, 100.0, i64::MIN).alerts, 0);
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let invalid = cr_threshold_windows(80, value, i64::MAX);
            assert_eq!((invalid.level, invalid.alerts), (80, 0));
        }
    }

    #[test]
    fn a_missing_current_reset_retains_only_the_same_windows_previous_date() {
        let first = cr_threshold_observe(Memory::default(), 1.0, 5000.0, true, false);
        assert_eq!(first.alerts, 3);
        let same = cr_threshold_observe(first.memory, 1.0, 0.0, false, true);
        assert!(same.memory.has_reset);
        assert_eq!(
            cr_threshold_observe(same.memory, 1.0, 6800.0, true, true).alerts,
            0
        );
        assert_eq!(
            cr_threshold_observe(same.memory, 1.0, 6800.01, true, false).alerts,
            3
        );
        let changed = cr_threshold_observe(first.memory, 1.0, 0.0, false, false);
        assert!(!changed.memory.has_reset);
        assert_eq!(
            cr_threshold_observe(changed.memory, 1.0, 6800.01, true, true).alerts,
            0
        );
    }

    #[test]
    fn invalid_fractions_preserve_the_remembered_reset_bits_and_level() {
        let prior = Memory {
            level: 80,
            reset: f64::from_bits(0x7ff8_0000_0000_0003),
            has_reset: true,
        };
        for fraction in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let transition = cr_threshold_observe(prior, fraction, 0.0, false, false);
            assert_eq!(transition.alerts, 0);
            assert_eq!(transition.memory.level, prior.level);
            assert_eq!(transition.memory.has_reset, prior.has_reset);
            assert_eq!(transition.memory.reset.to_bits(), prior.reset.to_bits());
        }
    }
}
