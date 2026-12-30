//! Only display settings and opaque references are written to preferences.
//! Credentials, provider endpoints, account labels and login paths stay in the OS vault.
use coderim_contracts::{Error, provider, read_bounded, write_atomic};
use coderim_domain::{limits::Cadence, periods::WeekStart};
use coderim_presentation::{Controls, Edge, RingAccent, RingGradient, RingStyle, Size};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub fn opaque_id() -> Result<String, Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Error::Unavailable)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}
pub fn valid_id(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Monitor {
    pub muted: bool,
    /// Imported monitors remain offline until a user explicitly resumes them.
    pub paused: bool,
    pub account_history: bool,
    pub profile_binding: Option<String>,
    pub fields: BTreeSet<String>,
    /// Changes when configuration changes. Never reused after disconnection.
    pub revision: String,
    /// Each reference selects an independent, already authorized tool profile.
    pub accounts: Vec<String>,
    pub selected: Option<String>,
}
impl Monitor {
    pub fn scope(&self) -> String {
        format!(
            "{}-{}",
            self.revision,
            self.selected.as_deref().unwrap_or("default")
        )
    }
    pub fn validate(&self, id: &str) -> bool {
        let Some(schema) = provider(id) else {
            return false;
        };
        let unique: BTreeSet<_> = self.accounts.iter().collect();
        valid_id(&self.revision)
            && (!self.account_history || id == "codex")
            && self.profile_binding.as_ref().is_none_or(|s| {
                id == "codex" && s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
            })
            && self.fields.iter().all(|key| {
                schema.fields.contains(key)
                    || (id == "codex"
                        && matches!(key.as_str(), "profile_token" | "profile_account"))
            })
            && (matches!(id, "codex" | "claude") || self.accounts.is_empty())
            && unique.len() == self.accounts.len()
            && unique.len() <= 12
            && unique.iter().all(|key| valid_id(key))
            && self.selected.as_ref().is_none_or(|s| unique.contains(s))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub version: u16,
    pub namespace: String,
    pub ko: bool,
    pub cadence: Cadence,
    /// Opt-in faster refresh of the separately consented account totals.
    pub history_five_minutes: bool,
    pub week: WeekStart,
    pub compact: bool,
    pub cached: bool,
    pub show_time: bool,
    pub reduce_motion: bool,
    pub diagnostics: bool,
    pub launch_at_login: bool,
    pub mobile_paired: bool,
    pub mobile_titles: bool,
    pub mobile_name: String,
    pub mobile_relay: String,
    pub ordered: Vec<String>,
    /// None follows all connections. An explicit selection survives discovery,
    /// disconnect and reconnect, and never changes collection or alerts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notch_providers: Option<BTreeSet<String>>,
    pub usage_provider: Option<String>,
    /// Both opt-outs survive temporary disconnect and reattachment.
    pub limits_disabled: Vec<String>,
    pub collection_disabled: Vec<String>,
    /// Skip local discovery of tools that have never been connected. This
    /// is independent of collection and quota choices on a manual connection.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub detection_disabled: Vec<String>,
    pub monitors: BTreeMap<String, Monitor>,
    pub visible: bool,
    pub thresholds: bool,
    pub completion: bool,
    pub peek_on_completion: bool,
    pub completion_banners: bool,
    pub finished_chime: String,
    pub waiting_chime: String,
    pub play_sound: bool,
    pub child_sound: bool,
    pub show_unknown: bool,
    pub show_activity_tokens: bool,
    pub show_duration: bool,
    pub hover: bool,
    pub folded_arcs: bool,
    pub edge: Edge,
    pub size: Size,
    pub offset: f64,
    pub macos_offset_points: Option<f64>,
    pub windows_position: coderim_presentation::WindowsPosition,
    pub remaining: bool,
    pub pace: bool,
    pub relative_resets: bool,
    pub automatic_resets: bool,
    pub controls: Controls,
    pub style: RingStyle,
    pub accent: RingAccent,
    pub gradient: RingGradient,
    pub animate_gradient: bool,
    pub show_detail: bool,
    pub show_projects: bool,
    pub show_sessions: bool,
    pub show_agents: bool,
    pub show_images: bool,
    pub show_cost: bool,
    pub show_extra: bool,
    pub show_credits: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            namespace: String::new(),
            ko: false,
            cadence: Cadence::Automatic,
            history_five_minutes: false,
            week: WeekStart::Monday,
            compact: true,
            cached: true,
            show_time: true,
            reduce_motion: false,
            diagnostics: false,
            launch_at_login: false,
            mobile_paired: false,
            mobile_titles: false,
            mobile_name: String::new(),
            mobile_relay: String::new(),
            ordered: Vec::new(),
            notch_providers: None,
            usage_provider: None,
            limits_disabled: Vec::new(),
            collection_disabled: Vec::new(),
            detection_disabled: Vec::new(),
            monitors: BTreeMap::new(),
            visible: true,
            thresholds: false,
            completion: false,
            peek_on_completion: true,
            completion_banners: true,
            finished_chime: "Glass".into(),
            waiting_chime: "Funk".into(),
            play_sound: true,
            child_sound: false,
            show_unknown: false,
            show_activity_tokens: true,
            show_duration: true,
            hover: true,
            folded_arcs: false,
            edge: Edge::Right,
            size: Size::Medium,
            offset: 0.,
            macos_offset_points: None,
            windows_position: Default::default(),
            remaining: true,
            pace: true,
            relative_resets: true,
            automatic_resets: false,
            controls: Controls::Automatic,
            style: RingStyle::Usage,
            accent: RingAccent::default(),
            gradient: RingGradient::default(),
            animate_gradient: false,
            show_detail: true,
            show_projects: true,
            show_sessions: true,
            show_agents: true,
            show_images: true,
            show_cost: true,
            show_extra: true,
            show_credits: true,
        }
    }
}
impl Settings {
    pub fn allows_limits(&self, id: &str) -> bool {
        !self.limits_disabled.iter().any(|s| s == id)
    }
    pub fn collects(&self, id: &str) -> bool {
        !self.collection_disabled.iter().any(|s| s == id)
    }
    pub fn load(root: &Path) -> Result<(Self, bool), Error> {
        Self::load_for(root, coderim_contracts::Profile::native())
    }
    pub fn load_for(
        root: &Path,
        profile: coderim_contracts::Profile,
    ) -> Result<(Self, bool), Error> {
        let file = root.join("preferences.json");
        match read_bounded(&file, 262_144) {
            Err(Error::Missing) => {
                // First installation only. A saved Preview preference of
                // relative_resets=false still means absolute date and time.
                let mac = profile == coderim_contracts::Profile::Mac;
                let prefs = Self {
                    namespace: opaque_id()?,
                    remaining: !mac,
                    pace: !mac,
                    relative_resets: !mac,
                    automatic_resets: mac,
                    ko: ["LC_ALL", "LC_MESSAGES", "LANG"]
                        .iter()
                        .find_map(|key| std::env::var(key).ok().filter(|s| !s.is_empty()))
                        .is_some_and(|s| s.starts_with("ko")),
                    ..Self::default()
                };
                prefs.save(root)?;
                Ok((prefs, true))
            }
            Err(e) => Err(e),
            Ok(bytes) => {
                let settings: Self = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
                settings.check()?;
                Ok((settings, false))
            }
        }
    }
    pub fn existing(root: &Path) -> Result<Self, Error> {
        let raw = read_bounded(&root.join("preferences.json"), 262_144)?;
        let stored: Self = serde_json::from_slice(&raw).map_err(|_| Error::Invalid)?;
        stored.check()?;
        Ok(stored)
    }
    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.version != 1 {
            return Err(Error::Unsupported);
        }
        let keys: BTreeSet<_> = self.ordered.iter().collect();
        if !valid_id(&self.namespace)
            || !(-1.0..=1.0).contains(&self.offset)
            || self.macos_offset_points.is_some_and(|v| !v.is_finite())
            || !self.windows_position.valid()
            || !coderim_presentation::valid_chime_name(&self.finished_chime)
            || !coderim_presentation::valid_chime_name(&self.waiting_chime)
            || self.mobile_relay.len() > 448
            || self.mobile_relay.chars().any(char::is_control)
            || self.mobile_name.chars().count() > 24
            || self.mobile_name.chars().any(char::is_control)
            || [
                &self.limits_disabled,
                &self.collection_disabled,
                &self.detection_disabled,
            ]
            .into_iter()
            .any(|ids| {
                ids.iter()
                    .any(|id| !matches!(id.as_str(), "codex" | "claude"))
                    || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
            })
            || self
                .usage_provider
                .as_deref()
                .is_some_and(|id| !matches!(id, "codex" | "claude"))
            || self
                .notch_providers
                .as_ref()
                .is_some_and(|ids| ids.iter().any(|id| provider(id).is_none()))
            || keys.len() != self.ordered.len()
            || keys.iter().any(|id| !self.monitors.contains_key(*id))
            || self
                .monitors
                .iter()
                .any(|(id, monitor)| !monitor.validate(id))
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    /// A background completion must not create a new namespace if preferences
    /// were moved, nor overwrite edits that were not present at review time.
    pub fn matches_saved(&self, root: &Path) -> Result<bool, Error> {
        Ok(Self::existing(root)? == *self)
    }
    pub fn save_after(&self, root: &Path, previous: &Self) -> Result<(), Error> {
        if !previous.matches_saved(root)? {
            return Err(Error::Write);
        }
        if previous != self {
            self.save(root)?;
        }
        Ok(())
    }
    /// Persist a direct UI change. If the file changed concurrently, only
    /// revoke existing permissions of the same owner. Never adopt unrelated
    /// edits in memory, grant permission, or replace a different account.
    pub fn save_user_change(&self, root: &Path, before: &Self) -> Result<(), Error> {
        let current = Self::existing(root)?;
        if self == &current {
            return Ok(());
        }
        if before == &current {
            return self.save_after(root, before);
        }
        let merged = self.merge_revocations(before, &current)?;
        merged.save_after(root, &current)
    }

    fn merge_revocations(&self, before: &Self, current: &Self) -> Result<Self, Error> {
        if current.namespace != before.namespace {
            return Err(Error::Write);
        }
        // Apply exactly the same reductions to the reviewed and stored
        // snapshots. The first one must reproduce the complete requested diff.
        let mut expected = before.clone();
        let mut merged = current.clone();
        for copy in [&mut expected, &mut merged] {
            if before.diagnostics && !self.diagnostics {
                copy.diagnostics = false;
            }
            if before.mobile_relay == current.mobile_relay {
                if before.mobile_titles && !self.mobile_titles {
                    copy.mobile_titles = false;
                }
                if before.mobile_paired && !self.mobile_paired {
                    copy.mobile_paired = false;
                    copy.mobile_titles = false;
                }
            }
            // A first-use opt-out has no monitor revision. A connection
            // made since the review must keep its own settings.
            for id in &self.detection_disabled {
                if !before.detection_disabled.contains(id)
                    && !before.monitors.contains_key(id)
                    && !current.monitors.contains_key(id)
                    && !copy.detection_disabled.contains(id)
                {
                    copy.detection_disabled.push(id.clone());
                }
            }
            for id in &before.ordered {
                let (Some(prior), Some(next), Some(saved)) = (
                    before.monitors.get(id),
                    self.monitors.get(id),
                    current.monitors.get(id),
                ) else {
                    continue;
                };
                if prior.scope() != saved.scope() {
                    continue;
                }
                if before.allows_limits(id) && !self.allows_limits(id) && copy.allows_limits(id) {
                    copy.limits_disabled.push(id.clone());
                }
                if before.collects(id) && !self.collects(id) && copy.collects(id) {
                    copy.collection_disabled.push(id.clone());
                }
                let m = copy.monitors.get_mut(id).ok_or(Error::Write)?;
                if prior.account_history && !next.account_history {
                    m.account_history = false;
                }
                if !self.ordered.contains(id) {
                    // Preserve unrelated per-service display preferences.
                    m.revision.clone_from(&next.revision);
                    m.account_history = false;
                    m.paused = false;
                    copy.remove_from_order(id);
                }
            }
        }
        if &expected != self {
            return Err(Error::Write);
        }
        Ok(merged)
    }

    pub fn save(&self, root: &Path) -> Result<(), Error> {
        self.check()?;
        let raw = serde_json::to_vec_pretty(self).map_err(|_| Error::Invalid)?;
        write_atomic(&root.join("preferences.json"), &raw)
    }
    pub fn monitor(&mut self, id: &str) -> Result<&mut Monitor, Error> {
        provider(id).ok_or(Error::Invalid)?;
        let m = self.monitors.entry(id.to_owned()).or_default();
        if m.revision.is_empty() {
            m.revision = opaque_id()?;
        }
        Ok(m)
    }
    pub fn shows_in_notch(&self, id: &str) -> bool {
        self.notch_providers
            .as_ref()
            .is_none_or(|ids| ids.contains(id))
    }

    pub fn toggle_notch_provider(&mut self, id: &str) {
        if !self.ordered.iter().any(|key| key == id) {
            return;
        }
        let ids = self
            .notch_providers
            .get_or_insert_with(|| self.ordered.iter().cloned().collect());
        if !ids.remove(id) {
            ids.insert(id.to_owned());
        }
    }

    pub fn connect(&mut self, id: &str) -> Result<(), Error> {
        if !self.ordered.iter().any(|key| key == id) {
            // Older preferences can retain a disconnected profile. Connecting
            // it again never restores consent for an additional API request.
            self.monitor(id)?.account_history = false;
            self.detection_disabled.retain(|item| item != id);
            self.ordered.push(id.to_owned());
        }
        Ok(())
    }
    pub fn disconnect(&mut self, id: &str) -> Result<(), Error> {
        let m = self.monitor(id)?;
        m.revision = opaque_id()?;
        m.paused = false;
        m.account_history = false;
        self.remove_from_order(id);
        Ok(())
    }
    fn remove_from_order(&mut self, id: &str) {
        self.ordered.retain(|k| k != id);
        if self.usage_provider.as_deref() == Some(id) {
            self.usage_provider = None;
        }
    }
    pub fn reorder(&mut self, id: &str, offset: isize) {
        let Some(i) = self.ordered.iter().position(|k| k == id) else {
            return;
        };
        if let Some(j) = i
            .checked_add_signed(offset)
            .filter(|j| *j < self.ordered.len())
        {
            self.ordered.swap(i, j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_inputs_never_replace_another_owner_or_grant_consent() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let mut original = Settings::load(dir).unwrap().0;
        original.connect("codex").unwrap();
        original.monitor("codex").unwrap().account_history = true;
        original.mobile_paired = true;
        original.mobile_titles = true;
        original.save(dir).unwrap();

        let mut disconnect = original.clone();
        disconnect.disconnect("codex").unwrap();
        let mut unpair = original.clone();
        unpair.mobile_paired = false;
        unpair.mobile_titles = false;
        let mut revoke = original.clone();
        revoke.monitor("codex").unwrap().account_history = false;

        let mut changed = original.clone();
        changed.namespace = opaque_id().unwrap();
        changed.save(dir).unwrap();
        for requested in [&disconnect, &unpair, &revoke] {
            assert!(requested.save_user_change(dir, &original).is_err());
            assert_eq!(Settings::existing(dir).unwrap(), changed);
        }

        changed = original.clone();
        changed.monitor("codex").unwrap().revision = opaque_id().unwrap();
        changed.mobile_relay.push_str("/other");
        changed.save(dir).unwrap();
        for requested in [&disconnect, &unpair, &revoke] {
            assert!(requested.save_user_change(dir, &original).is_err());
            assert_eq!(Settings::existing(dir).unwrap(), changed);
        }

        changed = original.clone();
        changed.ko = !original.ko;
        changed.save(dir).unwrap();
        let mut mixed = revoke.clone();
        mixed.diagnostics = true;
        assert!(mixed.save_user_change(dir, &original).is_err());
        assert_eq!(Settings::existing(dir).unwrap(), changed);
        revoke.save_user_change(dir, &original).unwrap();
        changed.monitor("codex").unwrap().account_history = false;
        assert_eq!(Settings::existing(dir).unwrap(), changed);
        assert!(original.save_user_change(dir, &revoke).is_err());
        assert_eq!(Settings::existing(dir).unwrap(), changed);
    }

    #[test]
    fn first_use_opt_out_merges_only_while_the_service_is_unregistered() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let original = Settings::load(dir).unwrap().0;
        let mut opt_out = original.clone();
        opt_out.detection_disabled.push("codex".into());

        let mut changed = original.clone();
        changed.pace = !changed.pace;
        changed.detection_disabled.push("claude".into());
        changed.save(dir).unwrap();
        opt_out.save_user_change(dir, &original).unwrap();
        changed.detection_disabled.push("codex".into());
        assert_eq!(Settings::existing(dir).unwrap(), changed);
        assert!(original.save_user_change(dir, &opt_out).is_err());

        changed.connect("codex").unwrap();
        changed.save(dir).unwrap();
        assert!(opt_out.save_user_change(dir, &original).is_err());
        assert_eq!(Settings::existing(dir).unwrap(), changed);
        changed.disconnect("codex").unwrap();
        changed.save(dir).unwrap();
        assert!(opt_out.save_user_change(dir, &original).is_err());
        assert_eq!(Settings::existing(dir).unwrap(), changed);
    }

    #[test]
    fn only_an_active_monitor_retains_consent_on_repeated_connect() {
        let mut prefs = Settings::default();
        prefs.monitor("codex").unwrap().account_history = true;
        prefs.connect("codex").unwrap();
        assert!(!prefs.monitors["codex"].account_history);
        prefs.monitor("codex").unwrap().account_history = true;
        prefs.connect("codex").unwrap();
        assert!(prefs.monitors["codex"].account_history);
    }

    #[test]
    fn settings_roundtrip_invalid_input_and_disabled_legacy_alerts() {
        let dir = tempfile::tempdir().unwrap();
        let (mut prefs, new) = Settings::load(dir.path()).unwrap();
        assert!(new);
        assert!(!prefs.thresholds && !prefs.completion);
        prefs.connect("codex").unwrap();
        prefs.connect("claude").unwrap();
        prefs.connect("codex").unwrap();
        prefs.reorder("claude", -1);
        assert_eq!(prefs.ordered, ["claude", "codex"]);
        prefs.save(dir.path()).unwrap();
        assert_eq!(Settings::load(dir.path()).unwrap(), (prefs.clone(), false));
        let old = prefs.monitors["codex"].scope();
        prefs.disconnect("codex").unwrap();
        assert_ne!(prefs.monitors["codex"].scope(), old);
        assert!(prefs.connect("inexistent").is_err());
        let file = dir.path().join("preferences.json");
        std::fs::write(&file, "{}").unwrap();
        assert!(Settings::load(dir.path()).is_err());
        assert_eq!(std::fs::read_to_string(file).unwrap(), "{}");
    }

    #[test]
    fn notch_selection_persists_through_new_connections_reordering_and_reattachment() {
        let home = tempfile::tempdir().unwrap();
        let (mut settings, _) = Settings::load(home.path()).unwrap();
        for id in ["codex", "claude"] {
            settings.connect(id).unwrap();
        }
        assert!(
            serde_json::to_value(&settings)
                .unwrap()
                .get("notch_providers")
                .is_none()
        );
        settings.toggle_notch_provider("unknown");
        assert!(settings.notch_providers.is_none());
        settings.toggle_notch_provider("claude");
        settings.disconnect("claude").unwrap();
        settings.connect("claude").unwrap();
        settings.connect("openai").unwrap();
        settings.reorder("claude", -1);
        settings.save(home.path()).unwrap();
        let mut restored = Settings::existing(home.path()).unwrap();
        assert!(restored.shows_in_notch("codex"));
        assert!(!restored.shows_in_notch("claude") && !restored.shows_in_notch("openai"));
        assert_eq!(restored.ordered, ["claude", "codex", "openai"]);
        restored.toggle_notch_provider("codex");
        restored.save(home.path()).unwrap();
        let mut empty = Settings::existing(home.path()).unwrap();
        assert!(
            empty
                .notch_providers
                .as_ref()
                .is_some_and(BTreeSet::is_empty)
        );
        empty.notch_providers = Some(["unknown".to_owned()].into_iter().collect());
        assert!(empty.save(home.path()).is_err());
    }
}
