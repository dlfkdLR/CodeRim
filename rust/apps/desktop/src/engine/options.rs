//! Typed choices shared by the desktop engine and the AppKit controls.
//! Legacy cycle commands still work on Windows and older native test drivers.
use super::*;
use coderim_presentation::{Controls, Options, RingAccent, RingGradient, RingStyle};

const CADENCES: &[Cadence] = &[
    Cadence::Automatic,
    Cadence::Every30s,
    Cadence::Every1m,
    Cadence::Every2m,
    Cadence::Every5m,
    Cadence::Every15m,
    Cadence::Every30m,
    Cadence::Manual,
];
const ACCENTS: &[RingAccent] = &[
    RingAccent::System,
    RingAccent::Green,
    RingAccent::Blue,
    RingAccent::Purple,
    RingAccent::Pink,
    RingAccent::Orange,
];
const GRADIENTS: &[RingGradient] = &[
    RingGradient::Aurora,
    RingGradient::Ocean,
    RingGradient::Sunset,
    RingGradient::Spectrum,
];
const PLACEMENTS: &[Controls] = &[Controls::Automatic, Controls::Leading, Controls::Trailing];
const STYLES: &[RingStyle] = &[RingStyle::Usage, RingStyle::Fixed, RingStyle::Gradient];
const DAYS: &[WeekStart] = &[WeekStart::Monday, WeekStart::Sunday];

fn index<T: PartialEq>(items: &[T], value: T) -> usize {
    items.iter().position(|i| *i == value).unwrap_or(0)
}
impl App {
    pub(super) fn options(&self, key: &str) -> Option<Options> {
        let p = &self.prefs;
        let titles = |ko: &[&str], en: &[&str]| {
            (if p.ko { ko } else { en })
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
        };
        let (selection, labels) = match key {
            "language" => (p.ko as usize, vec!["English".into(), "한국어".into()]),
            "week" => (
                index(DAYS, p.week),
                titles(&["월요일", "일요일"], &["Monday", "Sunday"]),
            ),
            "history-interval" if self.paths.profile == Profile::Mac => (
                usize::from(!p.history_five_minutes),
                titles(&["5분", "15분"], &["5 min", "15 min"]),
            ),
            "cadence" => (
                index(CADENCES, p.cadence),
                titles(
                    &["자동", "30초", "1분", "2분", "5분", "15분", "30분", "수동"],
                    &[
                        "Automatic",
                        "30 seconds",
                        "1 min",
                        "2 min",
                        "5 min",
                        "15 min",
                        "30 min",
                        "Manual",
                    ],
                ),
            ),
            "placement" => (
                index(PLACEMENTS, p.controls),
                titles(
                    &["자동", "위·왼쪽", "아래·오른쪽"],
                    &["Automatic", "Top or left", "Bottom or right"],
                ),
            ),
            "style" => (
                index(STYLES, p.style),
                titles(
                    &["사용량", "단색", "그라데이션"],
                    &["Usage", "Fixed", "Gradient"],
                ),
            ),
            "palette" => (
                index(GRADIENTS, p.gradient),
                GRADIENTS.iter().map(|v| v.title(p.ko).to_owned()).collect(),
            ),
            "accent" => (
                index(ACCENTS, p.accent),
                ACCENTS.iter().map(|v| v.title(p.ko).to_owned()).collect(),
            ),
            "resets" => (
                if p.automatic_resets {
                    0
                } else if p.relative_resets {
                    1
                } else {
                    2
                },
                titles(
                    &["자동", "남은 시간", "날짜와 시각"],
                    &["Automatic", "Time remaining", "Date and time"],
                ),
            ),
            "finished-chime" | "waiting-chime" if !p.privacy => {
                let name = if key == "finished-chime" {
                    &p.finished_chime
                } else {
                    &p.waiting_chime
                };
                let mut names = self.chimes.clone();
                if !names.contains(name) {
                    names.insert(0, name.clone());
                }
                (index(&names, name.clone()), names)
            }
            _ => return None,
        };
        Some(Options {
            selection,
            labels,
            segmented: matches!(key, "week" | "style" | "language"),
        })
    }

    pub(super) fn choose_option(&mut self, choice: &str) -> Result<()> {
        let Some((key, i)) = choice.split_once('/') else {
            return Ok(());
        };
        let Some(options) = self.options(key) else {
            return Ok(());
        };
        let Some(i) = i
            .parse::<usize>()
            .ok()
            .filter(|v| *v < options.labels.len())
        else {
            return Ok(());
        };
        let mut p = self.prefs.clone();
        match key {
            "language" => p.ko = i == 1,
            "week" => p.week = DAYS[i],
            "cadence" => p.cadence = CADENCES[i],
            "history-interval"
                if self.selected.as_deref() == Some("codex")
                    && self
                        .services
                        .get("codex")
                        .is_some_and(|s| s.account_consent) =>
            {
                p.history_five_minutes = i == 0
            }
            "placement" => p.controls = PLACEMENTS[i],
            "style" => p.style = STYLES[i],
            "accent" => p.accent = ACCENTS[i],
            "palette" => p.gradient = GRADIENTS[i],
            "resets" => {
                p.automatic_resets = i == 0;
                p.relative_resets = i == 1;
            }
            "finished-chime" | "waiting-chime"
                if self.paths.profile == Profile::Mac && !p.privacy =>
            {
                let name = options.labels[i].clone();
                if !self.chimes.contains(&name) {
                    return Ok(());
                }
                if key == "finished-chime" {
                    p.finished_chime = name.clone();
                } else {
                    p.waiting_chime = name.clone();
                }
                self.request(Effect::PreviewChime(name), Response::Native);
            }
            _ => return Ok(()),
        }
        if p != self.prefs {
            let old_delay = self.history_delay();
            self.apply_preferences(p)?;
            if key == "history-interval"
                && let Some(at) = self.profile_retry
            {
                let next =
                    at.checked_sub(old_delay).unwrap_or_else(Instant::now) + self.history_delay();
                self.profile_retry = Some(self.history_limited_until.map_or(next, |t| t.max(next)));
            }
            if key == "cadence" {
                self.schedule();
                self.configure_watches();
            }
            if key == "week" {
                self.reproject();
            }
        }
        Ok(())
    }
}
