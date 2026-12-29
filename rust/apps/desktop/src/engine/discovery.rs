//! The default login is a live observation, never a saved account. Discovery
//! has no permission to change a tool's login, install a hook or request quota.
use super::*;
use std::path::Path;
mod first_use;

type Lookup = fn(&providers::Request) -> std::result::Result<providers::LocalSignIn, Failure>;

#[derive(Default)]
pub(super) struct LocalProfiles {
    // Only the normal macOS desktop opts in. Fixture runs and offline tools
    // must not use the host's login to complete a synthetic profile.
    pub lookup: Option<Lookup>,
    entries: BTreeMap<String, Entry>,
    pub(super) first_use: Job,
    generation: u64,
}

#[derive(Default)]
struct Entry {
    job: Job,
    generation: u64,
    checked: Option<Instant>,
    identity: Option<providers::Identity>,
    method: Option<providers::CodexSignIn>,
    issue: Option<Failure>,
    has_logs: bool,
    hint: first_use::FolderHint,
    read_once: bool,
    recheck_requested: bool,
    deferred: bool,
    // Only a concurrent first Codex result can lead an untouched list.
    prefer_first: bool,
}

impl Entry {
    fn observe(&mut self, identity: Option<providers::Identity>, sequence: &mut u64) {
        // An old native Save button must not apply to a different sign-in,
        // including a new entry created after disconnecting and reconnecting.
        if self.identity != identity {
            *sequence = sequence.wrapping_add(1);
            self.generation = *sequence;
        }
        self.identity = identity;
        self.method = None;
        self.issue = None;
        self.checked = Some(Instant::now());
    }
}

pub(super) struct Found {
    ticket: Ticket,
    source: Source,
    expected: Option<String>,
    // None is a first session hint. It cannot authenticate anyone. The
    // follow-up identity probe gets a new ticket bound to the new monitor.
    login: Option<std::result::Result<providers::LocalSignIn, Failure>>,
    has_logs: bool,
    hint: first_use::FolderHint,
}

impl LocalProfiles {
    pub fn enabled(&self) -> bool {
        self.lookup.is_some()
    }

    pub fn method(&self, id: &str) -> Option<providers::CodexSignIn> {
        self.entries.get(id)?.method
    }

    pub fn issue(&self, id: &str) -> Option<Failure> {
        self.entries.get(id)?.issue
    }

    pub fn preserve_order(&mut self) {
        if let Some(pending) = self.entries.get_mut("codex") {
            pending.prefer_first = false;
        }
    }

    pub fn forget(&mut self, id: &str) {
        self.entries.remove(id);
    }

    /// A fresh quota request owns the next observation. An older standalone
    /// probe must not be able to clear that newer request when it completes.
    pub fn measuring_default(&mut self, id: &str) {
        if let Some(entry) = self.entries.get_mut(id)
            && entry.job.busy()
        {
            entry.job.cancel();
            entry.checked = None;
        }
    }

    pub fn checking(&self, id: &str) -> bool {
        self.entries.get(id).is_some_and(|e| e.job.busy())
    }

    pub fn checked(&self, id: &str) -> bool {
        self.entries.get(id).is_some_and(|e| e.checked.is_some())
    }

    pub fn incomplete(&self, id: &str) -> bool {
        self.entries.get(id).is_some_and(|e| e.hint.incomplete)
    }

    pub fn available(&self, id: &str) -> bool {
        self.entries.get(id).is_some_and(|entry| {
            entry.identity.is_some() || entry.method.is_some() || entry.has_logs
        })
    }

    pub fn pinnable(&self, id: &str) -> Option<(&providers::Identity, u64)> {
        let entry = self.entries.get(id)?;
        if !entry.hint.real || entry.job.busy() {
            return None;
        }
        Some((entry.identity.as_ref()?, entry.generation))
    }

    pub fn identity(&self, id: &str) -> Option<&providers::Identity> {
        self.entries.get(id)?.identity.as_ref()
    }
}

impl App {
    /// A disconnected provider retains its monitor as an opt-out. Eligibility
    /// to detect a tool is separate from permission to share its readings.
    pub(super) fn may_detect_new(&self, id: &str) -> bool {
        self.can_choose_discovery(id) && !self.prefs.detection_disabled.iter().any(|key| key == id)
    }

    pub(super) fn can_choose_discovery(&self, id: &str) -> bool {
        self.local_profiles.enabled() && self.new_local_source(id) && self.prefs.collects(id)
    }

    pub(super) fn toggle_discovery(&mut self, id: &str) -> Result<()> {
        if !self.can_choose_discovery(id)
            || self.section != Section::Providers
            || self.selected.as_deref() != Some(id)
        {
            return Ok(());
        }
        if self.may_detect_new(id) {
            // Cancel the pending sample before dispatch tries to save. Even
            // a failed save must stop discovery for the rest of this session.
            self.prefs.detection_disabled.push(id.into());
            self.local_profiles.forget(id);
            return Ok(());
        }
        // Re-enabling requires a durable choice before starting a new probe.
        let mut next = self.prefs.clone();
        next.detection_disabled.retain(|key| key != id);
        self.apply_preferences(next)?;
        self.local_profiles.forget(id);
        if let Some(source) = local_source(id) {
            self.discover_profile(source, Duration::ZERO);
        }
        Ok(())
    }

    pub(super) fn can_check_local(&self, id: &str) -> bool {
        self.may_detect_new(id)
            || (self.local_profiles.enabled()
                && self.paths.profile == Profile::Mac
                && local_source(id).is_some()
                && self.services.contains_key(id)
                && self
                    .prefs
                    .monitors
                    .get(id)
                    .is_some_and(|m| !m.paused && m.selected.is_none())
                && (self.prefs.collects(id) || self.prefs.allows_limits(id)))
    }

    /// A connection editor uses the exact monitor scope from when it opened.
    /// Creating a monitor behind that sheet would invalidate the user's edits.
    fn registration_blocked(&self, id: &str) -> bool {
        self.pending.is_some()
            || self.accounts.job.busy()
            || self.mobile.client.is_pairing()
            || self.transfer.showing()
            || self.login_cleanup.busy()
            || matches!(&self.effect,
                Some((_, Response::Connection(target,_) | Response::Setting(target,_,_))) if target == id)
    }

    pub(super) fn resume_registration(&mut self) {
        if !self.local_profiles.enabled() {
            return;
        }
        for source in [Source::Codex, Source::Claude] {
            let id = source.as_str();
            if self
                .local_profiles
                .entries
                .get(id)
                .is_some_and(|entry| entry.deferred)
                && !self.registration_blocked(id)
            {
                self.discover_profile(source, Duration::ZERO);
            }
        }
    }

    pub(super) fn detect_now(&mut self) {
        for source in [Source::Codex, Source::Claude] {
            self.recheck_profile(source);
        }
    }

    /// A user may have switched accounts after a background check read the
    /// previous login. Coalesce repeated refreshes into one fresh observation,
    /// even if the pending result contains a name or finds existing sessions.
    pub(super) fn recheck_profile(&mut self, source: Source) {
        let id = source.as_str();
        let previous = self.local_profiles.checking(id);
        self.discover_profile(source, Duration::ZERO);
        if let Some(entry) = self.local_profiles.entries.get_mut(id)
            && entry.job.busy()
        {
            entry.read_once |= !self.prefs.monitors.contains_key(id);
            entry.recheck_requested |= previous;
        }
    }

    pub(super) fn checking_login(&self, id: &str) -> bool {
        self.local_profiles.checking(id)
            || (local_source(id).is_some()
                && self.local_profiles.enabled()
                && self
                    .prefs
                    .monitors
                    .get(id)
                    .is_some_and(|m| m.selected.is_none())
                && self.services.get(id).is_some_and(|s| s.busy()))
    }

    /// Consume display fields from an already accepted measurement exactly
    /// once. A selected profile is independent of the tool's default sign-in.
    pub(super) fn observed_measurement(
        &mut self,
        id: &str,
        identity: Option<providers::Identity>,
        changed: bool,
    ) {
        let Some(source) = local_source(id) else {
            return;
        };
        if !self.local_profiles.enabled()
            || self.paths.profile != Profile::Mac
            || self
                .prefs
                .monitors
                .get(id)
                .is_none_or(|m| m.paused || m.selected.is_some())
            || self.transfer.showing()
            || self.login_cleanup.busy()
        {
            return;
        }
        let Some(service) = self.services.get(id) else {
            return;
        };
        let entry = self.local_profiles.entries.entry(id.into()).or_default();
        if let providers::MeasuredAccount::Verified(owner) = service.measured_account() {
            if let Some(profile) =
                identity.filter(|i| id == "codex" && &i.scope == owner && service.failure.is_none())
            {
                entry.job.cancel();
                entry.observe(Some(profile), &mut self.local_profiles.generation);
                entry.hint.real = true;
                return;
            }
            if entry.identity.as_ref().is_some_and(|i| &i.scope != owner) {
                entry.identity = None;
                entry.checked = None;
            }
        }
        if changed {
            entry.job.cancel();
            entry.identity = None;
            entry.checked = None;
        }
        if changed || entry.checked.is_none() {
            self.discover_profile(source, Duration::ZERO);
        }
    }

    // On returning from the official tool, a new user may have signed in
    // only seconds ago. Keep established logins on a longer debounce.
    pub(super) fn revisit_profiles(&mut self) {
        for source in [Source::Codex, Source::Claude] {
            let id = source.as_str();
            let seconds = if self.local_profiles.identity(id).is_some()
                || self.local_profiles.method(id).is_some()
            {
                30
            } else {
                5
            };
            self.discover_profile(source, Duration::from_secs(seconds));
        }
    }

    pub(super) fn discover_local(&mut self, interval: Duration) {
        for source in [Source::Codex, Source::Claude] {
            self.discover_profile(source, interval);
        }
    }

    pub(super) fn discover_profile(&mut self, source: Source, interval: Duration) {
        let id = source.as_str();
        let Some(lookup) = self.local_profiles.lookup else {
            return;
        };
        if self.paths.profile != Profile::Mac
            || self.transfer.showing()
            || self.login_cleanup.busy()
        {
            return;
        }
        let monitor = self.prefs.monitors.get(id);
        // Disconnect leaves the monitor in preferences as an explicit opt-out.
        if (monitor.is_none() && !self.may_detect_new(id))
            || monitor.is_some_and(|m| m.paused || !self.services.contains_key(id))
            || (!self.prefs.collects(id) && !self.prefs.allows_limits(id))
        {
            self.local_profiles.forget(id);
            return;
        }
        let pinned = monitor.is_some_and(|m| m.selected.is_some());
        if pinned && !(self.accounts.visible && self.accounts.owner.as_deref() == Some(id)) {
            return;
        }
        // A cold CLI may need seconds to answer. Session files alone are
        // enough to start indexing, except when setup needs further review.
        let sessions_first = source == Source::Codex
            && monitor.is_none()
            && !self.prefs.mobile_paired
            && !self.registration_blocked(id);
        let entry = self.local_profiles.entries.entry(id.into()).or_default();
        if entry.job.busy() || entry.checked.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        // A normal Codex quota check already reads the default identity
        // before and after the quota. Fall back to a separate profile check
        // when the accepted result has no usable identity.
        if !pinned && self.services.get(id).is_some_and(|s| s.busy()) {
            entry.checked = None;
            return;
        }
        entry.deferred = false;
        entry.recheck_requested = false;
        entry.prefer_first = false;
        let expected = monitor.map(|m| m.scope());
        let search = expected
            .is_none()
            .then(|| entry.hint.search_budget(interval));
        let custom = id == "codex" && monitor.is_some_and(|m| m.fields.contains("codex_path"));
        let ticket = entry.job.begin();
        let paths = self.paths.clone();
        let post = self.post.clone();
        let vault = self.vault.clone();
        if !self.network.submit(move || {
            if !ticket.active() {
                return;
            }
            let found = first_use::Evidence::inspect(&paths, source, search, &ticket);
            let login = (!(sessions_first && found.has_logs)).then(|| {
                if !found.can_check() {
                    return Err(if found.absent {
                        Failure::NeedsAuth
                    } else {
                        Failure::Unavailable
                    });
                }
                if !ticket.active() {
                    return Err(Failure::Cancelled);
                }
                let mut request = providers::Request::new(id, Profile::Mac, &paths.root);
                request.cancelled = ticket.cancelled();
                if custom {
                    request.config.insert(
                        "codex_path".into(),
                        vault
                            .load(id, "codex_path")
                            .map_err(|_| Failure::Unavailable)?,
                    );
                }
                coderim_runtime::accounts::select_folder(
                    &mut request,
                    found.folder,
                    found.default_folder,
                )?;
                lookup(&request)
            });
            if ticket.active() {
                post.send(Completed::Detected(Found {
                    ticket,
                    source,
                    expected,
                    login,
                    has_logs: found.has_logs,
                    hint: found.hint,
                }));
            }
        }) {
            entry.job.cancel();
        }
    }

    /// Default-tool sign-in may change without a CodeRim switch. Keep the
    /// device timeline but retire all work tied to a different account. A
    /// failed or timed out probe alone is not evidence of an account change.
    fn retire_previous_login(&mut self, id: &str, changed: bool, signed_out: bool) -> Result<()> {
        let Some(monitor) = self.prefs.monitors.get(id) else {
            return Ok(());
        };
        if monitor.selected.is_some() {
            return Ok(());
        }
        let Some(service) = self.services.get_mut(id) else {
            return Ok(());
        };
        let current = self.local_profiles.identity(id).map(|i| &i.scope);
        let different = match service.measured_account() {
            providers::MeasuredAccount::Verified(owner) => {
                signed_out || current.is_some_and(|s| s != owner)
            }
            // A signed-out profile and quota without identity metadata both
            // look like NeedsAuth to a standalone probe. Anonymous readings
            // never prove account continuity or ownership of history.
            providers::MeasuredAccount::Unknown => changed && !signed_out,
            providers::MeasuredAccount::Unreported => {
                changed || (signed_out && service.account.is_some())
            }
        };
        let history_mismatch = monitor
            .profile_binding
            .as_ref()
            .is_some_and(|bound| signed_out || current.is_some_and(|s| s != bound));
        if different {
            service.clear_limits(&mut self.alerts);
        } else if history_mismatch && (service.account.is_some() || service.account_job.busy()) {
            service.account = None;
            service.account_job.cancel();
        } else {
            return Ok(());
        }
        if id == "codex" {
            self.profile_retry = None;
        }
        self.notice = None;
        self.reset_activity();
        self.mobile.invalidate();
        self.save_outputs(true)
    }

    pub(super) fn detected(&mut self, found: Found) -> Result<()> {
        let Found {
            ticket,
            source,
            expected,
            login,
            has_logs,
            hint,
        } = found;
        let id = source.as_str();
        let Some(entry) = self.local_profiles.entries.get_mut(id) else {
            return Ok(());
        };
        if !entry.job.complete(&ticket)
            || self.transfer.showing()
            || self.login_cleanup.busy()
            || self.prefs.monitors.get(id).map(|m| m.scope()) != expected
            || self
                .prefs
                .monitors
                .get(id)
                .is_some_and(|m| m.paused || !self.services.contains_key(id))
        {
            return Ok(());
        }
        if std::mem::take(&mut entry.recheck_requested) {
            // Do not display the stale result even briefly, link its account,
            // or retire a valid quota using an obsolete sign-out event.
            self.discover_profile(source, Duration::ZERO);
            return Ok(());
        }
        let Some(login) = login else {
            let read_once = entry.read_once;
            let prefer_first = entry.prefer_first;
            if !self.may_detect_new(id) || !has_logs {
                return Ok(());
            }
            if self.prefs.mobile_paired || self.registration_blocked(id) {
                // A sheet or a pairing can start after the hint was sampled.
                // Re-evaluate both forms of evidence under the current rules.
                self.discover_profile(source, Duration::ZERO);
                return Ok(());
            }
            let registered = self.register_detected(source, read_once, prefer_first);
            if self.services.contains_key(id) {
                self.discover_profile(source, Duration::ZERO);
            } else if let Some(entry) = self.local_profiles.entries.get_mut(id) {
                // Registration failed before a login check could start. Show
                // the completed session hint for review, without a saved
                // monitor, a stale identity or a pending manual scan.
                entry.observe(None, &mut self.local_profiles.generation);
                entry.has_logs = has_logs;
                entry.hint = hint;
                entry.read_once = false;
                entry.prefer_first = false;
            }
            return registered;
        };
        // A method without an identity still enables local history. Like a
        // sign-out it cannot preserve a previous named account's history.
        let issue = login.as_ref().err().copied();
        let (identity, method, signed_out) = match login {
            Ok(providers::LocalSignIn::Account(account)) => (Some(account), None, false),
            Ok(providers::LocalSignIn::Method(method)) => (None, Some(method), true),
            Err(reason) => (None, None, reason == Failure::NeedsAuth),
        };
        let changed = entry.identity.as_ref().is_some_and(|previous| {
            signed_out
                || identity
                    .as_ref()
                    .is_some_and(|now| now.scope != previous.scope)
        });
        entry.observe(identity, &mut self.local_profiles.generation);
        entry.method = method;
        entry.issue = issue;
        entry.has_logs = has_logs;
        entry.hint = hint;
        let read_once = std::mem::take(&mut entry.read_once);
        let prefer_first = std::mem::take(&mut entry.prefer_first);
        if expected.is_some() {
            return self.retire_previous_login(id, changed, signed_out);
        }
        if !self.local_profiles.available(id) {
            return Ok(());
        }
        if !self.may_detect_new(id) || self.prefs.mobile_paired {
            return Ok(());
        }
        if self.registration_blocked(id) {
            let entry = self.local_profiles.entries.get_mut(id).unwrap();
            entry.checked = None;
            entry.deferred = true;
            entry.read_once = read_once;
            return Ok(());
        }
        self.register_detected(source, read_once, prefer_first)
    }

    fn register_detected(
        &mut self,
        source: Source,
        read_once: bool,
        prefer_first: bool,
    ) -> Result<()> {
        let id = source.as_str();
        // Detecting a local login is not consent to account-wide history,
        // remote quota requests or sharing it with a paired device.
        let mut next = self.prefs.clone();
        // A Codex probe in the same first-run batch may finish after
        // Claude. A later probe must never inherit that preference.
        let awaiting_codex = source == Source::Claude
            && next.ordered.is_empty()
            && self.local_profiles.checking("codex")
            && self.section != Section::Usage;
        let codex_first = source == Source::Codex
            && prefer_first
            && next.ordered.as_slice() == ["claude"]
            && next.usage_provider.is_none()
            && self.section != Section::Usage;
        next.connect(id)?;
        if codex_first {
            next.ordered.swap(0, 1);
        }
        if next.allows_limits(id) {
            next.limits_disabled.push(id.into());
        }
        let service = Service::new(id, &next.monitors[id].scope(), self.paths.profile)
            .ok_or("Unknown local service")?;
        self.apply_preferences(next)?;
        if awaiting_codex && let Some(codex) = self.local_profiles.entries.get_mut("codex") {
            codex.prefer_first = true;
        }
        self.services.insert(id.into(), service);
        if !self.services.contains_key(self.source.as_str()) || codex_first {
            self.source = source;
        }
        self.configure_watches();
        self.schedule_activity(true);
        if self.prefs.cadence != Cadence::Manual || read_once {
            self.local(id, jobs::Operation::Scan);
        }
        self.publish()
    }
}
