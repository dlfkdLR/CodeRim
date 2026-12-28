//! Policy on *measurements*. A clock tick, snapshot load, or render cannot
//! generate a threshold or a recovery notification.
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Pace {
    pub elapsed: f64,
    pub difference: f64,
}

/// Percent of the period elapsed and percentage points ahead (+) or behind (−).
pub fn pace(used: f64, duration_minutes: i64, resets_ms: Option<i64>, now_ms: i64) -> Option<Pace> {
    let duration = duration_minutes.checked_mul(60_000)?;
    let remaining = resets_ms?.checked_sub(now_ms)?;
    if !used.is_finite() || used < 0.0 || !(1..=duration).contains(&remaining) {
        return None;
    }
    let elapsed = 100.0 * (duration - remaining) as f64 / duration as f64;
    Some(Pace {
        elapsed,
        difference: used - elapsed,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alert {
    Threshold(u8),
    Recovered,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measurement {
    pub measured_ms: i64,
    pub resets_ms: Option<i64>,
    pub used: f64,
}

/// One record per provider, opaque account ID and logical limit. The logical
/// ID must not change when the service embeds a new reset date in its label.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Crossing {
    level: u8,
    measured_ms: Option<i64>,
    reset_ms: Option<i64>,
    recovery: bool,
}

impl Crossing {
    /// An old 100% sample must not make a rejected or stale row actionable.
    pub fn can_arm_at(&self, measured_ms: i64) -> bool {
        self.level == 100 && self.measured_ms == Some(measured_ms)
    }

    pub fn arm_recovery(&mut self) -> bool {
        self.recovery = self.level == 100;
        self.recovery
    }
    pub fn cancel_recovery(&mut self) {
        self.recovery = false;
    }
    pub fn armed(&self) -> bool {
        self.recovery
    }
    pub fn observe(&mut self, m: Measurement, thresholds: bool) -> Option<Alert> {
        if !m.used.is_finite()
            || m.used < 0.0
            || self.measured_ms.is_some_and(|last| last >= m.measured_ms)
            || m.resets_ms.is_some_and(|t| t <= m.measured_ms)
        {
            return None;
        }
        let level = if m.used >= 100.0 {
            100
        } else if m.used >= 80.0 {
            80
        } else {
            0
        };
        let changed = m
            .resets_ms
            .zip(self.reset_ms)
            .is_some_and(|(new, old)| new.saturating_sub(old) > 30 * 60 * 1000);
        let previous = if changed { 0 } else { self.level };
        self.level = level;
        self.measured_ms = Some(m.measured_ms);
        self.reset_ms = m.resets_ms.or(self.reset_ms);
        if self.recovery && level < 100 {
            self.recovery = false;
            return Some(Alert::Recovered);
        }
        (thresholds && level > previous).then_some(Alert::Threshold(level))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cadence {
    #[default]
    Automatic,
    Every30s,
    Every1m,
    Every2m,
    Every5m,
    Every15m,
    Every30m,
    Manual,
}

impl Cadence {
    pub fn next(self) -> Self {
        match self {
            Self::Automatic => Self::Every30s,
            Self::Every30s => Self::Every1m,
            Self::Every1m => Self::Every2m,
            Self::Every2m => Self::Every5m,
            Self::Every5m => Self::Every15m,
            Self::Every15m => Self::Every30m,
            Self::Every30m => Self::Manual,
            Self::Manual => Self::Automatic,
        }
    }
    pub fn seconds(self) -> Option<u32> {
        Some(match self {
            Self::Manual => return None,
            Self::Automatic | Self::Every1m => 60,
            Self::Every30s => 30,
            Self::Every2m => 120,
            Self::Every5m => 300,
            Self::Every15m => 900,
            Self::Every30m => 1800,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Consumers {
    pub visible: bool,
    pub thresholds: bool,
    pub completion: bool,
    pub mobile: bool,
    pub activity_view: bool,
}
impl Consumers {
    /// Older hidden installations did not deliver alerts.
    pub fn from_legacy(visible: bool, enabled: bool) -> Self {
        Self {
            visible,
            thresholds: visible && enabled,
            completion: visible && enabled,
            ..Self::default()
        }
    }
    pub fn watch_activity(self) -> bool {
        self.visible || self.completion || self.mobile || self.activity_view
    }
    pub fn expand_on_completion(self) -> bool {
        self.visible && self.completion
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Alert::*;

    fn measurement(i: i64, used: f64) -> Measurement {
        Measurement {
            measured_ms: i,
            used,
            resets_ms: Some(20_000_000 + i * 1000),
        }
    }

    #[test]
    fn threshold_only_highest_on_each_crossing_even_when_hidden() {
        let prefs = Consumers {
            thresholds: true,
            ..Consumers::default()
        };
        assert!(!prefs.watch_activity());
        for (steps, want) in [
            (vec![79., 81.], vec![Threshold(80)]),
            (vec![79., 100.], vec![Threshold(100)]),
            (vec![79., 85., 100.], vec![Threshold(80), Threshold(100)]),
            (
                vec![79., 85., 85., 99., 100., 102., 100., 12., 85.],
                vec![Threshold(80), Threshold(100), Threshold(80)],
            ),
        ] {
            let mut state = Crossing::default();
            let sent: Vec<_> = steps
                .iter()
                .enumerate()
                .filter_map(|(i, used)| {
                    state.observe(measurement(i as i64, *used), prefs.thresholds)
                })
                .collect();
            assert_eq!(sent, want);
        }
    }

    #[test]
    fn restart_jitter_older_readings_and_muting_do_not_repeat_alerts() {
        let mut state = Crossing::default();
        assert_eq!(
            state.observe(measurement(10, 81.), true),
            Some(Threshold(80))
        );
        let mut state: Crossing =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        for (i, used) in [(9, 1.), (10, 100.), (11, 81.), (12, f64::NAN)] {
            assert_eq!(state.observe(measurement(i, used), true), None);
        }
        assert_eq!(state.observe(measurement(13, 1e200), false), None);
        assert_eq!(state.observe(measurement(14, 100.), true), None);
        assert_eq!(
            state.observe(measurement(1900, 100.), true),
            Some(Threshold(100))
        );
    }

    #[test]
    fn recovery_needs_a_new_measurement_and_an_explicit_request() {
        let mut state = Crossing::default();
        assert!(!state.arm_recovery());
        state.observe(measurement(4, 100.), false);
        assert!(!state.can_arm_at(3));
        assert!(state.can_arm_at(4));
        assert!(!state.can_arm_at(5));
        assert!(state.arm_recovery());
        assert_eq!(state.observe(measurement(4, 0.), false), None);
        assert_eq!(
            state.observe(
                Measurement {
                    resets_ms: Some(3),
                    ..measurement(5, 10.)
                },
                false
            ),
            None
        );
        assert!(state.armed());
        assert_eq!(state.observe(measurement(6, 99.), false), Some(Recovered));
        assert!(!state.can_arm_at(6));
        assert_eq!(state.observe(measurement(7, 90.), false), None);
        state.observe(measurement(8, 100.), false);
        assert!(state.arm_recovery());
        state.cancel_recovery();
        assert_eq!(state.observe(measurement(9, 0.), true), None);
    }

    #[test]
    fn task_observation_and_network_refresh_are_independent() {
        assert_eq!(Consumers::from_legacy(false, true), Consumers::default());
        for mask in 0..32 {
            let consumers = Consumers {
                visible: mask & 1 != 0,
                thresholds: mask & 2 != 0,
                completion: mask & 4 != 0,
                mobile: mask & 8 != 0,
                activity_view: mask & 16 != 0,
            };
            assert_eq!(consumers.watch_activity(), mask & 29 != 0);
            assert_eq!(consumers.expand_on_completion(), mask & 5 == 5);
        }
        let mut mode = Cadence::Automatic;
        for interval in [
            Some(60),
            Some(30),
            Some(60),
            Some(120),
            Some(300),
            Some(900),
            Some(1800),
            None,
        ] {
            assert_eq!(mode.seconds(), interval);
            mode = mode.next();
        }
        assert_eq!(mode, Cadence::Automatic);
    }

    #[test]
    fn pace_never_extrapolates_unknown_periods() {
        assert_eq!(
            pace(60., 300, Some(180 * 60_000), 0),
            Some(Pace {
                elapsed: 40.,
                difference: 20.
            })
        );
        assert_eq!(pace(60., 0, Some(100), 0), None);
        assert_eq!(pace(60., 300, None, 0), None);
        assert_eq!(pace(60., 300, Some(100), 100), None);
        assert_eq!(pace(60., 300, Some(i64::MAX), 0), None);
    }
}
