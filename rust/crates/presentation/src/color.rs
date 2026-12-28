//! Shared 2.1.41 ring colours. These are display choices only. The % used
//! is independent of both the label mode and the user's alert settings.
use super::RingStyle;
use serde::{Deserialize, Serialize};

type Rgb = [u8; 3];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RingAccent {
    #[default]
    System,
    Green,
    Blue,
    Purple,
    Pink,
    Orange,
}

impl RingAccent {
    pub const fn rgb(self) -> Rgb {
        match self {
            Self::System | Self::Green => [0x00, 0xff, 0x88],
            Self::Blue => [0x3b, 0x9c, 0xff],
            Self::Purple => [0x9b, 0x7d, 0xff],
            Self::Pink => [0xff, 0x6e, 0xc7],
            Self::Orange => [0xff, 0x9f, 0x3f],
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Green,
            Self::Green => Self::Blue,
            Self::Blue => Self::Purple,
            Self::Purple => Self::Pink,
            Self::Pink => Self::Orange,
            Self::Orange => Self::System,
        }
    }

    pub fn title(self, ko: bool) -> &'static str {
        let (korean, english) = match self {
            Self::System => ("시스템", "System"),
            Self::Green => ("초록", "Green"),
            Self::Blue => ("파랑", "Blue"),
            Self::Purple => ("보라", "Purple"),
            Self::Pink => ("분홍", "Pink"),
            Self::Orange => ("주황", "Orange"),
        };
        if ko { korean } else { english }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RingGradient {
    #[default]
    Aurora,
    Ocean,
    Sunset,
    Spectrum,
}

impl RingGradient {
    pub fn next(self) -> Self {
        match self {
            Self::Aurora => Self::Ocean,
            Self::Ocean => Self::Sunset,
            Self::Sunset => Self::Spectrum,
            Self::Spectrum => Self::Aurora,
        }
    }

    pub fn title(self, ko: bool) -> &'static str {
        let (korean, english) = match self {
            Self::Aurora => ("오로라", "Aurora"),
            Self::Ocean => ("바다", "Ocean"),
            Self::Sunset => ("노을", "Sunset"),
            Self::Spectrum => ("스펙트럼", "Spectrum"),
        };
        if ko { korean } else { english }
    }

    /// The first stop is repeated so that a full ring has no seam.
    pub const fn stops(self) -> &'static [Rgb] {
        match self {
            Self::Aurora => &[
                [0x52, 0xe5, 0xc5],
                [0x61, 0xa8, 0xff],
                [0xba, 0x88, 0xff],
                [0x52, 0xe5, 0xc5],
            ],
            Self::Ocean => &[
                [0x54, 0xd9, 0xff],
                [0x4a, 0x8d, 0xff],
                [0x77, 0x7b, 0xff],
                [0x54, 0xd9, 0xff],
            ],
            Self::Sunset => &[
                [0xff, 0xca, 0x70],
                [0xff, 0x8c, 0x69],
                [0xf8, 0x79, 0xbd],
                [0xff, 0xca, 0x70],
            ],
            Self::Spectrum => &[
                [0xff, 0x7c, 0x99],
                [0xff, 0xd4, 0x6b],
                [0x77, 0xe3, 0xa4],
                [0x67, 0xc8, 0xff],
                [0xb3, 0x9a, 0xff],
                [0xff, 0x7c, 0x99],
            ],
        }
    }

    pub fn sample(self, rotation: f32) -> Rgb {
        let stops = self.stops();
        let position = rotation.rem_euclid(1.) * (stops.len() - 1) as f32;
        let index = (position as usize).min(stops.len() - 2);
        let weight = position - index as f32;
        std::array::from_fn(|c| {
            let from = f32::from(stops[index][c]);
            (from + (f32::from(stops[index + 1][c]) - from) * weight).round() as u8
        })
    }
}

impl RingStyle {
    pub fn color(self, used: Option<f64>, accent: Rgb) -> Rgb {
        match (self, used.filter(|p| p.is_finite())) {
            (Self::Usage, Some(p)) if p >= 70. => [0xff, 0x3f, 0x00],
            (Self::Usage, Some(p)) if p >= 50. => [0xf2, 0xff, 0x00],
            _ => accent,
        }
    }
}

/// Static examples use percentage consumed, independent of a selected
/// provider, the live label preference or the user's motion settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RingSample {
    pub percent: u8,
    pub color: Rgb,
    pub gradient: Option<RingGradient>,
}

impl super::DesktopState {
    pub fn ring_samples(&self) -> [RingSample; 3] {
        [25_u8, 60, 90].map(|percent| RingSample {
            percent,
            color: self
                .ring_style
                .color(Some(f64::from(percent)), self.accent.rgb()),
            gradient: (self.ring_style == RingStyle::Gradient).then_some(self.gradient),
        })
    }
    pub fn sample_title(&self) -> &'static str {
        if self.ko {
            "링 미리보기 · 사용률"
        } else {
            "Ring preview · Percent used"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn static_preview_works_before_provider_selection_and_in_screen_sharing_mode() {
        let mut state = crate::DesktopState {
            accent: RingAccent::Blue,
            remaining: true,
            privacy: true,
            ..Default::default()
        };
        assert!(state.rings.is_empty());
        let sample = state.ring_samples();
        assert_eq!(sample.map(|s| s.percent), [25, 60, 90]);
        assert_eq!(
            sample.map(|s| s.color),
            [[59, 156, 255], [242, 255, 0], [255, 63, 0]]
        );
        state.ring_style = RingStyle::Fixed;
        assert!(
            state
                .ring_samples()
                .iter()
                .all(|s| s.color == state.accent.rgb() && s.gradient.is_none())
        );
        state.ring_style = RingStyle::Gradient;
        state.gradient = RingGradient::Sunset;
        assert!(
            state
                .ring_samples()
                .iter()
                .all(|s| s.gradient == Some(RingGradient::Sunset))
        );
    }

    #[test]
    fn all_legacy_choices_are_reachable_and_gradient_stops_wrap() {
        let mut accent = RingAccent::default();
        let mut names = BTreeSet::new();
        for _ in 0..6 {
            assert!(names.insert(accent.title(true)));
            assert_eq!(
                RingStyle::Usage.color(Some(49.999), accent.rgb()),
                accent.rgb()
            );
            assert_eq!(
                RingStyle::Fixed.color(Some(100.), accent.rgb()),
                accent.rgb()
            );
            assert_eq!(
                RingStyle::Usage.color(Some(50.), accent.rgb()),
                [242, 255, 0]
            );
            assert_eq!(
                RingStyle::Usage.color(Some(70.), accent.rgb()),
                [255, 63, 0]
            );
            accent = accent.next();
        }
        assert_eq!(accent, RingAccent::System);
        let mut gradient = RingGradient::default();
        let mut palettes = BTreeSet::new();
        for _ in 0..4 {
            let colors = gradient.stops();
            assert!(palettes.insert(colors));
            assert_eq!(colors.first(), colors.last());
            for (i, &stop) in colors.iter().enumerate() {
                assert_eq!(gradient.sample(i as f32 / (colors.len() - 1) as f32), stop);
            }
            assert_eq!(gradient.sample(-0.25), gradient.sample(0.75));
            gradient = gradient.next();
        }
        assert_eq!(gradient, RingGradient::Aurora);
    }
}
