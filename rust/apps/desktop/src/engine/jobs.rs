use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Scan,
    Reopen,
    Rebuild,
}

/// Per-source calendar work. A read of cached totals can yield to collection,
/// but a day change must never cancel a scan or a rebuild.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CalendarRead {
    Queued(Timestamp),
    Running,
    AfterJob { rescan: bool },
    At(i64),
}

// Use the same window as the file-change watcher for bursts of cached events.
pub(super) const CALENDAR_BATCH_MS: u64 = 650;

pub(super) struct LocalResult {
    row: Provider,
    coverage: Option<history::LocalCoverage>,
    stats: Statistics,
    next_event: Option<i64>,
    // Keep the same store handle until the owner accepts this exact ticket.
    confirmation: Option<(Store, coderim_storage::Version, i64)>,
}

fn local_work(
    paths: &Paths,
    source: Source,
    job: &Ticket,
    week: WeekStart,
    zone: &TimeZone,
    op: Operation,
    now: Timestamp,
) -> Result<LocalResult> {
    let mut history = History::open(&paths.root, source, paths.profile)?;
    history
        .store
        .select_conversation_profile(paths.conversation_root(source));
    let confirmation = if matches!(op, Operation::Scan | Operation::Rebuild) {
        let mut folders = Vec::new();
        for dir in paths.folders(source) {
            // Missing optional roots are normal. Access errors are surfaced
            // by the scanner, which knows whether it can retain other files.
            if dir.try_exists().unwrap_or(true) {
                folders.push(dir);
            }
        }
        if op == Operation::Rebuild && folders.is_empty() {
            return Err("No source folder for the requested rebuild".into());
        }
        history
            .stage_scan(
                &folders,
                now.as_millisecond(),
                op == Operation::Rebuild,
                || job.active(),
            )?
            .1
            // The result may sit in the queue through sleep or midnight.
            .map(|version| (version, Timestamp::now().as_millisecond()))
    } else {
        None
    };
    if op == Operation::Rebuild && paths.profile == Profile::Mac && confirmation.is_none() {
        return Err("No verified sources for the requested rebuild".into());
    }
    let through = now.as_millisecond();
    let bounds = Bounds::at(through, zone.clone(), week)?;
    let (row, coverage) = history.project_with_coverage(bounds, zone)?;
    let stats = history.store.statistics()?;
    // A later gap can change coverage even when no token event follows.
    let next_event = if paths.profile == Profile::Mac {
        history.store.next_event_ms(through)?
    } else {
        None
    };
    Ok(LocalResult {
        row,
        coverage,
        stats,
        next_event,
        confirmation: confirmation.map(|(version, checked)| (history.store, version, checked)),
    })
}

impl App {
    // Match Swift's 60 s active / 5 min idle quota policy. The general
    // minute tick still runs local scans and the separate history schedule.
    fn idle_limit_pending(&self, id: &str) -> bool {
        use coderim_runtime::activity::Phase;
        let Some((scope, due)) = self.idle_limit_due.get(id) else {
            return false;
        };
        if self.services[id].scope() != scope || Instant::now() >= *due {
            return false;
        }
        let busy = self.prefs.visible
            && self.activity.current.sessions.iter().any(|s| {
                matches!(s.phase, Phase::Running | Phase::Compacting)
                    && self.services.contains_key(s.provider)
                    && self
                        .prefs
                        .monitors
                        .get(s.provider)
                        .is_some_and(|m| !m.paused)
            });
        !busy
    }

    /// Estimate the next eligible timer tick without initiating a request.
    /// File changes, a wake or an explicit refresh can still run sooner.
    pub(super) fn next_limit_check(&self, id: &str, now: Timestamp) -> Option<Timestamp> {
        let service = self.services.get(id)?;
        let interval = i64::from(self.prefs.cadence.seconds()?) * 1_000;
        if !self.prefs.allows_limits(id)
            || self.prefs.monitors.get(id)?.paused
            || self.login_cleanup.pauses(id)
            || contract::provider(id)?.paid
            || service.busy()
            || matches!(
                service.failure,
                Some(Failure::AccessDenied | Failure::PaidConsent | Failure::Unsupported)
            )
        {
            return None;
        }
        let clock = Instant::now();
        let at = |time: Instant| {
            now.as_millisecond().saturating_add(
                i64::try_from(time.saturating_duration_since(clock).as_millis())
                    .unwrap_or(i64::MAX),
            )
        };
        let first = at(self.next_refresh?);
        let mut eligible = first;
        if self.prefs.cadence == Cadence::Automatic && self.idle_limit_pending(id) {
            eligible = eligible.max(at(self.idle_limit_due.get(id)?.1));
        }
        if let Some(retry) = service.retry_after() {
            eligible = eligible.max(retry.as_millisecond());
        }
        let ticks = (eligible - first + interval - 1) / interval;
        Timestamp::from_millisecond(first + ticks * interval).ok()
    }

    pub(super) fn refresh_all(&mut self, reason: Reason) {
        // Schedule account measurements first. A single discovery pass then
        // covers both existing and first-time services without double sampling.
        for id in self.prefs.ordered.clone() {
            self.schedule_refresh(&id, reason, false);
        }
        if reason == Reason::User {
            self.detect_now();
        } else {
            self.discover_local(Duration::from_secs(5));
        }
    }

    pub(super) fn refresh(&mut self, id: &str, reason: Reason) {
        self.schedule_refresh(id, reason, false);
        if reason == Reason::User
            && let Some(source) = local_source(id)
        {
            self.recheck_profile(source);
        }
    }

    pub(super) fn check_paid_once(&mut self, id: &str) {
        if self.selected.as_deref() == Some(id)
            && contract::provider(id).is_some_and(|item| item.paid)
            && self.services.get(id).is_some_and(|s| !s.busy())
        {
            self.schedule_refresh(id, Reason::User, true);
        }
    }

    fn reviewing_account(&self, id: &str) -> bool {
        self.accounts.job.busy()
            && self
                .accounts
                .review
                .as_ref()
                .is_some_and(|r| r.provider == id)
    }

    fn schedule_refresh(&mut self, id: &str, reason: Reason, paid_once: bool) {
        if self.prefs.monitors.get(id).is_some_and(|m| m.paused) || self.reviewing_account(id) {
            return;
        }
        let cadence = self.prefs.cadence;
        if cadence == Cadence::Manual && reason != Reason::User {
            return;
        }
        let Some(service) = self.services.get_mut(id) else {
            return;
        };
        // A generic refresh (including the menu) never spends a prior authorization.
        // Preserve an earlier measurement through wake/timer cycles.
        if !paid_once && contract::provider(id).is_some_and(|item| item.paid) {
            if service.provider.limits.updated_at.is_none()
                && !service.busy()
                && service.failure.is_none()
            {
                service.failure = Some(Failure::PaidConsent);
            }
            return;
        }
        if local_source(id).is_some() && self.prefs.collects(id) {
            if !service.local_job.busy() || reason == Reason::User || self.calendar_read_only(id) {
                self.local(id, Operation::Scan);
            } else if self.paths.profile == Profile::Mac
                && (reason == Reason::Wake
                    || matches!(
                        self.calendar_reads.get(id),
                        Some(CalendarRead::AfterJob { .. })
                    ))
            {
                // The pending result may predate sleep even on the same day.
                // Multiple wake, timer and file events need only one follow-up.
                self.calendar_reads
                    .insert(id.to_owned(), CalendarRead::AfterJob { rescan: true });
            }
        }
        if self.login_cleanup.pauses(id) {
            return;
        }
        // Account history is explicitly opted into and has its own clock.
        // A failed or paused quota request cannot gate those totals.
        if self.paths.profile == Profile::Mac && id == "codex" && reason != Reason::FileChanged {
            self.account_history(reason);
        }
        if !self.prefs.allows_limits(id) {
            return;
        }
        // A log write is not a reason to poll remote quota endpoints.
        if reason == Reason::FileChanged && id != "claude" {
            return;
        }
        if self.paths.profile == Profile::Mac
            && reason == Reason::Timer
            && cadence == Cadence::Automatic
            && self.idle_limit_pending(id)
        {
            return;
        }
        let Some(service) = self.services.get_mut(id) else {
            return;
        };
        let Some(ticket) = service.request(reason, cadence, Timestamp::now().as_millisecond())
        else {
            return;
        };
        if self.paths.profile == Profile::Mac {
            self.idle_limit_due.insert(
                id.to_owned(),
                (
                    service.scope().to_owned(),
                    Instant::now() + Duration::from_secs(300),
                ),
            );
        }
        if id == "codex" && self.paths.profile != Profile::Mac {
            self.account_history(reason);
        }
        let monitor = self.prefs.monitors[id].clone();
        if monitor.selected.is_none() {
            self.local_profiles.measuring_default(id);
        }
        let mut request = providers::Request::new(id, self.paths.profile, &self.paths.root);
        // Background refresh and diagnostics cannot initiate billable requests.
        request.allow_paid = paid_once;
        request.cancelled = ticket.cancelled();
        let post = self.post.clone();
        let vault = Arc::clone(&self.vault);
        let fetch = self.fetch;
        let probe = self.probe;
        self.network.submit(move || {
            if !ticket.active() {
                return;
            }
            let result = vault
                .config(&request.id, &monitor)
                .map_err(|_| Failure::NeedsAuth)
                .and_then(|config| {
                    request.config = config;
                    coderim_runtime::accounts::checked_fetch(
                        &mut request,
                        &monitor,
                        vault.as_ref(),
                        probe,
                        fetch,
                    )
                });
            if ticket.active() {
                let ticket = ticket.with_measured_account(request.measured_account());
                let identity = if result.is_ok() && monitor.selected.is_none() {
                    request.take_measured_identity()
                } else {
                    None
                };
                post.send(Completed::Limit(
                    request.id,
                    ticket,
                    Box::new(result),
                    identity,
                ));
            }
        });
    }

    /// The confirmation commits a deletion. It must outlive a cancelled
    /// refresh, a closed window, and a transiently disconnected monitor.
    pub(super) fn clear_local(&mut self, id: &str) -> Result<()> {
        let Some(source) = local_source(id) else {
            return Ok(());
        };
        if self.clearing.contains(id) || !self.services.contains_key(id) {
            return Ok(());
        }
        let clear =
            crate::erasure::Clear::stage(&self.lock, source, self.incomplete_clear.contains(id))?;
        self.clearing.insert(id.to_owned());
        self.incomplete_clear.remove(id);
        self.transfer.recovered = None;
        self.services
            .get_mut(id)
            .expect("connected")
            .invalidate_local();
        self.stats.remove(id);
        self.reset_activity();
        self.search.clear();
        self.usage.reset();
        self.selection = Selection::default();
        self.invalidate_query();
        self.mobile.invalidate();
        // Confirmation persists independently of presentation. With an
        // unwritable shared snapshot, leave the request pending for retry.
        if self.publish().is_err() {
            self.clearing.remove(id);
            self.incomplete_clear.insert(id.to_owned());
            self.message(
                "삭제가 보류됐습니다. CLI와 위젯에 이전 값이 남아 있습니다. 쓰기 권한을 확인하고 진단에서 재시도하세요.",
                "Deletion pending. The CLI and widgets may still show previous values. Check write access and retry in Diagnostics.",
            );
            return Ok(());
        }
        let lock = self.lock.clone();
        let post = self.post.clone();
        if !self.writer.submit(move || {
            let result = clear.finish(&lock, || true);
            post.send(Completed::Cleared(source.as_str().into(), result.is_ok()));
        }) {
            self.clearing.remove(id);
            self.incomplete_clear.insert(id.to_owned());
            return Err("History worker unavailable".into());
        }
        Ok(())
    }

    pub(super) fn clear_pending(&self, id: &str) -> bool {
        self.clearing.contains(id) || self.incomplete_clear.contains(id)
    }

    pub(super) fn local(&mut self, id: &str, op: Operation) {
        if op == Operation::Rebuild {
            let state = self.rebuild_state(id);
            self.banner = self.rebuild_message(state).to_owned();
            if state != diagnostics::Rebuild::Ready {
                return;
            }
        }
        if self.clear_pending(id)
            || op != Operation::Reopen
                && (!self.prefs.collects(id)
                    || self.prefs.monitors.get(id).is_some_and(|m| m.paused))
        {
            return;
        }
        let Some(source) = local_source(id) else {
            return;
        };
        let Some(service) = self.services.get_mut(id) else {
            return;
        };
        // Use the instant that triggered this calendar read. A sample taken
        // later in the worker would look like a clock rollback on a repeat.
        let now = match (op, self.calendar_reads.remove(id)) {
            (Operation::Reopen, Some(CalendarRead::Queued(at))) => at,
            _ => Timestamp::now(),
        };
        let job = service.local_job.begin();
        let post = self.post.clone();
        let observed = self.observed_paths(source);
        let unverified = self.paths.profile == Profile::Mac && observed.is_none();
        let paths =
            observed.or_else(|| matches!(op, Operation::Reopen).then(|| self.paths.clone()));
        let week = self.prefs.week;
        let zone = self.zone.clone();
        if !self.writer.submit(move || {
            if !job.active() {
                return;
            }
            let mut value = paths
                .and_then(|paths| local_work(&paths, source, &job, week, &zone, op, now).ok())
                .map(Box::new);
            // Device totals remain available on an unresolved profile. A
            // check against the default folder says nothing about that user.
            if unverified
                && let Some(usage) = value.as_mut().and_then(|v| v.row.local_usage.as_mut())
            {
                usage.updated_at = None;
            }
            if job.active() {
                post.send(Completed::Local(source.as_str().into(), job, op, value));
            }
        }) {
            if let Some(service) = self.services.get_mut(id) {
                service.local_job.cancel();
            }
            self.message(
                "기록 작업을 시작하지 못했습니다. 저장된 합계는 유지됩니다.",
                "Could not start the history job. The saved totals are unchanged.",
            );
        }
    }

    pub(super) fn calendar_read_only(&self, id: &str) -> bool {
        matches!(
            self.calendar_reads.get(id),
            Some(CalendarRead::Queued(_) | CalendarRead::Running)
        )
    }

    fn calendar_usage(&self, id: &str) -> Option<&contract::LocalUsage> {
        let service = self.services.get(id)?;
        if service.local_job.busy() || self.failed.contains(id) || self.clear_pending(id) {
            return None;
        }
        service.provider.local_usage.as_ref()
    }

    pub(super) fn next_calendar_event_ms(&self) -> Option<i64> {
        self.calendar_reads
            .iter()
            .filter_map(|(id, read)| match read {
                CalendarRead::At(at) if self.calendar_usage(id).is_some() => Some(*at),
                _ => None,
            })
            .min()
    }

    fn calendar_due(&self, id: &str, now: Timestamp) -> bool {
        self.calendar_usage(id).is_some_and(|usage| {
            usage.periods_as_of > now
                || matches!(self.calendar_reads.get(id), Some(CalendarRead::At(at)) if *at <= now.as_millisecond())
        })
    }

    pub(super) fn calendar_changed(&self, now: Timestamp) -> bool {
        self.zone.to_datetime(now).date() != self.calendar_day
            || ["codex", "claude"]
                .iter()
                .any(|id| self.calendar_due(id, now))
    }

    pub(super) fn sync_calendar(&mut self, now: Timestamp, zone: TimeZone) -> bool {
        let changed = self.queue_calendar(now, zone);
        self.start_calendar_reads();
        changed
    }

    /// Queue projections before scheduling authorized scans. A scan creates
    /// its own up-to-date projection and consumes the queued read.
    pub(super) fn queue_calendar(&mut self, now: Timestamp, zone: TimeZone) -> bool {
        let current = now.to_zoned(zone.clone());
        if current.date() == self.calendar_day && zone == self.zone {
            let mut changed = false;
            if self.paths.profile == Profile::Mac {
                for id in ["codex", "claude"] {
                    if self.calendar_due(id, now) {
                        if self.source.as_str() == id {
                            changed = true;
                            self.invalidate_query();
                        }
                        self.queue_calendar_read(id, now);
                    }
                }
            }
            return changed;
        }
        self.calendar_day = current.date();
        self.zone = zone;
        self.queue_periods(&current);
        true
    }

    pub(super) fn reproject(&mut self) {
        self.recompute_periods(&Timestamp::now().to_zoned(self.zone.clone()));
    }

    pub(super) fn recompute_periods(&mut self, current: &jiff::Zoned) {
        self.queue_periods(current);
        self.start_calendar_reads();
    }

    fn queue_periods(&mut self, current: &jiff::Zoned) {
        self.invalidate_query();
        if let Some(service) = self.services.get_mut("codex") {
            service.account_job.cancel();
            if let Some(account) = &mut service.account
                && account.reproject(current, self.prefs.week).is_err()
            {
                service.account = None;
            }
            self.profile_retry = None;
        }
        // Calendar changes and wake do not authorize a new scan or API call.
        for id in self.prefs.ordered.clone() {
            if let Some(source) = local_source(&id)
                && (self.paths.db(source).is_file()
                    || self.paths.profile == Profile::Mac
                        && self.services.get(&id).is_some_and(|s| s.local_job.busy()))
            {
                self.queue_calendar_read(&id, current.timestamp());
            }
        }
    }

    fn queue_calendar_read(&mut self, id: &str, now: Timestamp) {
        if self.paths.profile != Profile::Mac {
            self.local(id, Operation::Reopen);
        } else if self.services.get(id).is_some_and(|s| s.local_job.busy())
            && !self.calendar_read_only(id)
        {
            self.calendar_reads
                .entry(id.to_owned())
                .or_insert(CalendarRead::AfterJob { rescan: false });
        } else {
            self.calendar_reads
                .insert(id.to_owned(), CalendarRead::Queued(now));
        }
    }

    pub(super) fn start_calendar_reads(&mut self) {
        for id in ["codex", "claude"] {
            if matches!(self.calendar_reads.get(id), Some(CalendarRead::Queued(_))) {
                self.local(id, Operation::Reopen);
                if self.services.get(id).is_some_and(|s| s.local_job.busy()) {
                    self.calendar_reads
                        .insert(id.to_owned(), CalendarRead::Running);
                } else {
                    self.calendar_reads.remove(id);
                }
            }
        }
    }

    fn finish_calendar_job(&mut self, id: &str, success: bool) -> bool {
        let Some(CalendarRead::AfterJob { rescan }) = self.calendar_reads.remove(id) else {
            return false;
        };
        if rescan && self.prefs.cadence != Cadence::Manual && !self.reviewing_account(id) {
            self.local(id, Operation::Scan);
        }
        if success && !self.services[id].local_job.busy() {
            self.queue_calendar_read(id, Timestamp::now());
            self.start_calendar_reads();
        }
        self.services[id].local_job.busy()
    }

    pub(super) fn invalidate_query(&mut self) {
        self.query_job.cancel();
        self.usage.generation = self.usage.generation.wrapping_add(1);
        self.analysis = None;
        self.usage.lists = usage::ListIndex::default();
        self.conversation.invalidate();
        self.detail_page = 0;
    }
    pub(super) fn analyze(&mut self) {
        self.invalidate_query();
        let source = self.source;
        let id = source.as_str();
        if self.section != Section::Usage
            || self.clear_pending(id)
            || !self.services.contains_key(id)
            || !self.prefs.show_detail
        {
            return;
        }
        let file = self.paths.db(source);
        if !file.is_file() {
            return;
        }
        let post = self.post.clone();
        let ticket = self.query_job.begin();
        let selected = self.selection.clone();
        // A list-only search can resolve a source ID in the same read as
        // the titles. It must never become a SQL filter on the totals.
        let list_query = if selected.search.is_empty() {
            self.search.clone()
        } else {
            selected.search.clone()
        };
        let list_labels =
            (self.paths.profile == Profile::Mac).then(|| usage::Labels::new(&self.prefs));
        let hide_time = !self.prefs.show_time;
        let conversation = self.conversation_scope();
        let week = self.prefs.week;
        let now = Timestamp::now().to_zoned(self.zone.clone());
        let show_sessions = self.prefs.show_sessions;
        let show_projects = self.prefs.show_projects;
        let need_names = self.paths.profile == Profile::Mac
            || !selected.search.is_empty()
            || selected.session.is_some()
            || selected.project.is_some()
            || matches!(
                selected.dimension,
                coderim_storage::Dimension::Session | coderim_storage::Dimension::Project
            );
        let catalog = (source == Source::Codex
            && (show_sessions || show_projects)
            && need_names
            && self.prefs.collects(id)
            && self.prefs.monitors.get(id).is_some_and(|m| !m.paused))
        .then(|| self.observed_paths(source))
        .flatten();
        self.reader.submit(move || {
            if !ticket.active() {
                return;
            }
            let result = Store::read_only(&file, source).ok().and_then(|mut db| {
                let version = db.version().ok()?;
                let mut labels = coderim_storage::SessionLabels {
                    hide_sessions: !show_sessions,
                    hide_projects: !show_projects,
                    hide_time,
                    display_search: if list_labels.is_some() {
                        Some(coderim_storage::DisplaySearch::localized)
                    } else {
                        None
                    },
                    ..Default::default()
                };
                if let Some(paths) = catalog {
                    (labels.names, labels.matched_ids, labels.project_keys) =
                        coderim_runtime::activity::codex_labels_matching(
                            &paths.codex,
                            activity::platform(paths.profile),
                            version.cutoff_ms,
                            now.timestamp().as_millisecond(),
                            &list_query,
                        );
                    // Generic project names can inherit a title. Never
                    // reveal a hidden title via this secondary label.
                    if !show_sessions {
                        for (key, (title, folder)) in &mut labels.names {
                            if !labels.project_keys.contains_key(key) && title == folder {
                                folder.clear();
                            }
                            title.clear();
                        }
                        labels.matched_ids.clear();
                    }
                }
                if !ticket.active() {
                    return None;
                }
                if let Some(scope) = &conversation {
                    scope.prepare(&mut db);
                }
                db.read_consistently(|view| {
                    let mut report =
                        analytics::report_with_labels(view, &now, week, selected, &labels)?;
                    report.set_session_id_matches(
                        &list_query,
                        std::mem::take(&mut labels.matched_ids),
                    );
                    if !ticket.active() || report.data.version.epoch != version.epoch {
                        return Err(history::Error::Storage(coderim_storage::Error::Conflict));
                    }
                    let activity = conversation.and_then(|scope| scope.load(view, &now, &report));
                    Ok((report, activity))
                })
                .ok()
                .filter(|_| ticket.active())
                .map(|(report, activity)| {
                    let lists = list_labels
                        .map(|labels| labels.index(&report, &list_query, now.time_zone()))
                        .unwrap_or_default();
                    conversation::Analysis {
                        report,
                        activity,
                        lists,
                    }
                })
            });
            if ticket.active() {
                post.send(Completed::Analysis(id.into(), ticket, result.map(Box::new)));
            }
        });
    }

    /// Explicit account, removal, migration and erasure actions revoke values
    /// from the previous timeline even when the visible quota is unchanged.
    fn announce(&mut self, id: &str, alert: Alert) {
        let Some(desc) = contract::provider(id) else {
            return;
        };
        let body = match alert {
            Alert::Threshold(tier) => {
                // Use the accepted provider headline, never the ring's optional
                // remaining-value projection or another limit in the response.
                let Some(used) = self
                    .services
                    .get(id)
                    .and_then(|s| s.provider.headline(self.paths.profile))
                    .and_then(|w| w.used_percent)
                    .filter(|n| n.is_finite() && *n >= f64::from(tier))
                else {
                    return;
                };
                let rounded = format!("{used:.2}");
                let actual = if used < 100. && rounded == "100.00" {
                    // A nearly exhausted allowance has not reached 100%.
                    used.to_string()
                } else {
                    rounded
                        .trim_end_matches('0')
                        .trim_end_matches('.')
                        .to_owned()
                };
                let mut message = if self.prefs.ko {
                    format!("한도 {actual}% 사용")
                } else {
                    format!("{actual}% of the limit used")
                };
                if actual != tier.to_string() {
                    let label = self.text("경고", "threshold");
                    message.push_str(&format!(" ({tier}% {label})"));
                }
                message
            }
            Alert::Recovered => self.recovery_message(id),
        };
        self.serial += 1;
        self.link_limit_alert(id, alert);
        self.notice = Some(Notification {
            task: false,
            activity: None,
            serial: self.serial,
            title: desc.name.clone(),
            body,
            banner: true,
            sound: if self.prefs.play_sound {
                NotificationSound::System
            } else {
                NotificationSound::Silent
            },
        });
    }
    pub(super) fn complete(&mut self, event: Completed) -> Result<()> {
        match event {
            Completed::Detected(found) => self.detected(found)?,
            Completed::FirstUse(ticket, sources) => self.noticed_first_use(ticket, sources),
            Completed::SignIn(update) => self.sign_in_result(update)?,
            Completed::OpenedTool(ticket, id, scope, ok) => {
                if !self.launch_job.complete(&ticket)
                    || self.accounts.owner.as_deref() != Some(&id)
                    || !self.accounts.visible
                    || self
                        .prefs
                        .monitors
                        .get(&id)
                        .is_none_or(|m| m.scope() != scope)
                {
                    return Ok(());
                }
                if ok {
                    self.message(
                        "새 터미널에서 프로필 확인 결과를 확인하세요.",
                        "Check the selected profile in the new terminal.",
                    );
                } else {
                    self.message(
                        "도구를 열 수 없습니다. 설치 위치와 로그인을 확인하세요.",
                        "Cannot open the tool. Check the installation and login.",
                    );
                }
            }
            Completed::Cleared(id, success) => {
                if !self.clearing.remove(&id) {
                    return Ok(());
                }
                if self.source.as_str() == id {
                    self.invalidate_query();
                }
                if success {
                    self.local(&id, Operation::Reopen);
                    self.message(
                        "이 기기의 집계 기록을 지웠습니다. 원본 로그는 유지됩니다.",
                        "Local statistics cleared. Original logs were kept.",
                    );
                } else {
                    self.incomplete_clear.insert(id.clone());
                    self.failed.insert(id);
                    self.message(
                        "삭제를 완료하지 못했습니다. 복구 사본과 저장 위치를 확인하세요.",
                        "Could not finish clearing history. Check recovery copies and storage.",
                    );
                }
                self.transfer.copies = coderim_migration::recoveries(&self.lock)?;
                self.transfer.kept = coderim_migration::exchange::kept(&self.lock)?;
                if success && self.transfer.kept.iter().any(|item| item.blocked) {
                    self.message(
                        "현재 기록을 지웠습니다. 삭제를 반영하지 못한 보관본은 복귀를 차단했습니다. 기록 이전 및 복구에서 확인하세요.",
                        "Active history cleared. A retained copy could not be cleared and is blocked. Review it under History migration and recovery.",
                    );
                }
            }
            Completed::Purged(ok) => {
                self.transfer.pruning = false;
                self.transfer.copies = coderim_migration::recoveries(&self.lock)?;
                if !ok {
                    self.message(
                        "복구 사본이 변경되어 정리를 중지했습니다. 파일을 확인하세요.",
                        "Recovery copies changed. Cleanup stopped. Check your files.",
                    );
                }
            }
            Completed::Transfer(ticket, outcome) => self.transfer_done(ticket, *outcome)?,
            Completed::Phone(done, epoch) => self.mobile_result(*done, epoch)?,
            Completed::Limit(id, ticket, result, identity) => {
                let Some(service) = self.services.get_mut(&id) else {
                    return Ok(());
                };
                let previous = service.measured_account().clone();
                let context = Evaluation {
                    now: Timestamp::now(),
                    zone: &self.zone,
                    hidden_when_absent: false,
                    thresholds: self.prefs.thresholds && !self.prefs.monitors[&id].muted,
                    alerts: &mut self.alerts,
                };
                if let Outcome::Accepted(alert) = service.accept(&ticket, *result, context) {
                    let mismatch = self.prefs.monitors[&id]
                        .profile_binding
                        .as_deref()
                        .is_some_and(|scope| !service.permits_history(scope));
                    if mismatch {
                        service.account = None;
                        service.account_job.cancel();
                    }
                    let account_changed = &previous != service.measured_account()
                        && (mismatch || previous != providers::MeasuredAccount::Unreported);
                    // An anonymous reading cannot establish continuity with a
                    // previous measurement, including another anonymous one.
                    if !service.can_identify_account() || account_changed {
                        self.limit_links.retain(|_, target| target.provider != id);
                    }
                    let event = diagnostics::Event::quota(service.failure);
                    if self.paths.profile == Profile::Mac
                        && service.failure.is_none()
                        && self.prefs.monitors.get(&id).is_some_and(|m| {
                            m.fields.contains("quota_file") || m.fields.contains("cost_file")
                        })
                    {
                        self.catalog
                            .reports
                            .insert(id.clone(), (service.scope().to_owned(), Timestamp::now()));
                    }
                    // A discarded ticket may not change the displayed identity.
                    self.observed_measurement(&id, identity, account_changed);
                    if account_changed {
                        if id == "codex" {
                            self.profile_retry = None;
                        }
                        self.notice = None;
                        if matches!(id.as_str(), "codex" | "claude" | "opencode") {
                            self.reset_activity();
                        }
                        self.mobile.invalidate();
                    }
                    self.retire_limit_alerts();
                    self.diagnose(event, Some(&id));
                    self.save_outputs(account_changed)?;
                    if let Some(alert) = alert {
                        self.announce(&id, alert);
                    }
                }
            }
            Completed::CheckFailed(id, at) => {
                if self
                    .services
                    .get(&id)
                    .and_then(|s| s.provider.local_usage.as_ref())
                    .and_then(|u| u.updated_at)
                    == Some(at)
                {
                    self.diagnose(diagnostics::Event::HistoryUnavailable, Some(&id));
                    self.message(
                        "수집 확인 시각을 저장하지 못했습니다. 새로고침하세요.",
                        "Could not save the source check time. Refresh to try again.",
                    );
                }
            }
            Completed::Local(id, ticket, operation, output) => {
                let Some(service) = self.services.get_mut(&id) else {
                    return Ok(());
                };
                if let Some(result) = output {
                    let LocalResult {
                        row,
                        coverage,
                        stats,
                        next_event,
                        confirmation,
                    } = *result;
                    if service.apply_local_with_coverage(&ticket, row, coverage) {
                        if let Some((mut store, version, checked)) = confirmation
                            && let Some(local) = &mut service.provider.local_usage
                        {
                            // Never refresh the clock for a superseded worker, a
                            // period-only recalculation, or an inaccessible root.
                            let now = Timestamp::from_millisecond(checked)?;
                            local.updated_at = Some(now);
                            let post = self.post.clone();
                            let id = id.clone();
                            if !self.writer.submit(move || {
                                if store
                                    .record_source_check(version, now.as_millisecond(), || true)
                                    .is_err()
                                {
                                    post.send(Completed::CheckFailed(id, now));
                                }
                            }) {
                                return Err("History worker unavailable".into());
                            }
                        }
                        self.transfer.recovered = None;
                        self.failed.remove(&id);
                        self.stats.insert(id.clone(), stats);
                        if stats.unavailable > 0 {
                            self.diagnose(diagnostics::Event::HistoryUnavailable, Some(&id));
                        } else {
                            self.diagnose(diagnostics::Event::HistoryReady, Some(&id));
                        }
                        if operation == Operation::Rebuild {
                            self.message(
                                "로컬 기록을 다시 집계했습니다.",
                                "Local history rebuilt.",
                            );
                        }
                        if self.finish_calendar_job(&id, true) {
                            return Ok(());
                        }
                        if let Some(at) = next_event {
                            // A burst may have become eligible while projecting a large
                            // history. Batch overdue events instead of polling the store.
                            let now = Timestamp::now().as_millisecond();
                            let due = if at <= now {
                                now + CALENDAR_BATCH_MS as i64
                            } else {
                                at
                            };
                            self.calendar_reads
                                .insert(id.clone(), CalendarRead::At(due));
                        }
                        self.schedule_activity(true);
                        self.publish_update(false)?;
                        if self.source.as_str() == id && self.section == Section::Usage {
                            self.analyze();
                        }
                    }
                } else if service.local_job.complete(&ticket) {
                    self.failed.insert(id.clone());
                    if let Some(local) = &mut service.provider.local_usage {
                        local.state = State::Stale;
                        local.stale = true;
                    }
                    if let Some(history) = &mut service.provider.history {
                        history.state = State::Stale;
                    }
                    self.diagnose(diagnostics::Event::HistoryUnavailable, Some(&id));
                    self.publish_update(false)?;
                    if operation == Operation::Rebuild {
                        self.message(
                            "재집계가 완료되지 않았습니다. 원본 파일의 권한과 저장 상태를 확인한 뒤 다시 시도하세요.",
                            "Rebuild did not finish. Check source access and wait for writes to finish before retrying.",
                        );
                    } else {
                        self.message(
                            "로컬 기록을 확인하지 못했습니다. 접근 권한을 확인하세요.",
                            "Could not read local history. Check access.",
                        );
                    }
                    self.finish_calendar_job(&id, false);
                }
            }
            Completed::Analysis(id, ticket, result) => {
                if self.query_job.complete(&ticket) && id == self.source.as_str() {
                    self.analysis = result.map(|r| {
                        self.selection.bucket.clone_from(&r.report.selection.bucket);
                        self.conversation.data = r.activity;
                        self.usage.lists = r.lists;
                        r.report
                    });
                    if self.analysis.is_none() {
                        self.message(
                            "분석을 갱신하지 못했습니다. 다시 시도하세요.",
                            "Could not update analytics. Please retry.",
                        );
                    }
                }
            }
            Completed::History(ticket, result) => {
                if let Some(s) = self.services.get_mut("codex") {
                    match result {
                        Ok((history, scope)) => {
                            if !s.account_consent || !s.account_job.complete(&ticket) {
                                return Ok(());
                            }
                            s.account = None;
                            if !s.permits_history(&scope)
                                || (self.prefs.monitors["codex"].selected.is_none()
                                    && self
                                        .local_profiles
                                        .identity("codex")
                                        .is_some_and(|i| i.scope != scope))
                                || !self.prefs.matches_saved(&self.paths.root)?
                            {
                                return Ok(());
                            }
                            match self.prefs.monitors["codex"].profile_binding.as_deref() {
                                Some(existing) if existing != scope => return Ok(()),
                                Some(_) => {}
                                None => {
                                    let mut next = self.prefs.clone();
                                    next.monitor("codex")?.profile_binding = Some(scope);
                                    next.save_after(&self.paths.root, &self.prefs)?;
                                    self.prefs = next;
                                }
                            }
                            s.account = Some(history);
                            self.history_limited_until = None;
                        }
                        Err(failure) if s.account_job.complete(&ticket) => {
                            s.account = None;
                            if failure == Failure::RateLimited {
                                let until = Instant::now() + Duration::from_secs(900);
                                self.profile_retry = Some(until);
                                self.history_limited_until = Some(until);
                                self.message("계정 이력 요청이 제한됐습니다. 15분 뒤 다시 확인할 수 있습니다.","Account history is rate limited. Try again in 15 minutes.");
                                return Ok(());
                            }
                            self.message("계정 이력을 확인하지 못했습니다. 연결과 권한을 확인하세요.","Account history unavailable. Check configuration and authorization.");
                        }
                        Err(_) => {}
                    }
                }
            }
            Completed::Account(result) => self.probed(*result)?,
            Completed::Official(result) => self.finish_official(*result)?,
            Completed::BrowserReady(browser) => self.browser_ready(browser),
            Completed::BrowserRetry(ticket) => self.browser_retry(ticket),
            Completed::Viewed(result) => self.limits_viewed(*result)?,
            Completed::Activity(ticket, value) => self.apply_activity(ticket, value),
            Completed::ActivityFile => self.activity_file_changed(),
            Completed::File => {
                self.activity_file_changed();
                self.changed
                    .get_or_insert_with(|| Instant::now() + Duration::from_millis(650));
            }
            Completed::Hook(install, success) => {
                self.hook_busy = false;
                match (install, success) {
                    (true, true) => self.message(
                        "새 Claude Code 세션에서 응답을 한 번 받으세요.",
                        "Start a new Claude Code session and wait for a response.",
                    ),
                    (false, true) => self.message(
                        "CodeRim 상태 줄 연결을 해제했습니다.",
                        "CodeRim status line disconnected.",
                    ),
                    (_, false) => self.message(
                        "Claude 설정과 기존 상태 줄을 확인하세요.",
                        "Check Claude settings and the existing status line.",
                    ),
                }
            }
        }
        Ok(())
    }

    pub(super) fn hook(&mut self, install: bool, replace: bool) {
        if self.hook_busy {
            return;
        }
        let Some(paths) = self.observed_paths(Source::Claude) else {
            self.message(
                "선택한 프로필을 열 수 없습니다.",
                "Cannot open the selected profile.",
            );
            return;
        };
        let separate_profile = self
            .prefs
            .monitors
            .get("claude")
            .is_some_and(|m| m.selected.is_some())
            && !self.paths.default_claude_folder(&paths.claude);
        self.hook_busy = true;
        let post = self.post.clone();
        self.writer.submit(move || {
            use std::process::{Command, Stdio};
            let mut command = Command::new(paths.helper("coderim-claude-bridge"));
            match (paths.profile, install) {
                (Profile::Mac, true) => command.arg("--install-mac"),
                (Profile::Mac, false) => command.arg("--remove-mac"),
                (Profile::Windows, true) => command.arg("claude-connect"),
                (Profile::Windows, false) => command.arg("claude-disconnect"),
            };
            if replace && install {
                command.arg("--replace-statusline");
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x08000000);
            }
            if separate_profile {
                command.env("CLAUDE_CONFIG_DIR", &paths.claude);
            }
            let ok = command
                .env("CODERIM_PREVIEW_DATA_DIR", &paths.root)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            post.send(Completed::Hook(install, ok));
        });
    }
}
