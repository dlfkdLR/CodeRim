use super::*;
use analytics::Range;
use coderim_domain::periods::Period;
use coderim_presentation::{Controls, RingStyle};
use coderim_storage::Dimension;
use jobs::Operation;

const PROJECT: &str = "https://github.com/dlfkdLR/CodeRim";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Registration {
    Connect,
    DeviceOnly,
    Picker,
}

/// Derived files may fail independently of preferences. Always try to save
/// a revocation and clear both outputs before reporting an export error.
enum Publication {
    Unchanged,
    Retry,
    Snapshot,
    Limits { refresh: Option<String> },
}

impl App {
    pub(super) fn dispatch(&mut self, action: Action) -> Result<()> {
        // Retire stale serials before another command can reconnect the same
        // provider or restore the same preference values.
        self.retire_limit_alerts();
        // Once Usage has shown a service, keep it and its filters together
        // even if another startup probe finishes after the user navigates away.
        if self.section == Section::Usage && self.services.contains_key(self.source.as_str()) {
            self.local_profiles.preserve_order();
        }
        // A queued refresh must not dismiss an inline profile review.
        // Other prompts, including one-use billing approval, still expire
        // on a refresh so they cannot authorize a later request.
        if self.paths.profile == Profile::Mac
            && self.accounts.visible
            && matches!(
                self.pending,
                Some(Pending::RemoveAccount(..) | Pending::OpenTool(_))
            )
            && (action == Action::Refresh
                || matches!(&action, Action::Command(key)
                if matches!(key.split('/').next(), Some(
                    "ring-refresh" | "usage-refresh" | "detect-local"
                    | "account-detect" | "retry" | "history-refresh"
                ))))
        {
            return Ok(());
        }
        // An obsolete or duplicated notification click must not dismiss a
        // confirmation or cancel a newer focus request while it is in flight.
        if let Action::FocusSession(serial) = &action
            && (!self.has_focus_target(*serial)
                || self.pending.is_some()
                || self.transfer.showing()
                || self.signin.job.busy()
                || self.mobile.client.is_pairing()
                || self
                    .effect
                    .as_ref()
                    .is_some_and(|(request, _)| request.effect != Effect::ShowSettings))
        {
            return Ok(());
        }
        if let Action::OpenLimitAlert(serial) = &action
            && (self.accounts.visible || !self.limit_links.contains_key(serial))
        {
            return Ok(());
        }
        // URL and notification events cannot dismiss an in-flight prompt
        // or interrupt a reviewed operation, sign-in or phone pairing.
        if matches!(action, Action::OpenWidget(_) | Action::OpenLimitAlert(_))
            && (self.paths.profile != Profile::Mac
                || self.pending.is_some()
                || self
                    .effect
                    .as_ref()
                    .is_some_and(|(r, _)| r.effect != Effect::ShowSettings)
                || self.signin.job.busy()
                || self.mobile.client.is_pairing()
                || self.transfer.showing())
        {
            return Ok(());
        }
        // Read-only OS observations must not dismiss a sheet, replace a
        // pending focus request or cancel a provider sign-in.
        if let Action::SystemStatus(status) = &action {
            if self.paths.profile == Profile::Mac && !self.transfer.showing() {
                self.sync_calendar(Timestamp::now(), TimeZone::system());
                // The native host reports status on foreground activation.
                // Recheck sign-ins without routing away from the current page,
                // clearing the search field, or requesting account limits.
                if self.prefs.cadence != Cadence::Manual {
                    self.revisit_profiles();
                }
                self.inspection.notifications = status.notifications;
                self.automatic_updates = status.automatic_updates;
                if let Some(enabled) = status.login {
                    self.login_pending = status.needs_approval;
                    if self.prefs.launch_at_login != enabled {
                        let mut next = self.prefs.clone();
                        next.launch_at_login = enabled;
                        self.apply_preferences(next)?;
                    }
                }
            }
            return Ok(());
        }
        if self.transfer.showing()
            && matches!(&action, Action::Command(key) if key.starts_with("rebuild/"))
        {
            self.banner = self
                .rebuild_message(diagnostics::Rebuild::Transferring)
                .to_owned();
            return Ok(());
        }
        if self.transfer.interrupted {
            return Ok(());
        }
        if action == Action::Background {
            if let Ok(event) = self.results.try_recv() {
                self.complete(event)?;
            }
            return Ok(());
        }
        if let Action::Reply(serial, _) = &action
            && self
                .effect
                .as_ref()
                .is_none_or(|(r, _)| r.serial != *serial)
        {
            return Ok(());
        }
        if !matches!(action, Action::Reply(..) | Action::Wake) {
            self.launch_job.cancel();
            if matches!(
                self.effect,
                Some((
                    _,
                    Response::Setting(..)
                        | Response::Connection(..)
                        | Response::Folder(_)
                        | Response::Browser(..)
                        | Response::Session(_)
                ))
            ) {
                self.effect = None;
            }
        }
        if self.signin.job.busy() && !matches!(action, Action::Reply(..) | Action::Wake) {
            self.cancel_sign_in();
        }
        if self.transfer.showing() {
            match action {
                Action::Command(id) if id == "import-apply" || id == "import-cancel" => {
                    return self.transfer_action(&id);
                }
                _ => return Ok(()),
            }
        }
        if matches!(
            action,
            Action::SelectProvider(_)
                | Action::OpenSection(_)
                | Action::Disconnect(_)
                | Action::OpenAccounts(_)
        ) {
            self.usage.expanded_limits.clear();
        }
        let previous = self.prefs.clone();
        let mut projection = Publication::Unchanged;
        if matches!(
            action,
            Action::OpenSection(_)
                | Action::OpenWidget(_)
                | Action::OpenLimitAlert(_)
                | Action::OpenAccounts(_)
                | Action::Connect(_)
                | Action::Search(_)
                | Action::SelectProvider(_)
                | Action::Disconnect(_)
        ) {
            self.accounts = accounts::List::default();
        }
        self.banner.clear();
        if !matches!(action,Action::Command(ref id) if id=="confirm") {
            self.pending = None;
        }
        match action {
            Action::OpenWidget(route) => self.open_widget(route),
            Action::OpenLimitAlert(serial) => self.open_limit_alert(serial),
            Action::OpenSection(section) => {
                if matches!(
                    section,
                    Section::General | Section::Providers | Section::Usage
                ) {
                    self.revisit_profiles();
                }
                if section == Section::Diagnostics && self.paths.profile == Profile::Mac {
                    let inspect = match self.section {
                        Section::Providers if self.expanded_settings.contains("storage") => {
                            self.selected.as_deref().filter(|id| {
                                local_source(id).is_some() && self.services.contains_key(*id)
                            })
                        }
                        Section::Usage => self
                            .services
                            .get(self.source.as_str())
                            .filter(|s| self.source_needs_access(&s.provider))
                            .map(|_| self.source.as_str()),
                        _ => None,
                    };
                    if let Some(id) = inspect {
                        self.inspection.expanded.insert(id.into());
                    }
                }
                let parent = self.catalog.parent.take().unwrap_or(Section::Providers);
                self.catalog.focus_history = false;
                let back = self.section == Section::Providers
                    && self.selected.is_some()
                    && section == parent;
                #[cfg(target_os = "macos")]
                if section == Section::Notch {
                    self.chimes = coderim_macos::chime::names(&self.paths.home);
                }
                self.section = section;
                self.selected = None;
                self.search = if back {
                    std::mem::take(&mut self.provider_search)
                } else {
                    self.provider_search.clear();
                    String::new()
                };
                if !(back && section == Section::Usage) {
                    self.selection.search.clear();
                    self.usage.clear_search();
                }
                self.analyze();
            }
            Action::FocusSession(serial) => self.focus_session(serial),
            Action::OpenAccounts(id) if self.paths.profile == Profile::Mac => {
                self.open_accounts(&id)
            }
            Action::OpenAccounts(id) if contract::provider(&id).is_some() => {
                if self.section == Section::Providers && self.selected.is_none() {
                    self.provider_search = std::mem::take(&mut self.search);
                }
                self.section = Section::Providers;
                self.selected = Some(id);
                self.search.clear();
                self.invalidate_query();
                self.account_action("accounts", "")?;
                self.request(Effect::ShowSettings, Response::Native);
            }
            Action::SelectProvider(id) if contract::provider(&id).is_some() => {
                self.open_provider(id);
            }
            Action::Search(needle)
                if self.section == Section::Providers
                    || (self.section == Section::General && self.paths.profile == Profile::Mac)
                    || (self.section == Section::Usage && self.prefs.show_detail) =>
            {
                self.activity.page = 0;
                let query = coderim_presentation::search_query(&needle);
                if self.section == Section::General {
                    self.search = query;
                } else if self.section == Section::Providers {
                    self.search = query;
                    self.selected = None;
                } else if self.paths.profile == Profile::Mac {
                    self.usage_search(query);
                } else {
                    self.search = query;
                    self.usage.current.reset_results();
                    if !self.search.is_empty() && self.usage.current.detail.is_none() {
                        self.usage.switch(usage::Tab::Analytics);
                    }
                    self.selection.search.clone_from(&self.search);
                    self.analyze();
                }
            }
            Action::ToggleAlerts => self.prefs.thresholds = !self.prefs.thresholds,
            Action::ToggleVisible => self.prefs.visible = !self.prefs.visible,
            Action::ToggleHover => self.prefs.hover = !self.prefs.hover,
            Action::SetEdge(value) => self.prefs.edge = value,
            Action::SetOffset(value) if value.is_finite() => {
                self.prefs.offset = value.clamp(-1., 1.);
                self.prefs.macos_offset_points = None;
                self.prefs.windows_position.offset_dip = None;
            }
            Action::SetMacOffset(points)
                if self.paths.profile == Profile::Mac && points.is_finite() =>
            {
                self.prefs.macos_offset_points = Some(points);
            }
            Action::SetWindowsPosition(position)
                if self.paths.profile == Profile::Windows && position.valid() =>
            {
                self.prefs.windows_position = position;
            }
            Action::SetSize(value) => self.prefs.size = value,
            Action::Connect(id) => self.register(&id, Registration::Connect)?,
            Action::Disconnect(id) => projection = self.disconnect(&id)?,
            Action::Command(command) => projection = self.command(&command)?,
            Action::CheckUpdates => self.request(Effect::CheckUpdates, Response::Native),
            Action::Reply(serial, reply) => self.response(serial, reply)?,
            Action::Wake | Action::Refresh => {
                let changed = self.queue_calendar(Timestamp::now(), TimeZone::system());
                if !changed && action == Action::Wake && self.analysis.is_some() {
                    self.analyze();
                }
                self.schedule();
                self.configure_watches();
                let reason = if action == Action::Wake {
                    Reason::Wake
                } else {
                    Reason::User
                };
                self.refresh_all(reason);
                projection = Publication::Retry;
                self.start_calendar_reads();
            }
            _ => {}
        }
        if self.prefs.show_sessions != previous.show_sessions {
            self.reset_activity();
            self.mobile.invalidate();
        }
        self.schedule_activity(false);
        let saved = if self.prefs != previous {
            self.retire_limit_alerts();
            self.prefs.save_user_change(&self.paths.root, &previous)
        } else {
            Ok(())
        };
        let published = match projection {
            Publication::Unchanged => Ok(()),
            Publication::Retry => self.retry_writes(),
            Publication::Snapshot => self.publish(),
            Publication::Limits { refresh } => {
                let result = self.save_outputs(true);
                if let Some(id) = refresh
                    && saved.is_ok()
                    && result.is_ok()
                {
                    self.refresh(&id, Reason::User);
                }
                result
            }
        };
        saved?;
        self.resume_registration();
        published
    }

    /// Persist consent before scheduling work that relies on it. A stale
    /// preference set must not grant a new request even for this process.
    pub(super) fn apply_preferences(&mut self, next: Settings) -> Result<()> {
        next.save_after(&self.paths.root, &self.prefs)?;
        self.prefs = next;
        Ok(())
    }

    fn open_provider(&mut self, id: String) {
        if let Some(source) = local_source(&id) {
            self.discover_profile(source, Duration::from_secs(15));
        }
        if self.selected.as_deref() != Some(&id) {
            self.expanded_settings
                .retain(|key| matches!(key.as_str(), "phone" | "display" | "advanced"));
        }
        self.catalog.parent = (self.paths.profile == Profile::Mac
            && matches!(
                self.section,
                Section::Usage | Section::General | Section::Notch | Section::Diagnostics
            ))
        .then_some(self.section);
        self.catalog.focus_history = self.focus_history_settings(&id);
        if self.catalog.parent.is_some()
            || (self.section == Section::Providers && self.selected.is_none())
        {
            self.provider_search = std::mem::take(&mut self.search);
        }
        self.section = Section::Providers;
        self.selected = Some(id);
        self.search.clear();
        self.invalidate_query();
    }

    fn register(&mut self, id: &str, route: Registration) -> Result<()> {
        let mut next = self.prefs.clone();
        next.connect(id)?;
        // The picker has a single Add action. On a first connection it
        // matches automatic setup. Reconnecting keeps the reviewed choices.
        if (route == Registration::DeviceOnly
            || route == Registration::Picker && self.new_local_source(id))
            && next.allows_limits(id)
        {
            next.limits_disabled.push(id.into());
        }
        self.apply_preferences(next)?;
        self.resolve_profile(id);
        let monitor = &self.prefs.monitors[id];
        if !self.services.contains_key(id) {
            let service =
                Service::new(id, &monitor.scope(), self.paths.profile).ok_or("Unknown provider")?;
            self.services.insert(id.into(), service);
        }
        if let Some(source) = local_source(id)
            && source != self.source
            && (route != Registration::Picker || !self.services.contains_key(self.source.as_str()))
        {
            self.select_source(source);
        }
        if route != Registration::Picker {
            self.selected = Some(id.into());
        }
        if self.usage.failed_add.as_deref() == Some(id) {
            self.usage.failed_add = None;
        }
        self.configure_watches();
        self.local_profiles.forget(id);
        self.refresh(id, Reason::User);
        Ok(())
    }

    fn select_source(&mut self, source: Source) {
        let tab = self.usage.current.tab;
        self.usage.reset();
        self.usage.current.tab = tab;
        self.source = source;
        self.selection = Selection::default();
        if self.section == Section::Usage {
            self.search.clear();
        }
        self.analyze();
    }

    fn disconnect(&mut self, id: &str) -> Result<Publication> {
        self.local_profiles.forget(id);
        if let Some(mut service) = self.services.remove(id) {
            service.invalidate("", &mut self.alerts);
            self.prefs.disconnect(id)?;
            self.inspection.expanded.remove(id);
            self.profile_roots.remove(id);
            self.catalog.names.remove(id);
            self.catalog.reports.remove(id);
            self.stats.remove(id);
            self.reset_activity();
            self.failed.remove(id);
            if self.source.as_str() == id {
                self.usage.reset();
                if self.catalog.parent == Some(Section::Usage) {
                    self.provider_search.clear();
                }
                self.source = self
                    .prefs
                    .ordered
                    .iter()
                    .find_map(|key| local_source(key))
                    .unwrap_or(Source::Codex);
                self.selection = Selection::default();
                if self.section == Section::Usage {
                    self.search.clear();
                }
            }
            self.analyze();
            self.mobile.invalidate();
            self.configure_watches();
            self.message(
                "모니터링을 중지했습니다. 로그인과 로컬 기록은 유지됩니다.",
                "Monitoring stopped. Your login and local history are preserved.",
            );
            return Ok(Publication::Limits { refresh: None });
        }
        Ok(Publication::Unchanged)
    }

    fn response(&mut self, serial: u64, reply: Reply) -> Result<()> {
        if self.effect.as_ref().is_none_or(|(r, _)| r.serial != serial) {
            return Ok(());
        }
        let Some((_, purpose)) = self.effect.take() else {
            return Ok(());
        };
        // Saving a CLI path can create the monitor before the first Connect.
        // That setting alone must not make Add look like a quota opt-in.
        let initial_setup = match &purpose {
            Response::Connection(id, None) | Response::Setting(id, _, None)
                if self.new_local_source(id) =>
            {
                Some(id.clone())
            }
            _ => None,
        };
        match (purpose, reply) {
            (Response::Browser(generation, intent), value) => {
                self.browser_reply(generation, intent, value)
            }
            (Response::SignIn, Reply::Success) => {}
            (Response::SignIn, _) => {
                self.cancel_sign_in();
                self.message(
                    "로그인 페이지를 열 수 없습니다.",
                    "Could not open the sign-in page.",
                );
            }
            (Response::Import, Reply::Text(dir)) => self.begin_preview(PathBuf::from(dir.trim())),
            (Response::Folder(id), Reply::Text(text))
                if self.accounts.owner.as_ref() == Some(&id) =>
            {
                self.probe_account(
                    id,
                    PathBuf::from(text.trim()),
                    false,
                    accounts::Work::Save(None),
                )?;
            }
            (Response::Qr, Reply::Cancel | Reply::Failed) => self.cancel_pairing(),
            (target @ (Response::Computer | Response::Relay), Reply::Text(value)) => {
                self.phone_input(target, &value)?;
            }
            (Response::Session(target), reply) => self.focus_response(*target, reply),
            (Response::Login(enabled), Reply::Success) => {
                self.login_pending = false;
                self.prefs.launch_at_login = enabled;
            }
            (Response::Connection(id, scope), Reply::Fields(values))
                if self.selected.as_ref() == Some(&id)
                    && self.section == Section::Providers
                    && self.prefs.monitors.get(&id).map(|m| m.scope()) == scope =>
            {
                if self.save_connection(&id, &values).is_err() {
                    self.message(
                        "입력 형식과 보관소 권한을 확인한 뒤 다시 시도하세요.",
                        "Check the fields and credential store permissions, then try again.",
                    );
                }
            }
            (Response::Setting(id, key, scope), Reply::Text(text))
                if self.selected.as_deref() == Some(&id)
                    && self.section == Section::Providers
                    && self.prefs.monitors.get(&id).map(|m| m.scope()) == scope =>
            {
                let value = text.trim();
                if !value.is_empty() {
                    if !providers::connection::accepts(&id, &key, value) {
                        if id == "windsurf" {
                            self.message(
                                "계정과 조직 정보가 있는 한 줄 JSON을 확인하세요. 변경 사항은 저장되지 않았습니다.",
                                "Check the single-line account JSON including organization details. Nothing was changed.",
                            );
                        } else {
                            self.message(
                                "입력 형식이나 연결 대상을 확인하세요. 변경 사항은 저장되지 않았습니다.",
                                "Check the input format or destination. Nothing was changed.",
                            );
                        }
                    } else if self.update_field(&id, &key, Some(value))? {
                        self.connection_reset();
                    } else {
                        if self.paths.profile == Profile::Mac {
                            self.connection_saved(&id);
                        } else {
                            self.message(
                                "OS 보관소에 저장했습니다.",
                                "Saved to the OS credential store.",
                            );
                        }
                    }
                }
            }
            (Response::Login(true), Reply::NeedsApproval) => {
                self.login_pending = true;
                self.message(
                    "시스템 설정의 로그인 항목에서 CodeRim을 허용하세요.",
                    "Allow CodeRim in System Settings → Login Items.",
                );
            }
            (_, Reply::NeedsApproval) => self.message(
                "시스템 설정의 로그인 항목 또는 시작 앱에서 승인하세요.",
                "Approve the app in Login Items or Startup Apps.",
            ),
            (_, Reply::Failed) => self.message(
                "시스템에서 요청을 처리하지 못했습니다.",
                "The system could not complete this request.",
            ),
            _ => {}
        }
        if let Some(id) = initial_setup
            && self.prefs.monitors.contains_key(&id)
            && self.prefs.allows_limits(&id)
        {
            let mut next = self.prefs.clone();
            next.limits_disabled.push(id);
            self.apply_preferences(next)?;
        }
        Ok(())
    }

    fn command(&mut self, id: &str) -> Result<Publication> {
        let prefs = &mut self.prefs;
        match id {
            cmd if cmd == "import" || cmd.starts_with("import-") => self.transfer_action(cmd)?,
            cmd if cmd.starts_with("phone-") => self.phone_action(cmd)?,
            "focus-retry" | "focus-usage" => self.retry_focus(id == "focus-usage"),
            "debug-log" => self.toggle_logging()?,
            "open-log" => self.reveal_diagnostics()?,
            "retry-exports"
                if self.section == Section::Diagnostics && self.pending_writes.any() =>
            {
                return Ok(Publication::Retry);
            }
            "language" => prefs.ko = !prefs.ko,
            "notch-all" if self.paths.profile == Profile::Mac => {
                let mut next = prefs.clone();
                next.notch_providers = None;
                self.apply_preferences(next)?;
            }
            "detect-local" if self.paths.profile == Profile::Mac => self.detect_now(),
            "login-settings" if self.paths.profile == Profile::Mac && self.login_pending => self
                .request(
                    Effect::Open(
                        "x-apple.systempreferences:com.apple.LoginItems-Settings.extension".into(),
                    ),
                    Response::Native,
                ),
            "notification-settings" if self.paths.profile == Profile::Mac => self.request(
                Effect::Open(
                    "x-apple.systempreferences:com.apple.Notifications-Settings.extension".into(),
                ),
                Response::Native,
            ),
            "login" => {
                let target = !prefs.launch_at_login;
                self.request(Effect::LoginItem(target), Response::Login(target));
            }
            "cadence" => {
                let mut next = prefs.clone();
                next.cadence = next.cadence.next();
                self.apply_preferences(next)?;
                self.schedule();
                self.configure_watches();
            }
            "week" => {
                prefs.week = if prefs.week == WeekStart::Monday {
                    WeekStart::Sunday
                } else {
                    WeekStart::Monday
                };
                self.reproject();
            }
            "compact" => prefs.compact = !prefs.compact,
            "cached" => prefs.cached = !prefs.cached,
            "time" => {
                prefs.show_time = !prefs.show_time;
                if self.paths.profile == Profile::Mac {
                    if !prefs.show_time {
                        self.usage.reset();
                        self.reset_usage_filters();
                    }
                    self.analyze();
                }
            }
            "motion" => prefs.reduce_motion = !prefs.reduce_motion,
            "completion-peek" => prefs.peek_on_completion = !prefs.peek_on_completion,
            "completion" | "completion-banners"
                if id == "completion" || self.paths.profile == Profile::Mac =>
            {
                let enabled = if id == "completion" {
                    &mut prefs.completion
                } else {
                    &mut prefs.completion_banners
                };
                *enabled = !*enabled;
                if !*enabled {
                    self.retire_jumps();
                }
            }
            #[cfg(target_os = "macos")]
            "waiting-chime" | "finished-chime" if self.paths.profile == Profile::Mac => {
                let name = if id == "waiting-chime" {
                    &mut prefs.waiting_chime
                } else {
                    &mut prefs.finished_chime
                };
                if let Some(next) = coderim_macos::chime::next(&self.paths.home, name) {
                    name.clone_from(&next);
                    self.request(Effect::PreviewChime(next), Response::Native);
                }
            }
            "sound" => prefs.play_sound = !prefs.play_sound,
            "child-sound" => prefs.child_sound = !prefs.child_sound,
            "unknown" => prefs.show_unknown = !prefs.show_unknown,
            "activity-tokens" => prefs.show_activity_tokens = !prefs.show_activity_tokens,
            "duration" => prefs.show_duration = !prefs.show_duration,
            "remaining" => prefs.remaining = !prefs.remaining,
            "pace" => prefs.pace = !prefs.pace,
            "folded-arcs" if self.paths.profile == Profile::Mac => {
                prefs.folded_arcs = !prefs.folded_arcs
            }
            "resets" if self.paths.profile == Profile::Mac => {
                let relative = prefs.automatic_resets;
                prefs.automatic_resets = !relative && !prefs.relative_resets;
                prefs.relative_resets = relative;
            }
            "resets" => prefs.relative_resets = !prefs.relative_resets,
            "placement" => {
                prefs.controls = match prefs.controls {
                    Controls::Automatic => Controls::Leading,
                    Controls::Leading => Controls::Trailing,
                    Controls::Trailing => Controls::Automatic,
                }
            }
            "style" => {
                prefs.style = match prefs.style {
                    RingStyle::Usage => RingStyle::Fixed,
                    RingStyle::Fixed => RingStyle::Gradient,
                    RingStyle::Gradient => RingStyle::Usage,
                }
            }
            "accent" if prefs.style != RingStyle::Gradient => prefs.accent = prefs.accent.next(),
            "palette" if prefs.style == RingStyle::Gradient => {
                prefs.gradient = prefs.gradient.next()
            }
            "gradient" => prefs.animate_gradient = !prefs.animate_gradient,
            "detail" => {
                self.usage.reset();
                prefs.show_detail = !prefs.show_detail;
                if !prefs.show_detail {
                    self.selection = Selection::default();
                    self.activity.show_chats = false;
                    self.activity.page = 0;
                    if self.section == Section::Usage {
                        self.search.clear();
                    }
                }
                self.analyze();
            }
            "projects" | "sessions" | "agents" => {
                let (flag, dim) = match id {
                    "projects" => (&mut prefs.show_projects, Dimension::Project),
                    "sessions" => (&mut prefs.show_sessions, Dimension::Session),
                    _ => (&mut prefs.show_agents, Dimension::Role),
                };
                *flag = !*flag;
                if !*flag {
                    self.usage.reset();
                    if self.paths.profile == Profile::Mac {
                        self.reset_usage_filters();
                    } else if matches!(dim, Dimension::Project | Dimension::Session) {
                        self.selection = Selection {
                            range: self.selection.range,
                            ..Selection::default()
                        };
                        if self.section == Section::Usage {
                            self.search.clear();
                        }
                    } else if self.selection.dimension == dim {
                        self.selection.dimension = Dimension::Model;
                    }
                    if matches!(dim, Dimension::Project | Dimension::Session) {
                        self.activity.page = 0;
                        if dim == Dimension::Session {
                            self.activity.show_chats = false;
                        }
                    }
                }
                self.analyze();
            }
            "images" => prefs.show_images = !prefs.show_images,
            "cost" => prefs.show_cost = !prefs.show_cost,
            "extra" => {
                self.usage.expanded_limits.clear();
                prefs.show_extra = !prefs.show_extra;
            }
            "credits" => prefs.show_credits = !prefs.show_credits,
            "claude-hook" => self.hook(true, false),
            "claude-replace" => self.pending = Some(Pending::ReplaceHook),
            "claude-remove" => self.pending = Some(Pending::RemoveHook),
            "cli" => self.install_cli()?,
            "chats"
                if prefs.show_sessions
                    && prefs.show_detail
                    && self.source == Source::Codex
                    && self.section == Section::Usage =>
            {
                self.activity.show_chats = !self.activity.show_chats;
                self.activity.page = 0;
                self.schedule_activity(true);
            }
            "detail-next" => self.detail_page = self.detail_page.saturating_add(1),
            "detail-prev" => self.detail_page = self.detail_page.saturating_sub(1),
            "chats-next" => self.activity.page = self.activity.page.saturating_add(1),
            "chats-prev" => self.activity.page = self.activity.page.saturating_sub(1),
            "confirm" => self.confirm()?,
            "cancel" => self.pending = None,
            "project" | "licenses" | "releases" => {
                let path = match id {
                    "licenses" => "/blob/main/LICENSE",
                    "releases" => "/releases",
                    _ => "",
                };
                self.request(Effect::Open(format!("{PROJECT}{path}")), Response::Native);
            }
            _ => {
                let (cmd, arg) = id.split_once('/').unwrap_or((id, ""));
                match cmd {
                    "notch-provider" | "notch-hide"
                        if self.paths.profile == Profile::Mac
                            && self.services.contains_key(arg) =>
                    {
                        if cmd == "notch-hide" && !prefs.shows_in_notch(arg) {
                            return Ok(Publication::Unchanged);
                        }
                        let mut next = prefs.clone();
                        next.toggle_notch_provider(arg);
                        self.apply_preferences(next)?;
                        // An existing completion peek must not jump to a hidden service.
                        self.activity.expand = None;
                    }
                    "ring-refresh" => self.refresh_ring(arg),
                    "usage-refresh"
                        if self.paths.profile == Profile::Mac
                            && self.section == Section::Usage
                            && self.source.as_str() == arg
                            && self.services.get(arg).is_some_and(|s| {
                                !s.busy() && (!s.local_job.busy() || self.calendar_read_only(arg))
                            })
                            && self.prefs.ordered.iter().any(|id| id == arg) =>
                    {
                        self.queue_calendar(Timestamp::now(), TimeZone::system());
                        self.refresh(arg, Reason::User);
                        self.start_calendar_reads();
                    }
                    "list-mute"
                        if self.paths.profile == Profile::Mac
                            && self.section == Section::Providers
                            && self.selected.is_none()
                            && self.prefs.thresholds
                            && self.services.contains_key(arg)
                            && self.prefs.ordered.iter().any(|id| id == arg) =>
                    {
                        let monitor = self.prefs.monitor(arg)?;
                        monitor.muted = !monitor.muted;
                    }
                    "expand" | "collapse"
                        if matches!(
                            arg,
                            "phone"
                                | "notch-providers"
                                | "display"
                                | "advanced"
                                | "history"
                                | "storage"
                                | "connection"
                                | "statusline"
                                | "statusline-management"
                        ) =>
                    {
                        if cmd == "expand" {
                            self.expanded_settings.insert(arg.into());
                        } else {
                            self.expanded_settings.remove(arg);
                        }
                    }
                    "expand-limits" => self.toggle_extra_limits(arg),
                    "auto-detect" => self.toggle_discovery(arg)?,
                    "connect-device"
                        if self.section == Section::Providers
                            && self.selected.as_deref() == Some(arg)
                            && self.offer_device_only(arg) =>
                    {
                        self.register(arg, Registration::DeviceOnly)?;
                    }
                    "picker-add" if self.provider_list_active() => {
                        if self.can_register(arg)
                            && self.register(arg, Registration::Picker).is_err()
                        {
                            self.usage.failed_add = Some(arg.to_owned());
                            self.message(
                                "저장하지 못했습니다. 다시 시도하세요.",
                                "Could not save. Please retry.",
                            );
                        }
                    }
                    "picker-retry" if self.provider_list_active() => {
                        if let Some((key, _)) = arg.split_once('/')
                            && self.provider_retry(key).as_deref() == Some(id)
                        {
                            self.refresh(key, Reason::User);
                        }
                    }
                    "reorder" if self.section == Section::Providers && self.selected.is_none() => {
                        if let Some((id, to)) = arg.split_once('/')
                            && self.reorder_filtered(id, to)
                        {
                            return Ok(Publication::Snapshot);
                        }
                    }
                    "choose" => self.choose_option(arg)?,
                    "remote" => self.open_remote(arg),
                    "overview-history"
                        if arg == "setup"
                            && self.paths.profile == Profile::Mac
                            && self.section == Section::Usage
                            && self.source == Source::Codex
                            && self.usage_tab() == usage::Tab::Overview
                            && self.usage.current.detail.is_none()
                            && self.services.contains_key("codex")
                            && self.prefs.monitors.get("codex").is_some_and(|m| !m.paused)
                            && !self.login_cleanup.pauses("codex") =>
                    {
                        self.open_provider("codex".into());
                        self.catalog.focus_history = true;
                    }
                    "overview-history"
                        if self.paths.profile == Profile::Mac
                            && self.section == Section::Usage
                            && self.source == Source::Codex
                            && self.usage_tab() == usage::Tab::Overview
                            && self.usage.current.detail.is_none()
                            && (arg == "off"
                                || (arg == "on"
                                    && self.prefs.monitors.get("codex").is_some_and(|m| {
                                        m.fields.contains("profile_token")
                                            && m.fields.contains("profile_account")
                                    }))) =>
                    {
                        self.set_history_consent(arg == "on")?;
                    }
                    "usage" => self.usage_action(arg),
                    "source" => {
                        if let Some(source) = local_source(arg)
                            && self.services.contains_key(arg)
                        {
                            if self.paths.profile == Profile::Mac {
                                self.prefs.usage_provider = Some(arg.to_owned());
                            }
                            if source != self.source || self.paths.profile != Profile::Mac {
                                self.select_source(source);
                            }
                        }
                    }
                    "range" | "dimension" | "bucket" | "drill" | "reset-filter" => {
                        self.choose(cmd, arg)
                    }
                    "pause" | "local-limits"
                        if local_source(arg).is_some() && self.services.contains_key(arg) =>
                    {
                        return self.toggle_source(arg, cmd == "local-limits");
                    }
                    "rebuild" => self.local(arg, Operation::Rebuild),
                    "rebuild-settings" | "reconnect" if self.services.contains_key(arg) => {
                        self.section = Section::Providers;
                        self.selected = Some(arg.into());
                        self.search.clear();
                        self.invalidate_query();
                    }
                    "records-expand" | "records-collapse"
                        if self.section == Section::Diagnostics
                            && local_source(arg).is_some()
                            && self.services.contains_key(arg)
                            && !self.clear_pending(arg) =>
                    {
                        if cmd == "records-expand" {
                            self.inspection.expanded.insert(arg.to_owned());
                        } else {
                            self.inspection.expanded.remove(arg);
                        }
                    }
                    "clear" if self.services.contains_key(arg) => {
                        self.pending = Some(Pending::Clear(arg.into()))
                    }
                    "activity" | "chat" => self.activity_action(cmd, arg),
                    "conversation" => self.conversation_action(arg),
                    cmd if cmd == "accounts" || cmd.starts_with("account-") => {
                        self.account_action(cmd, arg)?
                    }
                    _ => self.provider_command(cmd, arg)?,
                }
            }
        }
        Ok(Publication::Unchanged)
    }
    fn toggle_source(&mut self, id: &str, limits: bool) -> Result<Publication> {
        if self.prefs.monitors[id].paused {
            return Ok(Publication::Unchanged);
        }
        let mut next = self.prefs.clone();
        let disabled = if limits {
            &mut next.limits_disabled
        } else {
            &mut next.collection_disabled
        };
        let turning_on = disabled.iter().any(|v| v == id);
        if limits && turning_on && self.login_cleanup.pauses(id) {
            return Ok(Publication::Unchanged);
        }
        if turning_on {
            disabled.retain(|v| v != id);
        } else {
            disabled.push(id.into());
        }
        // Revocation is immediate even if persisting the opt-out fails.
        // New collection must instead have persisted consent first.
        if turning_on {
            self.apply_preferences(next)?;
        } else {
            self.prefs = next;
        }
        if let Some(source) = local_source(id) {
            if !self.prefs.collects(id) && !self.prefs.allows_limits(id) {
                self.local_profiles.forget(id);
            } else if turning_on && !limits {
                self.discover_profile(source, Duration::ZERO);
            }
        }
        if limits {
            if id == "codex" && !turning_on {
                self.accounts.viewed = None;
                if let Some(ticket) = self.accounts.view_lookup.take()
                    && self.accounts.job.complete(&ticket)
                {
                    ticket.cancel();
                }
            }
            self.services
                .get_mut(id)
                .unwrap()
                .clear_limits(&mut self.alerts);
            self.notice = None;
            self.mobile.invalidate();
            return Ok(Publication::Limits {
                refresh: turning_on.then(|| id.to_owned()),
            });
        }
        self.services.get_mut(id).unwrap().local_job.cancel();
        self.configure_watches();
        self.reset_activity();
        self.mobile.invalidate();
        if turning_on {
            self.local(id, Operation::Scan);
        }
        Ok(Publication::Unchanged)
    }

    fn set_history_consent(&mut self, enable: bool) -> Result<()> {
        let id = "codex";
        if self.prefs.monitors.get(id).is_none_or(|m| m.paused)
            || (enable && self.login_cleanup.pauses(id))
        {
            return Ok(());
        }
        let Some(service) = self.services.get_mut(id) else {
            return Ok(());
        };
        if enable == service.account_consent {
            return Ok(());
        }
        // Withdrawal applies immediately. New requests require saved consent.
        if !enable {
            service.set_account_consent(false);
            self.prefs.monitor(id)?.account_history = false;
            self.profile_retry = None;
        } else {
            let mut next = self.prefs.clone();
            next.monitor(id)?.account_history = true;
            self.apply_preferences(next)?;
            self.profile_retry = None;
            if let Some(s) = self.services.get_mut(id) {
                s.set_account_consent(true);
                self.account_history(Reason::User);
            }
        }
        Ok(())
    }

    fn provider_command(&mut self, cmd: &str, arg: &str) -> Result<()> {
        let Some(id) = self.selected.clone() else {
            return Ok(());
        };
        let Some(schema) = contract::provider(&id) else {
            return Ok(());
        };
        match cmd {
            "edit-connection"
                if self.paths.profile == Profile::Mac && !schema.fields.is_empty() =>
            {
                let monitor = self.prefs.monitors.get(&id);
                let fields = schema
                    .fields
                    .iter()
                    .map(|key| {
                        let secret = !matches!(
                            key.as_str(),
                            "region"
                                | "history_days"
                                | "budget"
                                | "include_subscription"
                                | "api_version"
                                | "codex_path"
                                | "quota_file"
                                | "cost_file"
                        );
                        (
                            format!(
                                "{} · {}",
                                self.field_name(&id, key),
                                self.field_role(schema, key)
                            ),
                            secret,
                            monitor.is_some_and(|m| m.fields.contains(key)),
                        )
                    })
                    .collect();
                let title = schema.display_name().to_owned();
                let detail = if id == "codex" && schema.fields.as_slice() == ["codex_path"] {
                    self.text(
                        "Codex CLI 실행 파일의 전체 경로를 입력하세요. 비워 두면 기존 설정이 유지됩니다.",
                        "Enter the full path to the Codex CLI executable. Leave it blank to keep the current setting.",
                    )
                } else if schema
                    .fields
                    .iter()
                    .any(|key| providers::connection::destination(&id, key))
                {
                    self.text(
                        "대상을 변경하면 이전 키는 삭제됩니다. 새 대상에 사용할 키만 함께 입력하세요. 나머지 설정은 빈칸으로 두면 유지됩니다.",
                        "Changing the destination clears old keys. Enter only keys for the new destination. Leave other fields blank to keep them.",
                    )
                } else {
                    self.text(
                        "변경할 항목만 입력하세요. 빈칸은 기존 값을 유지합니다. 이 기기의 보관소에 함께 저장됩니다.",
                        "Fill only the fields to change. Blank fields keep their values. Settings are saved together on this device.",
                    )
                };
                let scope = monitor.map(|m| m.scope());
                self.request(
                    Effect::Connection {
                        title,
                        detail: detail.into(),
                        fields,
                    },
                    Response::Connection(id, scope),
                );
            }
            "signin" if self.can_sign_in(&id) => self.pending = Some(Pending::SignIn(id)),
            "signin-cancel" => self.message("로그인을 취소했습니다.", "Sign-in cancelled."),
            "up" => self.prefs.reorder(&id, -1),
            "down" => self.prefs.reorder(&id, 1),
            "resume" if self.services.contains_key(&id) => {
                let mut next = self.prefs.clone();
                next.monitor(&id)?.paused = false;
                self.apply_preferences(next)?;
                self.resolve_profile(&id);
                self.configure_watches();
                self.refresh(&id, Reason::User);
            }
            "retry" => self.refresh(&id, Reason::User),
            "halt" => {
                if let Some(service) = self.services.get_mut(&id) {
                    let local = service.local_job.busy();
                    service.cancel();
                    if local {
                        self.message(
                            "기기 기록 작업을 취소했습니다.",
                            "Device history job cancelled.",
                        );
                    }
                }
            }
            "mute" => {
                let monitor = self.prefs.monitor(&id)?;
                monitor.muted = !monitor.muted;
            }
            "history-refresh" if id == "codex" && self.paths.profile == Profile::Mac => {
                self.account_history(Reason::User)
            }
            "history-consent" if id == "codex" => {
                let enable = !self
                    .services
                    .get("codex")
                    .is_some_and(|s| s.account_consent);
                self.set_history_consent(enable)?;
            }
            "recover" => {
                let now = Timestamp::now();
                if let Some(s) = self.services.get(&id)
                    && let Some(row) = self.snapshot(now).providers.iter().find(|p| p.id == id)
                {
                    let before = self.alerts.clone();
                    if self.alerts.change_recovery(s, row, now, arg) {
                        self.remember_or_revert(before)?;
                    }
                }
            }
            "paid" if schema.paid && self.services.contains_key(&id) => {
                self.pending = Some(Pending::AllowPaid(id));
            }
            "set" | "erase"
                if schema.fields.iter().any(|k| k == arg)
                    || (id == "codex" && matches!(arg, "profile_token" | "profile_account")) =>
            {
                if cmd == "erase" {
                    self.pending = Some(Pending::RemoveSetting(id, arg.into()));
                } else {
                    // New fields start masked. Only explicitly public options are editable in clear text.
                    let secret = !matches!(
                        arg,
                        "region"
                            | "budget"
                            | "history_days"
                            | "include_subscription"
                            | "api_version"
                            | "codex_path"
                            | "quota_file"
                            | "cost_file"
                    );
                    let title =
                        format!("{} · {}", schema.display_name(), self.field_name(&id, arg));
                    let detail = if providers::connection::destination(&id, arg) {
                        self.text(
                            "신뢰하는 대상만 확인하세요. 대상을 변경하면 이 서비스의 기존 키를 삭제하며 새 키를 입력해야 합니다.",
                            "Confirm only a trusted destination. Changing it removes this service’s saved keys. Re-enter keys for the new destination.",
                        )
                    } else if matches!(arg, "quota_file" | "cost_file") && id != "jetbrains" {
                        self.text(
                            "직접 선택한 사용량 파일의 절대 경로를 입력하세요. 로그인 정보가 담긴 JSON은 사용하지 마세요.",
                            "Enter the absolute path to your usage report. Do not select JSON containing login details.",
                        )
                    } else if id == "windsurf" {
                        self.text(
                            "승인된 계정의 한 줄 JSON을 입력하세요. 이 기기의 OS 보관소에만 저장됩니다.",
                            "Use authorized, single-line account JSON. Saved only to this device’s credential store.",
                        )
                    } else {
                        self.text(
                            "이 기기의 OS 보관소에 저장됩니다.",
                            "Saved to this device’s credential store.",
                        )
                    }.into();
                    self.request(
                        if self.paths.profile == Profile::Mac
                            && matches!(arg, "quota_file" | "cost_file" | "codex_path")
                        {
                            Effect::ChoosePath {
                                initial: None,
                                title,
                                directory: false,
                            }
                        } else {
                            Effect::Input {
                                title,
                                detail,
                                secret,
                            }
                        },
                        Response::Setting(
                            id.clone(),
                            arg.into(),
                            self.prefs.monitors.get(&id).map(|m| m.scope()),
                        ),
                    );
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn connection_reset(&mut self) {
        self.message(
            "이전 키를 삭제했습니다. 새 연결 대상의 키를 입력하세요.",
            "Old keys removed. Enter keys for the new destination.",
        );
    }

    fn confirm(&mut self) -> Result<()> {
        let Some(target) = self.pending.take() else {
            return Ok(());
        };
        match target {
            Pending::SignIn(id) => self.begin_sign_in(&id),
            Pending::Rollback => self.begin_rollback(),
            Pending::PurgeCopies => self.prune_copies(true),
            Pending::DiscardKept(id) => self.discard_kept(&id),
            Pending::OpenTool(id) => self.open_tool(id)?,
            Pending::Pair(consent) => self.pair(consent)?,
            Pending::Clear(id) => self.clear_local(&id)?,
            Pending::RemoveAccount(id, key) => self.forget_profile(&id, &key)?,
            Pending::RemoveSetting(id, field) => {
                if self.update_field(&id, &field, None)? {
                    self.connection_reset();
                }
            }
            Pending::AllowPaid(id) => {
                if !self.prefs.matches_saved(&self.paths.root)? {
                    return Err("Configuration changed".into());
                }
                self.check_paid_once(&id);
            }
            Pending::ReplaceHook => self.hook(true, true),
            Pending::RemoveHook => self.hook(false, false),
        }
        Ok(())
    }
    fn choose(&mut self, cmd: &str, arg: &str) {
        if self.section != Section::Usage || !self.prefs.show_detail {
            return;
        }
        let selection = &mut self.selection;
        match cmd {
            "range" => {
                selection.range = match arg {
                    "7" => Range::Seven,
                    "30" => Range::Thirty,
                    "all" | "lifetime" => Range::All,
                    "today" => Range::Calendar(Period::Today),
                    "week" => Range::Calendar(Period::Week),
                    "month" => Range::Calendar(Period::Month),
                    _ => return,
                };
                selection.bucket = None;
            }
            "dimension" => {
                selection.dimension = match arg {
                    "model" => Dimension::Model,
                    "project" if self.prefs.show_projects => Dimension::Project,
                    "session" if self.prefs.show_sessions => Dimension::Session,
                    "role" if self.prefs.show_agents => Dimension::Role,
                    "day" => Dimension::Day,
                    _ => return,
                }
            }
            "bucket" => {
                let Some(bucket) = arg
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| self.analysis.as_ref()?.buckets.get(i))
                else {
                    return;
                };
                selection.bucket = (selection.bucket.as_ref() != Some(&bucket.label))
                    .then(|| bucket.label.clone());
            }
            "drill" => {
                let Some(group) = arg
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| self.analysis.as_ref()?.data.groups.get(i))
                else {
                    return;
                };
                if group.key == "unknown" {
                    return;
                }
                match selection.dimension {
                    Dimension::Model => {
                        selection.model = Some(group.key.clone());
                        selection.dimension = Dimension::Day;
                    }
                    Dimension::Project => {
                        selection.project = Some(group.key.clone());
                        selection.dimension = if self.prefs.show_sessions {
                            Dimension::Session
                        } else {
                            Dimension::Model
                        };
                    }
                    Dimension::Session => {
                        selection.session = Some(group.key.clone());
                        selection.dimension = Dimension::Model;
                    }
                    Dimension::Day => {
                        selection.bucket = Some(group.key.clone());
                        selection.dimension = Dimension::Model;
                    }
                    Dimension::Role => return,
                }
            }
            "reset-filter" => self.reset_usage_filters(),
            _ => return,
        }
        self.analyze();
    }

    #[cfg(unix)]
    fn install_cli(&mut self) -> Result<()> {
        let destination = self.paths.home.join(".local/bin");
        let link = destination.join("coderim-preview");
        let binary = self.paths.helper("coderim-preview");
        if !binary.is_file() || binary.is_symlink() {
            return Err("Missing CLI".into());
        }
        if link.is_symlink() && fs::read_link(&link)? == binary {
            fs::remove_file(link)?;
            self.message(
                "시험판 CLI 링크를 해제했습니다.",
                "Preview CLI link removed.",
            );
        } else {
            fs::create_dir_all(destination)?;
            std::os::unix::fs::symlink(binary, link)?;
            self.message(
                "~/.local/bin에 coderim-preview를 연결했습니다.",
                "Linked coderim-preview in ~/.local/bin.",
            );
        }
        Ok(())
    }
    #[cfg(windows)]
    fn install_cli(&mut self) -> Result<()> {
        self.message(
            "설치 프로그램에서 사용자 PATH를 설정하세요.",
            "Choose the user PATH option in the installer.",
        );
        Ok(())
    }
}
