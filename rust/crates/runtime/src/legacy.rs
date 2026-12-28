//! Allowlisted non-secret preferences from 2.1.41. Provider credentials,
//! autostart, hook registrations, user account references and mobile links
//! are deliberately outside the format. No legacy defaults are modified.
use crate::settings::Settings;
use coderim_contracts::{Error, provider, read_bounded};
use coderim_domain::{limits::Cadence, periods::WeekStart};
use coderim_presentation::{Edge, RingAccent, RingGradient, RingStyle, Size};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const BUNDLE: &str = "dev.codexmeter.CodexMeter.plist";
const LIMIT: usize = 2 * 1024 * 1024;

pub struct Choices {
    pub next: Settings,
    pub unsupported: Vec<String>,
    pub has_settings: bool,
    file: PathBuf,
    digest: Option<[u8; 32]>,
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Mac {
    notch_selected_providers: Option<String>,
    notch_provider_order: String,
    notch_muted_alert_providers: String,
    week_start: Option<i32>,
    show_edge_notch: Option<bool>,
    notch_visibility: String,
    notch_threshold_alerts: Option<bool>,
    notch_announce_session_end: Option<bool>,
    notch_session_end_sound: Option<bool>,
    notch_session_end_sound_name: String,
    notch_session_blocked_sound_name: String,
    notch_subagent_end_sound: bool,
    notch_show_unknown_sessions: bool,
    notch_edge: String,
    notch_size: String,
    notch_along_offset: Option<f64>,
    notch_controls_position: String,
    notch_ring_color_mode: String,
    notch_accent: String,
    notch_ring_gradient: String,
    notch_animate_gradient: bool,
    notch_percentage_mode: String,
    notch_reset_time_format: String,
    notch_show_usage_pace: bool,
    show_cached_input: Option<bool>,
    show_last_updated: Option<bool>,
    number_style: String,
    refresh_mode: String,
    analytics_enabled: Option<bool>,
    projects_enabled: Option<bool>,
    sessions_enabled: Option<bool>,
    agent_details_enabled: Option<bool>,
    attachment_metadata_enabled: Option<bool>,
    cost_estimates_enabled: Option<bool>,
    account_limits_enabled: Option<bool>,
    additional_limits_enabled: Option<bool>,
    reset_credits_enabled: Option<bool>,
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct Win {
    enabled_providers: Option<Vec<String>>,
    muted_alert_providers: Vec<String>,
    week_start: Option<i32>,
    visibility: i32,
    last_visible_notch_mode: i32,
    edge: i32,
    ring_color: i32,
    accent: String,
    gradient: String,
    scale: Option<f64>,
    offset: f64,
    display: Option<String>,
    show_remaining: bool,
    show_usage_pace: bool,
    reduce_motion: bool,
    animate_gradient: bool,
    reset_time: String,
    alerts_enabled: Option<bool>,
    peek_on_completion: Option<bool>,
    completion_sound: Option<bool>,
    subagent_sound: bool,
    show_unknown_sessions: bool,
    show_session_duration: bool,
    show_session_tokens: bool,
    automatic_refresh: Option<bool>,
    refresh_interval_seconds: Option<u32>,
    number_style: i32,
    show_cached_input: Option<bool>,
    show_last_updated: Option<bool>,
    analytics_enabled: Option<bool>,
    projects_enabled: Option<bool>,
    sessions_enabled: Option<bool>,
    agent_details_enabled: Option<bool>,
    attachment_metadata_enabled: Option<bool>,
    cost_estimates_enabled: Option<bool>,
    cost_estimates_revision: i32,
    additional_limits_enabled: Option<bool>,
    reset_credits_enabled: Option<bool>,
}
fn accent(value: &str) -> RingAccent {
    match value.to_ascii_lowercase().as_str() {
        "green" | "#00ff88" => RingAccent::Green,
        "blue" | "#3b9cff" => RingAccent::Blue,
        "purple" | "#9b7dff" => RingAccent::Purple,
        "pink" | "#ff6ec7" => RingAccent::Pink,
        "orange" | "#ff9f3f" => RingAccent::Orange,
        _ => RingAccent::System,
    }
}
fn gradient(value: &str) -> RingGradient {
    match value.to_ascii_lowercase().as_str() {
        "ocean" => RingGradient::Ocean,
        "sunset" => RingGradient::Sunset,
        "spectrum" => RingGradient::Spectrum,
        _ => RingGradient::Aurora,
    }
}
fn split(list: &str) -> Vec<String> {
    list.split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect()
}
fn cadence(seconds: u32, automatic: bool) -> Cadence {
    match seconds {
        30 => Cadence::Every30s,
        60 if automatic => Cadence::Automatic,
        60 => Cadence::Every1m,
        120 => Cadence::Every2m,
        300 => Cadence::Every5m,
        900 => Cadence::Every15m,
        1800 => Cadence::Every30m,
        _ => Cadence::Manual,
    }
}
impl Mac {
    fn apply(self, p: &mut Settings, fallback: Vec<String>) -> (Vec<String>, Vec<String>) {
        let selected = self
            .notch_selected_providers
            .as_deref()
            .map(split)
            .unwrap_or(fallback);
        let mut order = split(&self.notch_provider_order);
        order.retain(|x| selected.contains(x));
        for id in selected {
            if !order.contains(&id) {
                order.push(id);
            }
        }
        p.week = if self.week_start == Some(1) {
            WeekStart::Sunday
        } else {
            WeekStart::Monday
        };
        if self.account_limits_enabled == Some(false) && p.allows_limits("codex") {
            p.limits_disabled.push("codex".into());
        }
        p.visible = self.show_edge_notch.unwrap_or(true) && self.notch_visibility != "hidden";
        p.hover = self.notch_visibility != "alwaysShow";
        p.thresholds = p.visible && self.notch_threshold_alerts.unwrap_or(true);
        p.peek_on_completion = self.notch_announce_session_end.unwrap_or(true);
        p.play_sound = self.notch_session_end_sound.unwrap_or(true);
        p.completion = p.visible && (p.peek_on_completion || p.play_sound);
        // The old macOS app played a chime independently of its five-second
        // peek. Importing that choice must not opt in to new system banners.
        p.completion_banners = false;
        p.finished_chime =
            if coderim_presentation::valid_chime_name(&self.notch_session_end_sound_name) {
                self.notch_session_end_sound_name
            } else {
                "Glass".into()
            };
        p.waiting_chime =
            if coderim_presentation::valid_chime_name(&self.notch_session_blocked_sound_name) {
                self.notch_session_blocked_sound_name
            } else {
                "Funk".into()
            };
        p.child_sound = self.notch_subagent_end_sound;
        p.show_unknown = self.notch_show_unknown_sessions;
        p.edge = match self.notch_edge.as_str() {
            "left" => Edge::Left,
            "top" => Edge::Top,
            "bottom" => Edge::Bottom,
            _ => Edge::Right,
        };
        p.size = match self.notch_size.as_str() {
            "small" => Size::Small,
            "large" => Size::Large,
            _ => Size::Medium,
        };
        // AppKit stored this in points. Do not normalize against the display
        // of the importing process or permanently clamp for a smaller screen.
        p.macos_offset_points = self.notch_along_offset.filter(|v| v.is_finite());
        p.controls = match self.notch_controls_position.as_str() {
            "above" => coderim_presentation::Controls::Leading,
            "below" => coderim_presentation::Controls::Trailing,
            _ => coderim_presentation::Controls::Automatic,
        };
        p.style = match self.notch_ring_color_mode.as_str() {
            "fixed" => RingStyle::Fixed,
            "gradient" => RingStyle::Gradient,
            _ => RingStyle::Usage,
        };
        p.accent = accent(&self.notch_accent);
        p.gradient = gradient(&self.notch_ring_gradient);
        p.animate_gradient = self.notch_animate_gradient;
        p.remaining = self.notch_percentage_mode == "remaining";
        p.relative_resets = self.notch_reset_time_format == "remaining";
        p.automatic_resets = !p.relative_resets;
        p.folded_arcs = false;
        p.pace = self.notch_show_usage_pace;
        p.cached = self.show_cached_input.unwrap_or(true);
        p.show_time = self.show_last_updated.unwrap_or(true);
        p.compact = self.number_style != "detailed";
        p.cadence = match self.refresh_mode.as_str() {
            "automatic" | "" => Cadence::Automatic,
            v => cadence(v.parse().unwrap_or(0), false),
        };
        p.show_detail = self.analytics_enabled.unwrap_or(true);
        p.show_projects = self.projects_enabled.unwrap_or(true);
        p.show_sessions = self.sessions_enabled.unwrap_or(true);
        p.show_agents = self.agent_details_enabled.unwrap_or(true);
        p.show_images = self.attachment_metadata_enabled.unwrap_or(true);
        p.show_cost = self.cost_estimates_enabled.unwrap_or(true);
        p.show_extra = self.additional_limits_enabled.unwrap_or(true);
        p.show_credits = self.reset_credits_enabled.unwrap_or(true);
        (order, split(&self.notch_muted_alert_providers))
    }
}
impl Win {
    fn apply(self, p: &mut Settings) -> (Vec<String>, Vec<String>) {
        p.week = if self.week_start == Some(0) {
            WeekStart::Sunday
        } else {
            WeekStart::Monday
        };
        p.visible = matches!(self.visibility, 0 | 1);
        p.hover = if p.visible {
            self.visibility == 0
        } else {
            self.last_visible_notch_mode != 1
        };
        p.thresholds = p.visible && self.alerts_enabled.unwrap_or(true);
        p.play_sound = self.completion_sound.unwrap_or(true);
        p.peek_on_completion = self.peek_on_completion.unwrap_or(true);
        p.completion = p.visible && (p.peek_on_completion || p.play_sound);
        p.child_sound = self.subagent_sound;
        p.show_unknown = self.show_unknown_sessions;
        p.show_activity_tokens = self.show_session_tokens;
        p.show_duration = self.show_session_duration;
        p.edge = match self.edge {
            1 => Edge::Left,
            2 => Edge::Top,
            3 => Edge::Bottom,
            _ => Edge::Right,
        };
        p.size = match self.scale {
            Some(v) if v < 1. => Size::Small,
            Some(v) if v > 1. => Size::Large,
            _ => Size::Medium,
        };
        // Preserve WPF's device-independent offset until the host knows the
        // selected screen's work area, DPI and rail size. Never save raw names.
        p.windows_position = coderim_presentation::WindowsPosition {
            display: self
                .display
                .as_deref()
                .and_then(coderim_presentation::WindowsPosition::display_number),
            offset_dip: Some(self.offset),
        };
        p.style = match self.ring_color {
            1 => RingStyle::Fixed,
            2 => RingStyle::Gradient,
            _ => RingStyle::Usage,
        };
        p.accent = accent(&self.accent);
        p.gradient = gradient(&self.gradient);
        p.animate_gradient = self.animate_gradient;
        p.remaining = self.show_remaining;
        p.relative_resets = self.reset_time == "Remaining";
        p.automatic_resets = false;
        p.reduce_motion = self.reduce_motion;
        p.pace = self.show_usage_pace;
        p.cached = self.show_cached_input.unwrap_or(true);
        p.show_time = self.show_last_updated.unwrap_or(true);
        p.compact = self.number_style == 0;
        p.cadence = cadence(
            self.refresh_interval_seconds.unwrap_or(60),
            self.automatic_refresh.unwrap_or(true),
        );
        p.show_detail = self.analytics_enabled.unwrap_or(true);
        p.show_projects = self.projects_enabled.unwrap_or(true);
        p.show_sessions = self.sessions_enabled.unwrap_or(true);
        p.show_agents = self.agent_details_enabled.unwrap_or(true);
        p.show_images = self.attachment_metadata_enabled.unwrap_or(true);
        p.show_cost =
            self.cost_estimates_revision == 0 || self.cost_estimates_enabled.unwrap_or(true);
        p.show_extra = self.additional_limits_enabled.unwrap_or(true);
        p.show_credits = self.reset_credits_enabled.unwrap_or(true);
        (
            self.enabled_providers
                .unwrap_or_else(|| vec!["codex".into()]),
            self.muted_alert_providers,
        )
    }
}
fn read(file: &Path) -> Result<Option<Vec<u8>>, Error> {
    match read_bounded(file, LIMIT) {
        Err(Error::Missing) => Ok(None),
        Ok(data) => Ok(Some(data)),
        Err(e) => Err(e),
    }
}
fn digest(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}
impl Choices {
    pub fn load(
        dir: &Path,
        home: &Path,
        win: bool,
        base: &Settings,
        local: Vec<String>,
    ) -> Result<Self, Error> {
        // Resolve the production plist only if the user explicitly chose the
        // matching production history directory. Fixtures stay self-contained.
        let file = if win {
            dir.join("settings.json")
        } else if dir == home.join("Library/Application Support/CodexMeter") {
            home.join("Library/Preferences").join(BUNDLE)
        } else {
            dir.join(BUNDLE)
        };
        let data = read(&file)?;
        let mut next = base.clone();
        let (ids, muted) = match data.as_deref() {
            Some(data) if win => serde_json::from_slice::<Win>(data)
                .map_err(|_| Error::Invalid)?
                .apply(&mut next),
            Some(data) => plist::from_bytes::<Mac>(data)
                .map_err(|_| Error::Invalid)?
                .apply(&mut next, local),
            None => (local, vec![]),
        };
        let mut unsupported = Vec::new();
        for raw in ids {
            let id = match raw.as_str() {
                "antigravity" => "gemini",
                "opencode-go" => "opencode",
                _ => raw.as_str(),
            };
            if provider(id).is_none() {
                if id.len() > 64
                    || !id
                        .bytes()
                        .all(|v| v.is_ascii_alphanumeric() || v == b'-' || v == b'_')
                {
                    return Err(Error::Invalid);
                }
                unsupported.push(raw);
                continue;
            }
            next.connect(id)?;
            let m = next.monitor(id)?;
            m.muted = muted.iter().any(|x| x == id || x == &raw);
            m.paused = true;
            m.account_history = false;
            m.profile_binding = None;
        }
        Ok(Self {
            next,
            unsupported,
            has_settings: data.is_some(),
            file,
            digest: data.as_deref().map(digest),
        })
    }
    /// Bind the CLI confirmation to the reviewed source settings and the
    /// destination preferences, without leaking either into the report.
    pub fn confirmation(&self, source: &str, before: &Settings) -> Result<String, Error> {
        let mut hash = Sha256::new();
        hash.update(source.as_bytes());
        hash.update(
            serde_json::to_vec(&(self.digest, before, self.next.week))
                .map_err(|_| Error::Invalid)?,
        );
        Ok(format!("{:x}", hash.finalize()))
    }
    pub fn unchanged(&self) -> bool {
        read(&self.file).is_ok_and(|data| data.as_deref().map(digest) == self.digest)
    }
}

// The journal moves atomically with the histories. If the app exits after
// that rename, the next run installs exactly the reviewed settings. A later
// manual edit takes precedence over the stale handoff.
pub const JOURNAL: &str = "pending-settings.json";
pub fn handoff(before: &Settings, next: &Settings) -> Result<Vec<u8>, Error> {
    before.check()?;
    next.check()?;
    let original = serde_json::to_vec(before).map_err(|_| Error::Invalid)?;
    serde_json::to_vec(&(digest(&original), next)).map_err(|_| Error::Invalid)
}

/// A retained history has no external preferences file. Bind a CLI restore
/// to the same provider/account generations and calendar used for review.
pub fn restore_confirmation(
    source: &str,
    before: &Settings,
    week: WeekStart,
) -> Result<String, Error> {
    let mut hash = Sha256::new();
    hash.update(source.as_bytes());
    hash.update(serde_json::to_vec(&(before, week)).map_err(|_| Error::Invalid)?);
    Ok(format!("{:x}", hash.finalize()))
}

/// A switch owns its own journal outside both histories. Reapply settings
/// after a crash only if they are the reviewed version or already installed.
/// Reopening a history never grants consent for monitoring or phone sharing.
pub fn finish_switch(root: &Path, raw: &[u8]) -> Result<Settings, Error> {
    let (reviewed, next): ([u8; 32], Settings) =
        serde_json::from_slice(raw).map_err(|_| Error::Invalid)?;
    next.check()?;
    let actual = Settings::existing(root)?;
    if next.namespace != actual.namespace
        || next.mobile_paired
        || next.mobile_titles
        || next.completion
        || next.thresholds
        || next
            .monitors
            .values()
            .any(|m| !m.paused || m.account_history || m.profile_binding.is_some())
    {
        return Err(Error::Invalid);
    }
    if actual != next {
        if digest(&serde_json::to_vec(&actual).map_err(|_| Error::Invalid)?) != reviewed {
            return Err(Error::Invalid);
        }
        next.save_after(root, &actual)?;
    }
    Ok(next)
}

// Retain only the settings changed by this import. A subsequent edit wins.
// No credentials, profile references, phone identifiers or paths appear here.
pub const PREVIOUS: &str = "previous-settings.json";
const DISPLAY_FIELDS: &[&str] = &[
    "week",
    "visible",
    "hover",
    "thresholds",
    "completion",
    "peek_on_completion",
    "completion_banners",
    "finished_chime",
    "waiting_chime",
    "play_sound",
    "child_sound",
    "show_unknown",
    "show_activity_tokens",
    "show_duration",
    "edge",
    "size",
    "offset",
    "macos_offset_points",
    "controls",
    "windows_position",
    "style",
    "accent",
    "gradient",
    "animate_gradient",
    "remaining",
    "relative_resets",
    "automatic_resets",
    "folded_arcs",
    "reduce_motion",
    "pace",
    "cached",
    "show_time",
    "compact",
    "cadence",
    "show_detail",
    "show_projects",
    "show_sessions",
    "show_agents",
    "show_images",
    "show_cost",
    "show_extra",
    "show_credits",
];

#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Undo {
    changes: std::collections::BTreeMap<String, (serde_json::Value, serde_json::Value)>,
    muted: std::collections::BTreeMap<String, (bool, bool)>,
}

fn save_previous(records: &Path, before: &Settings, after: &Settings) -> Result<(), Error> {
    let a = serde_json::to_value(before).map_err(|_| Error::Invalid)?;
    let b = serde_json::to_value(after).map_err(|_| Error::Invalid)?;
    let mut changes = std::collections::BTreeMap::new();
    for key in DISPLAY_FIELDS {
        let Some(first) = a.get(*key) else {
            return Err(Error::Invalid);
        };
        let Some(second) = b.get(*key) else {
            return Err(Error::Invalid);
        };
        if first != second {
            changes.insert((*key).to_owned(), (first.clone(), second.clone()));
        }
    }
    let muted = after
        .monitors
        .iter()
        .filter_map(|(id, m)| {
            let was = before.monitors.get(id).is_some_and(|p| p.muted);
            (was != m.muted).then(|| (id.clone(), (was, m.muted)))
        })
        .collect();
    let raw = serde_json::to_vec(&Undo { changes, muted }).map_err(|_| Error::Invalid)?;
    let path = records.join(PREVIOUS);
    if !coderim_contracts::write_once(&path, &raw)? && read(&path)?.as_ref() != Some(&raw) {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub fn revert(file: Option<&Path>, actual: &mut Settings) -> Result<(), Error> {
    let mut next = actual.clone();
    if let Some(path) = file {
        let raw = read(path)?.ok_or(Error::Missing)?;
        let undo: Undo = serde_json::from_slice(&raw).map_err(|_| Error::Invalid)?;
        // Validate BOTH sides, including fields superseded by a later edit.
        // A corrupt delta must never leave a partially modified preference set.
        let mut values = serde_json::to_value(&next).map_err(|_| Error::Invalid)?;
        let mut old = values.clone();
        let mut new = values.clone();
        for (key, (previous, imported)) in undo.changes {
            if !DISPLAY_FIELDS.contains(&key.as_str()) || previous == imported {
                return Err(Error::Invalid);
            }
            old[&key] = previous.clone();
            new[&key] = imported.clone();
            if values.get(&key) == Some(&imported) {
                values[key] = previous;
            }
        }
        for model in [old, new] {
            serde_json::from_value::<Settings>(model)
                .map_err(|_| Error::Invalid)?
                .check()?;
        }
        next = serde_json::from_value(values).map_err(|_| Error::Invalid)?;
        for (id, (previous, imported)) in undo.muted {
            if provider(&id).is_none() || previous == imported {
                return Err(Error::Invalid);
            }
            if let Some(m) = next.monitors.get_mut(&id)
                && m.muted == imported
            {
                m.muted = previous;
            }
        }
    }
    // A revert deactivates monitoring, including providers resumed since import.
    // Saved profiles and a new login made after activation are retained.
    next.ordered.clear();
    for monitor in next.monitors.values_mut() {
        monitor.paused = false;
        monitor.account_history = false;
    }
    next.check()?;
    *actual = next;
    Ok(())
}

pub fn finish(root: &Path, records: &Path, actual: &mut Settings) -> Result<(), Error> {
    let pending = records.join(JOURNAL);
    let Some(raw) = read(&pending)? else {
        return Ok(());
    };
    let (reviewed, next): ([u8; 32], Settings) =
        serde_json::from_slice(&raw).map_err(|_| Error::Invalid)?;
    next.check()?;
    if next.namespace != actual.namespace
        || !next.ordered.iter().all(|id| {
            next.monitors
                .get(id)
                .is_some_and(|m| m.paused && !m.account_history)
        })
    {
        return Err(Error::Invalid);
    }
    let original = serde_json::to_vec(&*actual).map_err(|_| Error::Invalid)?;
    if reviewed == digest(&original) {
        save_previous(records, actual, &next)?;
        next.save_after(root, actual)?;
        *actual = next;
    }
    std::fs::remove_file(pending).map_err(|_| Error::Write)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn mac_placement_survives_handoff_restart_and_undo() {
        use coderim_presentation::Controls;
        for (raw, controls, points) in [
            ("above", Controls::Leading, -121.5),
            ("below", Controls::Trailing, 1102.),
            ("automatic", Controls::Automatic, 0.),
            ("unknown", Controls::Automatic, 31.25),
        ] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path();
            let mut old = Settings::load(dir).unwrap().0;
            old.offset = -0.25;
            let mut previous = serde_json::to_value(&old).unwrap();
            previous
                .as_object_mut()
                .unwrap()
                .remove("macos_offset_points");
            fs::write(dir.join("preferences.json"), previous.to_string()).unwrap();
            assert_eq!(Settings::existing(dir).unwrap(), old);
            let source = dir.join(BUNDLE);
            let mut data = plist::Dictionary::new();
            data.insert("notchControlsPosition".into(), raw.into());
            data.insert("notchAlongOffset".into(), points.into());
            plist::Value::Dictionary(data)
                .to_file_binary(&source)
                .unwrap();
            let original = fs::read(&source).unwrap();
            let next = Choices::load(dir, dir, false, &old, vec![]).unwrap().next;
            assert_eq!(next.controls, controls);
            assert_eq!(next.macos_offset_points, Some(points));
            let records = dir.join("records");
            fs::create_dir(&records).unwrap();
            fs::write(records.join(JOURNAL), handoff(&old, &next).unwrap()).unwrap();
            let mut loaded = old.clone();
            finish(dir, &records, &mut loaded).unwrap();
            let mut restored = Settings::existing(dir).unwrap();
            assert_eq!(restored.macos_offset_points, Some(points));
            assert_eq!(restored.controls, controls);
            let undo = records.join(PREVIOUS);
            revert(Some(&undo), &mut restored).unwrap();
            assert_eq!(restored, old);
            loaded.macos_offset_points = Some(2.5);
            loaded.controls = Controls::Automatic;
            revert(Some(&undo), &mut loaded).unwrap();
            assert_eq!(loaded.macos_offset_points, Some(2.5));
            assert_eq!(loaded.controls, Controls::Automatic);
            assert_eq!(fs::read(source).unwrap(), original);
            loaded.macos_offset_points = Some(f64::INFINITY);
            assert!(loaded.check().is_err());
        }
    }

    #[test]
    fn windows_position_survives_handoff_restart_and_undo() {
        use coderim_presentation::WindowsPosition;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let mut old = Settings::load(dir).unwrap().0;
        old.offset = -0.25;
        old.save(dir).unwrap();
        // Prior previews only stored a normalized offset.
        let mut raw = serde_json::to_value(&old).unwrap();
        raw.as_object_mut().unwrap().remove("windows_position");
        fs::write(dir.join("preferences.json"), raw.to_string()).unwrap();
        assert_eq!(Settings::existing(dir).unwrap(), old);
        let source = dir.join("settings.json");
        fs::write(&source, r#"{"Display":"\\\\.\\DISPLAY12","Offset":48.5}"#).unwrap();
        let next = Choices::load(dir, dir, true, &old, vec![]).unwrap().next;
        let imported = WindowsPosition {
            display: Some(12),
            offset_dip: Some(48.5),
        };
        assert_eq!(next.windows_position, imported);
        let records = dir.join("records");
        fs::create_dir(&records).unwrap();
        fs::write(records.join(JOURNAL), handoff(&old, &next).unwrap()).unwrap();
        let mut loaded = old.clone();
        finish(dir, &records, &mut loaded).unwrap();
        let mut restored = Settings::existing(dir).unwrap();
        assert_eq!(restored.windows_position, imported);
        let undo = records.join(PREVIOUS);
        revert(Some(&undo), &mut restored).unwrap();
        assert_eq!(restored.windows_position, old.windows_position);
        assert_eq!(restored.offset, old.offset);
        // A later drag is a single user edit to both screen and offset.
        loaded.windows_position = WindowsPosition {
            display: Some(3),
            offset_dip: Some(-31.25),
        };
        let edited = loaded.windows_position;
        revert(Some(&undo), &mut loaded).unwrap();
        assert_eq!(loaded.windows_position, edited);
        fs::write(&source, r#"{"Display":"synthetic-name","Offset":-84}"#).unwrap();
        let next = Choices::load(dir, dir, true, &old, vec![]).unwrap().next;
        assert_eq!(next.windows_position.display, None);
        assert_eq!(next.windows_position.offset_dip, Some(-84.));
        assert!(
            !serde_json::to_string(&next)
                .unwrap()
                .contains("synthetic-name")
        );
        loaded.windows_position.offset_dip = Some(f64::NAN);
        assert!(loaded.check().is_err());
    }

    #[test]
    fn hidden_or_muted_imports_never_grant_automatic_access() {
        for win in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path();
            let old = Settings::load(dir).unwrap().0;
            let source = if win {
                dir.join("settings.json")
            } else {
                dir.join(BUNDLE)
            };
            if win {
                fs::write(&source,br#"{"EnabledProviders":["opencode","gemini","gemini-cli","opencode-zen","obsolete","opencode"],"MutedAlertProviders":["gemini"],"WeekStart":0,"Visibility":2,"AlertsEnabled":true,"CompletionSound":true,"RefreshIntervalSeconds":60,"AutomaticRefresh":false,"ProfileSyncEnabled":true,"LaunchAtLogin":true,"OldCredential":"fixture-secret"}"#).unwrap();
            } else {
                let mut values = plist::Dictionary::new();
                for (k, v) in [
                    (
                        "notchSelectedProviders",
                        "gemini,opencode,opencode-zen,gemini-cli,obsolete",
                    ),
                    (
                        "notchProviderOrder",
                        "opencode,gemini,gemini-cli,opencode-zen",
                    ),
                    ("notchMutedAlertProviders", "gemini"),
                    ("refreshMode", "60"),
                    ("notchVisibility", "onHover"),
                    ("credential", "fixture-secret"),
                ] {
                    values.insert(k.into(), v.into());
                }
                values.insert("showEdgeNotch".into(), false.into());
                values.insert("weekStart".into(), 1i64.into());
                values.insert("notchThresholdAlerts".into(), true.into());
                plist::Value::Dictionary(values)
                    .to_file_binary(&source)
                    .unwrap();
            }
            let choice = Choices::load(dir, dir, win, &old, vec![]).unwrap();
            assert!(choice.has_settings && choice.unchanged());
            let prefs = &choice.next;
            assert!(
                !prefs.visible && !prefs.thresholds && !prefs.completion && !prefs.launch_at_login
            );
            assert_eq!(
                prefs.ordered,
                ["opencode", "gemini", "gemini-cli", "opencode-zen"]
            );
            assert!(prefs.monitors["gemini"].muted);
            assert!(
                prefs
                    .monitors
                    .values()
                    .all(|v| v.paused && !v.account_history)
            );
            assert_eq!(prefs.week, WeekStart::Sunday);
            assert_eq!(prefs.cadence, Cadence::Every1m);
            assert_eq!(choice.unsupported, ["obsolete"]);
            assert!(
                !String::from_utf8(handoff(&old, prefs).unwrap())
                    .unwrap()
                    .contains("fixture-secret")
            );
            fs::write(source, "changed").unwrap();
            assert!(!choice.unchanged());
        }
    }
    #[test]
    fn reverting_keeps_the_profile_but_never_carries_over_history_consent() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Settings::load(dir.path()).unwrap().0;
        prefs.connect("codex").unwrap();
        let m = prefs.monitor("codex").unwrap();
        let selected = "a".repeat(32);
        m.accounts.push(selected.clone());
        m.selected = Some(selected.clone());
        m.account_history = true;
        revert(None, &mut prefs).unwrap();
        assert!(prefs.ordered.is_empty());
        assert!(!prefs.monitors["codex"].account_history);
        prefs.save(dir.path()).unwrap();
        let mut reopened = Settings::existing(dir.path()).unwrap();
        reopened.connect("codex").unwrap();
        assert_eq!(
            reopened.monitors["codex"].selected.as_ref(),
            Some(&selected)
        );
        assert!(!reopened.monitors["codex"].account_history);
    }

    #[test]
    fn idempotent_restart_only_applies_the_handoff_to_unchanged_settings() {
        for edited in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path();
            let original = Settings::load(dir).unwrap().0;
            let mut next = original.clone();
            next.visible = false;
            let records = dir.join("records");
            fs::create_dir(&records).unwrap();
            fs::write(records.join(JOURNAL), handoff(&original, &next).unwrap()).unwrap();
            let mut loaded = original.clone();
            loaded.ko = if edited { !original.ko } else { original.ko };
            loaded.save(dir).unwrap();
            for _ in 0..2 {
                finish(dir, &records, &mut loaded).unwrap();
            }
            assert_eq!(loaded.visible, edited);
            assert_eq!(loaded.ko, if edited { !original.ko } else { original.ko });
            assert_eq!(Settings::load(dir).unwrap().0, loaded);
            assert!(!records.join(JOURNAL).exists());
        }
    }
}

#[cfg(test)]
mod chime_tests {
    use super::*;
    #[test]
    fn old_sound_and_peek_choices_are_independent_and_hidden_installations_stay_quiet() {
        for visible in [false, true] {
            for peek in [false, true] {
                for sound in [false, true] {
                    let mut mac = Settings::default();
                    Mac {
                        show_edge_notch: Some(visible),
                        notch_announce_session_end: Some(peek),
                        notch_session_end_sound: Some(sound),
                        notch_session_blocked_sound_name: "Ping".into(),
                        notch_session_end_sound_name: "../private".into(),
                        ..Default::default()
                    }
                    .apply(&mut mac, Vec::new());
                    assert_eq!(mac.completion, visible && (peek || sound));
                    assert_eq!(mac.play_sound, sound);
                    assert_eq!(mac.peek_on_completion, peek);
                    assert!(!mac.completion_banners);
                    assert_eq!(mac.waiting_chime, "Ping");
                    assert_eq!(mac.finished_chime, "Glass");
                    let mut windows = Settings::default();
                    Win {
                        visibility: if visible { 1 } else { 2 },
                        peek_on_completion: Some(peek),
                        completion_sound: Some(sound),
                        ..Default::default()
                    }
                    .apply(&mut windows);
                    assert_eq!(windows.completion, visible && (peek || sound));
                    assert_eq!(windows.play_sound, sound);
                    assert_eq!(windows.peek_on_completion, peek);
                }
            }
        }
    }
}
