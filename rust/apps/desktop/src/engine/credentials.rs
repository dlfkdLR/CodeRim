//! Single-owner changes to the preview's own credential namespace.
//! No worker can publish or refresh against a half-applied profile.
use super::*;
use coderim_runtime::{accounts::Account, vault::VaultError};
use providers::connection;

// A route change never carries credentials or account-bound report references over
// to the next origin. Retain non-auth settings such as the user's budget.
fn connection_key(key: &str) -> bool {
    matches!(
        key,
        "api_key"
            | "token"
            | "credential"
            | "management_key"
            | "access_key_id"
            | "session_token"
            | "sec_token"
            | "csrf"
            | "cost_file"
            | "quota_file"
    )
}

fn read(vault: &dyn Vault, id: &str, key: &str) -> Result<Option<String>> {
    match vault.load(id, key) {
        Ok(value) => Ok(Some(value)),
        Err(VaultError::Missing) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn write(vault: &dyn Vault, id: &str, key: &str, value: Option<&str>) -> Result<()> {
    if let Some(value) = value {
        vault.store(id, key, value)?;
    } else {
        vault.remove(id, key)?;
    }
    if read(vault, id, key)?.as_deref() != value {
        return Err(VaultError::Unavailable.into());
    }
    Ok(())
}

impl App {
    /// Commit only after any Keychain prompt has returned and the original
    /// preferences still match. Roll back the credential on a failed commit.
    pub(super) fn commit_field(
        &self,
        next: &Settings,
        id: &str,
        key: &str,
        value: Option<&str>,
    ) -> Result<()> {
        let root = &self.paths.root;
        if !self.prefs.matches_saved(root)? {
            return Err("Configuration changed".into());
        }
        let vault = self.vault.as_ref();
        let previous = read(vault, id, key)?;
        let mut edits = Vec::new();
        if connection::destination(id, key)
            && let Some(current) = self.prefs.monitors.get(id)
        {
            let proposed = &next.monitors.get(id).ok_or("Missing configuration")?.fields;
            if self.changed_destination(id, key, previous.as_deref(), value)
                && proposed.iter().any(|k| connection_key(k))
            {
                return Err("Configuration changed".into());
            }
            for name in current
                .fields
                .difference(proposed)
                .filter(|k| connection_key(k))
            {
                if let Some(old) = read(vault, id, name)? {
                    edits.push((name.as_str(), Some(old), None));
                }
            }
        }
        // Remove keys before changing the route. On any error, including
        // failed read-back, restore the route before re-enabling old keys.
        if previous.as_deref() != value {
            edits.push((key, previous, value));
        }
        let mut attempted = 0;
        let result = (|| -> Result<()> {
            for (name, _, new) in &edits {
                attempted += 1;
                write(vault, id, name, *new)?;
            }
            next.save_after(root, &self.prefs)?;
            Ok(())
        })();
        if let Err(error) = result {
            for (name, old, _) in edits[..attempted].iter().rev() {
                if !read(vault, id, name).is_ok_and(|v| v == *old) {
                    write(vault, id, name, old.as_deref())?;
                }
            }
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn forget_profile(&mut self, id: &str, key: &str) -> Result<()> {
        let mut next = self.prefs.clone();
        Account::forget_reference(next.monitor(id)?, key).map_err(|_| "Account in use")?;
        self.commit_field(&next, id, key, None)?;
        self.prefs = next;
        self.accounts.names.remove(key);
        self.accounts.saved_scopes.remove(key);
        self.accounts.viewed = None;
        self.accounts.job.cancel();
        Ok(())
    }

    fn changed_destination(
        &self,
        id: &str,
        key: &str,
        previous: Option<&str>,
        value: Option<&str>,
    ) -> bool {
        let configured = self
            .prefs
            .monitors
            .get(id)
            .is_some_and(|m| m.fields.contains(key));
        if configured && previous.is_none() {
            return true;
        }
        connection::changed(id, key, previous.filter(|_| configured), value)
    }

    /// Returns whether the destination changed and the user must re-enter keys.
    pub(super) fn update_field(
        &mut self,
        id: &str,
        key: &str,
        value: Option<&str>,
    ) -> Result<bool> {
        if value.is_some_and(|v| !connection::accepts(id, key, v)) {
            return Err(VaultError::Invalid.into());
        }
        let mut next = self.prefs.clone();
        let monitor = next.monitor(id)?;
        let mut reset = false;
        if connection::destination(id, key) {
            let previous = read(self.vault.as_ref(), id, key)?;
            if self.changed_destination(id, key, previous.as_deref(), value) {
                reset = monitor.fields.iter().any(|k| connection_key(k));
                monitor.fields.retain(|k| !connection_key(k));
            }
        }
        if value.is_some() {
            monitor.fields.insert(key.into());
        } else {
            monitor.fields.remove(key);
        }
        if matches!(key, "profile_token" | "profile_account") {
            monitor.profile_binding = None;
        }
        if !monitor.validate(id) {
            return Err("Unsupported configuration".into());
        }
        // Registration fields do not authorize ordinary service queries.
        if key.starts_with("oauth_client_") {
            self.commit_field(&next, id, key, value)?;
            self.prefs = next;
            return Ok(false);
        }
        monitor.revision = opaque_id()?;
        self.commit_connection(id, next, Some((key, value)))?;
        if !reset {
            self.refresh(id, Reason::User);
        }
        Ok(reset)
    }

    /// Remove the old measurement from the public snapshot before a profile
    /// can change. An I/O failure never leaves the new scope in memory. The
    /// previous service stays available to restore both the display and CLI.
    pub(super) fn commit_connection(
        &mut self,
        id: &str,
        next: Settings,
        field: Option<(&str, Option<&str>)>,
    ) -> Result<()> {
        self.change_connection(id, next, |app, next| {
            if let Some((key, value)) = field {
                app.commit_field(next, id, key, value)
            } else {
                next.save_after(&app.paths.root, &app.prefs)?;
                Ok(())
            }
        })
    }

    fn change_connection(
        &mut self,
        id: &str,
        next: Settings,
        commit: impl FnOnce(&Self, &Settings) -> Result<()>,
    ) -> Result<()> {
        if !self.prefs.matches_saved(&self.paths.root)? {
            return Err("Configuration changed".into());
        }
        let before_alerts = self.alerts.clone();
        let previous = if let Some(service) = self.services.get_mut(id) {
            let monitor = next.monitors.get(id).ok_or("No reviewed profile")?;
            let mut proposed =
                Service::new(id, service.scope(), self.paths.profile).ok_or("Unknown provider")?;
            proposed.provider = service.provider.clone();
            proposed.set_account_consent(monitor.account_history);
            proposed.invalidate(&monitor.scope(), &mut self.alerts);
            service.cancel();
            Some(std::mem::replace(service, proposed))
        } else {
            None
        };
        let result = (|| -> Result<()> {
            if previous.is_some() {
                self.publish()?;
                self.remember()?;
            }
            commit(self, &next)?;
            Ok(())
        })();
        if let Err(error) = result {
            if let Some(original) = previous {
                self.services.insert(id.into(), original);
                self.alerts = before_alerts;
                // Try both independent restorations even after an I/O failure.
                self.save_outputs(true)?;
            }
            return Err(error);
        }
        let previous_profile = self.prefs.monitors.get(id);
        let next_profile = next.monitors.get(id);
        // The default tool (including a configured executable) can change
        // without a new selection. Invalidate only after the commit succeeds.
        if local_source(id).is_some()
            && previous_profile.map(|m| m.scope()) != next_profile.map(|m| m.scope())
        {
            self.local_profiles.forget(id);
        }
        if self.source.as_str() == id
            && previous_profile.map(|m| (&m.selected, &m.profile_binding))
                != next_profile.map(|m| (&m.selected, &m.profile_binding))
        {
            // Totals belong to the local machine. Search terms, chat labels
            // and conversation details may belong to the previous profile.
            self.usage.reset();
            self.selection = Selection::default();
            if self.section == Section::Usage {
                self.search.clear();
            }
            self.invalidate_query();
        }
        self.prefs = next;
        self.profile_retry = None;
        self.notice = None;
        self.launch_job.cancel();
        self.mobile.invalidate();
        Ok(())
    }
}

impl App {
    /// Commit a reviewed group in one configuration generation. Destination
    /// edits clear prior keys before a new route can be used, even on rollback.
    pub(super) fn save_connection(&mut self, id: &str, values: &[String]) -> Result<()> {
        let schema = contract::provider(id).ok_or("Unknown provider")?;
        if values.len() != schema.fields.len() {
            return Err("Form changed".into());
        }
        let edits = schema
            .fields
            .iter()
            .zip(values)
            .filter_map(|(key, value)| {
                let v = value.trim();
                (!v.is_empty()).then_some((key.as_str(), v))
            })
            .collect::<BTreeMap<_, _>>();
        if edits.is_empty() {
            return Ok(());
        }
        if edits.iter().any(|(k, v)| !connection::accepts(id, k, v)) {
            return Err(VaultError::Invalid.into());
        }
        let mut next = self.prefs.clone();
        let m = next.monitor(id)?;
        let vault = self.vault.as_ref();
        let mut reroute = false;
        for (k, v) in &edits {
            if connection::destination(id, k)
                && self.changed_destination(id, k, read(vault, id, k)?.as_deref(), Some(v))
            {
                reroute = true;
            }
        }
        let mut changes: Vec<(&str, Option<String>, Option<&str>)> = Vec::new();
        if reroute {
            for key in schema
                .fields
                .iter()
                .filter(|k| connection_key(k) && m.fields.contains(*k))
            {
                changes.push((key, read(vault, id, key)?, None));
            }
            m.fields.retain(|k| !connection_key(k));
        }
        for route in [true, false] {
            for (&key, &value) in edits
                .iter()
                .filter(|(k, _)| connection::destination(id, k) == route)
            {
                let previous = if reroute && connection_key(key) {
                    None
                } else {
                    read(vault, id, key)?
                };
                if previous.as_deref() != Some(value) {
                    changes.push((key, previous, Some(value)));
                }
                m.fields.insert(key.into());
            }
        }
        m.revision = opaque_id()?;
        if !m.validate(id) {
            return Err("Invalid fields".into());
        }
        self.change_connection(id, next, |app, next| {
            let vault = app.vault.as_ref();
            let mut touched = 0;
            let result = (|| -> Result<()> {
                for (key, old, value) in &changes {
                    if read(vault, id, key)? != *old {
                        return Err("Configuration changed".into());
                    }
                    touched += 1;
                    write(vault, id, key, *value)?;
                }
                next.save_after(&app.paths.root, &app.prefs)?;
                Ok(())
            })();
            if let Err(err) = result {
                for (key, old, _) in changes[..touched].iter().rev() {
                    if !read(vault, id, key).is_ok_and(|v| v == *old) {
                        write(vault, id, key, old.as_deref())?;
                    }
                }
                return Err(err);
            }
            Ok(())
        })?;
        if self.services.contains_key(id)
            && let Some(source) = local_source(id)
        {
            self.discover_profile(source, Duration::ZERO);
        }
        self.connection_saved(id);
        Ok(())
    }
}

impl App {
    pub(super) fn connection_saved(&mut self, id: &str) {
        if !self.services.contains_key(id) {
            self.message(
                "저장했습니다. 연결을 누르면 모니터링을 시작합니다.",
                "Saved. Choose Connect to start monitoring.",
            );
        } else if contract::provider(id).is_some_and(|d| d.paid) {
            self.message(
                "저장했습니다. 비용을 확인한 뒤 유료 확인 1회를 선택하세요.",
                "Saved. Review charges before choosing Check once.",
            );
        } else if self.services.get(id).is_some_and(|s| s.busy()) {
            self.message(
                "저장한 연결을 확인하고 있습니다.",
                "Checking the saved connection…",
            );
        } else {
            self.message(
                "저장했습니다. 새로고침으로 연결을 확인하세요.",
                "Saved. Refresh to verify the connection.",
            );
        }
    }
}
