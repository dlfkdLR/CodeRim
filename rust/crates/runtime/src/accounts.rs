//! Manual switches use the official tools' separate configuration directories.
//! Only the reference used by CodeRim changes. A failed check cannot partially
//! replace another application's credentials or kill a running session.
use crate::{
    settings::{Monitor, Settings, opaque_id, valid_id},
    vault::Vault,
};
use coderim_providers::{Failure, Identity, MeasuredAccount, Request};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// Reject obsolete account references instead of interpreting their synthetic
// folders as ordinary, signed-in tool profiles.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub label: String,
    pub workspace: String,
    pub scope: String,
    pub folder: PathBuf,
    pub default_folder: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub require_codex_account_id: bool,
}
impl Account {
    pub fn new(identity: Identity, folder: PathBuf, default_folder: bool) -> Result<Self, Failure> {
        let value = Self {
            label: identity.label,
            workspace: identity.workspace,
            scope: identity.scope,
            folder,
            default_folder,
            require_codex_account_id: false,
        };
        value.check()?;
        Ok(value)
    }
    pub fn needs_codex_id(&self, id: &str) -> bool {
        id == "codex" && self.require_codex_account_id
    }

    fn check(&self) -> Result<(), Failure> {
        if !self.folder.is_absolute()
            || self.scope.len() != 64
            || !self.scope.bytes().all(|b| b.is_ascii_hexdigit())
            || [&self.label, &self.workspace]
                .iter()
                .any(|s| s.trim().is_empty() || s.len() > 256 || s.chars().any(char::is_control))
        {
            return Err(Failure::Invalid);
        }
        Ok(())
    }

    pub fn load(vault: &dyn Vault, id: &str, key: &str) -> Result<Self, Failure> {
        if !valid_id(key) {
            return Err(Failure::Invalid);
        }
        let raw = vault.load(id, key).map_err(|_| Failure::NeedsAuth)?;
        let value: Self = serde_json::from_str(&raw).map_err(|_| Failure::Invalid)?;
        value.check()?;
        Ok(value)
    }
    pub fn save(
        &self,
        vault: &dyn Vault,
        id: &str,
        monitor: &mut Monitor,
    ) -> Result<String, Failure> {
        self.check()?;
        if !matches!(id, "codex" | "claude") || monitor.accounts.len() >= 12 {
            return Err(Failure::Invalid);
        }
        for key in &monitor.accounts {
            if Self::load(vault, id, key).is_ok_and(|a| a.scope == self.scope) {
                return Err(Failure::Invalid);
            }
        }
        let key = opaque_id().map_err(|_| Failure::Unavailable)?;
        let raw = serde_json::to_string(self).map_err(|_| Failure::Invalid)?;
        vault
            .create(id, &key, &raw)
            .map_err(|_| Failure::AccessDenied)?;
        if Self::load(vault, id, &key).as_ref() != Ok(self) {
            let _ = vault.remove(id, &key);
            return Err(Failure::Unavailable);
        }
        monitor.accounts.push(key.clone());
        Ok(key)
    }
    pub fn forget_reference(monitor: &mut Monitor, key: &str) -> Result<(), Failure> {
        if monitor.selected.as_deref() == Some(key) || !monitor.accounts.iter().any(|k| k == key) {
            return Err(Failure::Invalid);
        }
        monitor.accounts.retain(|k| k != key);
        Ok(())
    }
    pub fn apply(&self, request: &mut Request) -> Result<(), Failure> {
        self.check()?;
        request.require_codex_account_id = self.needs_codex_id(&request.id);
        select_folder(request, &self.folder, self.default_folder)
    }
}

pub fn select_folder(
    request: &mut Request,
    folder: &Path,
    default_folder: bool,
) -> Result<(), Failure> {
    if !folder.is_absolute() {
        return Err(Failure::Invalid);
    }
    let (field, location) = match request.id.as_str() {
        "codex" => ("codex_home", folder.to_path_buf()),
        "claude" => (
            "claude_profile",
            if default_folder {
                folder
                    .parent()
                    .ok_or(Failure::Invalid)?
                    .join(".claude.json")
            } else {
                folder.join(".claude.json")
            },
        ),
        _ => return Err(Failure::Unsupported),
    };
    request.config.insert(
        field.to_owned(),
        location.to_str().ok_or(Failure::Invalid)?.to_owned(),
    );
    Ok(())
}

pub type Probe = fn(&Request) -> Result<Identity, Failure>;
/// Verify both sides of a measurement. An external sign-in change discards
/// the entire value, even when the desktop has not received a switch action.
pub fn checked_fetch(
    request: &mut Request,
    monitor: &Monitor,
    vault: &dyn Vault,
    probe: Probe,
    fetch: impl FnOnce(&Request) -> Result<coderim_contracts::Provider, Failure>,
) -> Result<coderim_contracts::Provider, Failure> {
    // Opt in per request. Only adapters which verified the principal of the
    // actual quota response may report it. Unreported results remain eligible
    // for ordinary threshold alerts, never a one-shot recovery.
    request.capture_account();
    let Some(key) = &monitor.selected else {
        return fetch(request);
    };
    let selected = Account::load(vault, &request.id, key)?;
    selected.apply(request)?;
    // For profiles with an in-band account ID the quota response already
    // verifies the principal without starting another app-server.
    let in_band = request.require_codex_account_id;
    if !in_band && probe(request)?.scope != selected.scope {
        return Err(Failure::NeedsAuth);
    }
    let value = fetch(request);
    if matches!(value, Err(Failure::Cancelled))
        || request.cancelled.load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(Failure::Cancelled);
    }
    // The refresh policy may retain old readings on a temporary outage.
    // Recheck the identity even when the service failed before returning data.
    if !in_band {
        match probe(request) {
            Err(Failure::Cancelled) => return Err(Failure::Cancelled),
            Ok(identity) if identity.scope == selected.scope => (),
            _ => return Err(Failure::NeedsAuth),
        }
    }
    let matches_reading = match request.measured_account() {
        MeasuredAccount::Verified(owner) => owner == selected.scope,
        MeasuredAccount::Unknown => false,
        // No response, or an adapter without in-band identity. In either
        // case both explicit profile probes must still match.
        MeasuredAccount::Unreported => !in_band,
    };
    if !matches_reading || Account::load(vault, &request.id, key).as_ref() != Ok(&selected) {
        return Err(Failure::NeedsAuth);
    }
    value
}

/// Only proposes a reference change after comparing the reviewed identity
/// with a second probe. The old preferences remain the recovery point.
#[derive(Clone)]
pub struct Review {
    pub provider: String,
    pub target: Option<String>,
    pub account: Account,
    pub before: Monitor,
}
impl Review {
    pub fn check_current(
        &self,
        root: &Path,
        prefs: &Settings,
        vault: &dyn Vault,
    ) -> Result<(), Failure> {
        let id = &self.provider;
        if prefs.monitors.get(id) != Some(&self.before) {
            return Err(Failure::Cancelled);
        }
        if let Some(key) = &self.target
            && (!self.before.accounts.contains(key)
                || Account::load(vault, id, key)? != self.account)
        {
            return Err(Failure::Cancelled);
        }
        if !prefs
            .matches_saved(root)
            .map_err(|_| Failure::Unavailable)?
        {
            return Err(Failure::Cancelled);
        }
        Ok(())
    }
    pub fn verified_settings(
        &self,
        root: &Path,
        prefs: &Settings,
        vault: &dyn Vault,
        verified: &Account,
    ) -> Result<Settings, Failure> {
        self.check_current(root, prefs, vault)?;
        if verified != &self.account {
            return Err(Failure::NeedsAuth);
        }
        let mut next = prefs.clone();
        let monitor = next
            .monitors
            .get_mut(&self.provider)
            .ok_or(Failure::Invalid)?;
        monitor.selected = self.target.clone();
        monitor.account_history = false;
        monitor.revision = opaque_id().map_err(|_| Failure::Unavailable)?;
        Ok(next)
    }
}

/// The caller chooses a configuration directory, never an auth file.
pub fn identify(
    mut request: Request,
    folder: PathBuf,
    default_folder: bool,
    probe: Probe,
) -> Result<Account, Failure> {
    if !std::fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) {
        return Err(Failure::Invalid);
    }
    select_folder(&mut request, &folder, default_folder)?;
    let mut profile = Account::new(probe(&request)?, folder, default_folder)?;
    profile.require_codex_account_id = request.require_codex_account_id;
    Ok(profile)
}
