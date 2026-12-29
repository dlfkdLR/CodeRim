//! The activity indicator is independent of the outer quota ring. The short
//! arc and full circle must remain distinguishable without motion or color.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum RingActivity {
    #[default]
    Idle,
    Working,
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActivityArc {
    /// Clockwise degrees from twelve o'clock.
    pub start: f64,
    pub sweep: f64,
    pub opacity: f64,
    pub color: [u8; 3],
}

impl RingActivity {
    pub fn label(self, ko: bool) -> Option<&'static str> {
        match (self, ko) {
            (Self::Working, true) => Some("작업 중"),
            (Self::Working, false) => Some("Working"),
            (Self::Waiting, true) => Some("입력 대기"),
            (Self::Waiting, false) => Some("Needs input"),
            (Self::Idle, _) => None,
        }
    }

    /// None requests a static, full-contrast frame. A monotonic time base
    /// keeps the animation independent of activity scans and quota refreshes.
    pub fn arc(self, elapsed: Option<f64>) -> Option<ActivityArc> {
        let seconds = elapsed.filter(|t| t.is_finite() && *t >= 0.).unwrap_or(0.);
        match self {
            Self::Idle => None,
            Self::Working => Some(ActivityArc {
                start: (seconds % 1.1) * 360. / 1.1,
                sweep: 90.,
                opacity: 1.,
                color: [255, 255, 255],
            }),
            Self::Waiting => Some(ActivityArc {
                start: 0.,
                sweep: 360.,
                opacity: 0.65 + 0.35 * (std::f64::consts::TAU * (seconds % 1.8) / 1.8).cos(),
                color: [255, 190, 50],
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn priority_labels_motion_and_static_shape_are_stable() {
        use RingActivity::*;
        assert_eq!(
            [Working, Waiting, Idle, Working].into_iter().max(),
            Some(Waiting)
        );
        assert_eq!(Idle.arc(Some(20.)), None);
        assert_eq!(Idle.label(false), None);
        assert_eq!(Working.label(true), Some("작업 중"));
        assert_eq!(Waiting.label(false), Some("Needs input"));
        for mode in [Working, Waiting] {
            let start = mode.arc(None).unwrap();
            assert_eq!(mode.arc(Some(f64::NAN)), Some(start));
            assert_eq!(mode.arc(Some(0.)), Some(start));
            assert_eq!(start.opacity, 1.);
        }
        let moving = Working.arc(Some(0.55)).unwrap();
        assert!((moving.start - 180.).abs() < 0.001);
        assert_eq!(moving.sweep, 90.);
        let dim = Waiting.arc(Some(0.9)).unwrap();
        assert!((dim.opacity - 0.3).abs() < 0.001);
        assert_eq!(dim.sweep, 360.);
    }
}
