//! Single-owner refresh policy. Workers own only tickets and input data.
//! All observable outputs, including notifications, descend from accepted results.
use crate::history::LocalCoverage;
use coderim_contracts::{Limits, Profile, Provider, Snapshot, State, Timestamp, Window};
use coderim_domain::limits::{Alert, Cadence, Crossing, Measurement};
use coderim_providers::{Failure, MeasuredAccount};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    User,
    Timer,
    FileChanged,
    Wake,
}

#[derive(Clone)]
pub struct Ticket {
    cancelled: Arc<AtomicBool>,
    account: MeasuredAccount,
}
impl Ticket {
    /// Only this worker's completion carries its measurement identity. A
    /// cancelled or superseded job cannot update the active account.
    pub fn with_measured_account(mut self, account: MeasuredAccount) -> Self {
        self.account = match account {
            MeasuredAccount::Verified(ref scope)
                if scope.len() != 64 || !scope.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                MeasuredAccount::Unknown
            }
            _ => account,
        };
        self
    }
    pub fn cancelled(&self) -> Arc<AtomicBool> {
        self.cancelled.clone()
    }
    pub fn active(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire)
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release)
    }
}

#[derive(Default)]
pub struct Job(Option<Ticket>);
impl Job {
    pub fn begin(&mut self) -> Ticket {
        self.cancel();
        let ticket = Ticket {
            cancelled: Arc::new(AtomicBool::new(false)),
            account: MeasuredAccount::Unreported,
        };
        self.0 = Some(ticket.clone());
        ticket
    }
    pub fn cancel(&mut self) {
        if let Some(token) = self.0.take() {
            token.cancel()
        }
    }
    pub fn busy(&self) -> bool {
        self.0.as_ref().is_some_and(Ticket::active)
    }
    pub fn complete(&mut self, ticket: &Ticket) -> bool {
        if self
            .0
            .as_ref()
            .is_some_and(|running| Arc::ptr_eq(&running.cancelled, &ticket.cancelled))
        {
            self.0 = None;
            ticket.active()
        } else {
            false
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Alerts(BTreeMap<String, Crossing>);

/// The UI receives an opaque identifier, never an account label,
/// window name or array index that can change during a refresh.
pub struct RecoveryChoice {
    pub armed: bool,
    pub action: String,
}

impl Alerts {
    fn namespace(id: &str, scope: &str) -> String {
        format!("{:x}.", Sha256::digest(format!("{id}\0{scope}")))
    }
    pub fn cancel_scope(&mut self, id: &str, scope: &str) {
        let prefix = Self::namespace(id, scope);
        self.0.retain(|key, _| !key.starts_with(&prefix));
    }
    fn owner(service: &Service) -> String {
        let namespace = Self::namespace(&service.provider.id, service.scope());
        match &service.measured_account {
            MeasuredAccount::Verified(scope) => {
                // Scope is private even in the local notification ledger.
                format!(
                    "{namespace}{:x}.",
                    Sha256::digest(format!("{namespace}{scope}"))
                )
            }
            // Thresholds still work for adapters without identity responses.
            // This namespace cannot arm or emit a recovery.
            _ => format!("{namespace}threshold."),
        }
    }
    fn retain_owner(&mut self, service: &Service) {
        let namespace = Self::namespace(&service.provider.id, service.scope());
        let owner = Self::owner(service);
        // Covers a sign-in change while the app was not running, including
        // old, pre-identity notification ledgers.
        self.0
            .retain(|k, _| !k.starts_with(&namespace) || k.starts_with(&owner));
    }
    fn key(owner: &str, id: &str, window: &Window) -> String {
        // Mac Codex decorates the stable limit ID with the reset timestamp.
        // Its display group may disappear when only one group is present.
        let logical_id = if id == "codex" && window.duration_minutes > 0 {
            window
                .id
                .rsplit_once('|')
                .map_or(window.id.as_str(), |(base, _)| base)
        } else {
            window.id.as_str()
        };
        let mut hash = Sha256::new();
        for value in [
            logical_id,
            if id == "codex" {
                ""
            } else {
                window.group.as_deref().unwrap_or("")
            },
            // Zed's edit-predictions ID is stable across calendar months of
            // unequal length. Its billing period duration need not be.
            &if id == "zed" && logical_id == "edit-predictions" {
                String::new()
            } else {
                window.duration_minutes.to_string()
            },
        ] {
            hash.update((value.len() as u64).to_be_bytes());
            hash.update(value.as_bytes());
        }
        format!("{owner}{:x}", hash.finalize())
    }
    fn keys(service: &Service, row: &Provider) -> Vec<Option<String>> {
        let owner = Self::owner(service);
        let mut seen = BTreeSet::new();
        let mut ambiguous = BTreeSet::new();
        let keys = row
            .limits
            .windows
            .iter()
            .map(|window| {
                let key = Self::key(&owner, &row.id, window);
                if !seen.insert(key.clone()) || window.id.trim().is_empty() {
                    ambiguous.insert(key.clone());
                }
                key
            })
            .collect::<Vec<_>>();
        // Duplicate logical windows cannot establish which one recovered.
        keys.into_iter()
            .map(|k| (!ambiguous.contains(&k)).then_some(k))
            .collect()
    }
    fn observe(
        &mut self,
        service: &Service,
        now: Timestamp,
        enabled: bool,
        recovered: &mut Vec<usize>,
    ) -> Option<Alert> {
        let row = &service.provider;
        if row.limits.state != State::Ready {
            return None;
        }
        let measured_ms = row.limits.updated_at?.as_millisecond();
        let headline = row.headline(service.profile);
        let mut alert = None;
        for (index, (window, key)) in row
            .limits
            .windows
            .iter()
            .zip(Self::keys(service, row))
            .enumerate()
        {
            let (Some(used), Some(key)) = (window.used_percent, key) else {
                continue;
            };
            // Windows v1 deliberately keeps a Codex row readable after a
            // reset. A notification needs a still-current measurement.
            if window.resets_at.is_some_and(|reset| reset <= now) {
                continue;
            }
            let is_headline = headline == Some(window);
            if !is_headline && !service.can_recover(window) {
                continue;
            }
            let measurement = Measurement {
                measured_ms,
                resets_ms: window.resets_at.map(|s| s.as_millisecond()),
                used,
            };
            let crossing = self.0.entry(key).or_default();
            if !service.can_recover(window) {
                crossing.cancel_recovery();
            }
            let next = crossing.observe(measurement, enabled && is_headline);
            // One desktop notification per refresh, even when two selected
            // windows recover together. Each subscription is consumed once.
            if next == Some(Alert::Recovered) {
                recovered.push(index);
            }
            if next == Some(Alert::Recovered) || alert.is_none() {
                alert = next;
            }
        }
        alert
    }

    /// The row must be evaluated at display/action time, so a reading
    /// which expired while the settings window was open cannot be armed.
    pub fn choices(
        &self,
        service: &Service,
        row: &Provider,
        now: Timestamp,
    ) -> Vec<Option<RecoveryChoice>> {
        if !service.can_identify_account() || row.id != service.provider.id {
            return Vec::new();
        }
        row.limits
            .windows
            .iter()
            .zip(Self::keys(service, row))
            .map(|(window, key)| {
                if !service.can_recover(window) {
                    return None;
                }
                let key = key?;
                let crossing = self.0.get(&key)?;
                let armed = crossing.armed();
                let available = row.limits.state == State::Ready
                    && window.resets_at.is_none_or(|reset| reset > now)
                    && window.used_percent.is_some_and(|n| n >= 100.)
                    && row
                        .limits
                        .updated_at
                        .is_some_and(|at| crossing.can_arm_at(at.as_millisecond()));
                if !armed && !available {
                    return None;
                }
                let action = if armed {
                    format!("cancel/{key}")
                } else {
                    // A delayed click on an old exhausted measurement must not
                    // rearm after an intervening recovery and another exhaustion.
                    format!("arm/{}/{key}", row.limits.updated_at?.as_millisecond())
                };
                Some(RecoveryChoice { armed, action })
            })
            .collect()
    }
    /// Also permits cancellation when the response is missing or an
    /// optional window is hidden. Commands bind to the monitor revision.
    pub fn cancel_action(&self, service: &Service) -> Option<(usize, String)> {
        let prefix = Self::namespace(&service.provider.id, service.scope());
        let count = self
            .0
            .iter()
            .filter(|(key, c)| key.starts_with(&prefix) && c.armed())
            .count();
        (count != 0).then(|| (count, format!("clear/{}", Self::owner(service))))
    }
    pub fn change_recovery(
        &mut self,
        service: &Service,
        row: &Provider,
        now: Timestamp,
        action: &str,
    ) -> bool {
        if self
            .cancel_action(service)
            .is_some_and(|(_, key)| key == action)
        {
            let prefix = Self::namespace(&service.provider.id, service.scope());
            for (key, crossing) in &mut self.0 {
                if key.starts_with(&prefix) {
                    crossing.cancel_recovery();
                }
            }
            return true;
        }
        if !self
            .choices(service, row, now)
            .into_iter()
            .flatten()
            .any(|c| c.action == action)
        {
            return false;
        }
        let Some((intent, key)) = action.rsplit_once('/') else {
            return false;
        };
        let Some(crossing) = self.0.get_mut(key) else {
            return false;
        };
        if intent.starts_with("arm/") {
            crossing.arm_recovery()
        } else {
            crossing.cancel_recovery();
            true
        }
    }
}

pub fn retain(failure: Failure, hidden_when_absent: bool) -> bool {
    !hidden_when_absent
        && matches!(
            failure,
            Failure::Unavailable | Failure::Invalid | Failure::RateLimited
        )
}

pub fn state(failure: Failure, profile: Profile) -> State {
    match failure {
        Failure::NeedsAuth => State::NeedsAuth,
        Failure::AccessDenied if profile == Profile::Mac => State::AccessDenied,
        Failure::AccessDenied | Failure::Invalid if profile == Profile::Windows => State::Error,
        Failure::Unsupported => State::Unsupported,
        Failure::Waiting => State::Loading,
        _ => State::Unavailable,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountHistory {
    /// Aggregates for recalculating local periods. Never serialized or exported.
    pub daily: Vec<(jiff::civil::Date, i64)>,
    pub measured: Timestamp,
    pub as_of: jiff::civil::Date,
    pub today: i64,
    pub week: i64,
    pub month: i64,
    pub all: i64,
}

pub struct Service {
    pub provider: Provider,
    pub failure: Option<Failure>,
    profile: Profile,
    scope: String,
    measured_account: MeasuredAccount,
    recovered: Vec<usize>,
    limit_job: Job,
    pub local_job: Job,
    // Kept in memory with the accepted history, outside the CLI/widget schema.
    local_coverage: Option<(Timestamp, LocalCoverage)>,
    pub account_job: Job,
    pub account: Option<AccountHistory>,
    pub account_consent: bool,
    retry_after: Option<i64>,
    /// The request clock is distinct from a provider's measurement and
    /// from the last successful check of the same account.
    pub last_attempt: Option<Timestamp>,
    pub last_success: Option<Timestamp>,
}

pub struct Evaluation<'a> {
    pub now: Timestamp,
    pub zone: &'a TimeZone,
    pub hidden_when_absent: bool,
    pub thresholds: bool,
    pub alerts: &'a mut Alerts,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    #[default]
    Discarded,
    Accepted(Option<Alert>),
}
impl Service {
    pub fn new(id: &str, scope: &str, profile: Profile) -> Option<Self> {
        Some(Self {
            provider: Provider::new(id, true)?,
            failure: None,
            profile,
            scope: scope.into(),
            measured_account: MeasuredAccount::default(),
            recovered: Vec::new(),
            limit_job: Job::default(),
            local_job: Job::default(),
            local_coverage: None,
            account_job: Job::default(),
            account: None,
            account_consent: false,
            retry_after: None,
            last_attempt: None,
            last_success: None,
        })
    }
    pub fn scope(&self) -> &str {
        &self.scope
    }
    pub fn can_identify_account(&self) -> bool {
        matches!(self.measured_account, MeasuredAccount::Verified(_))
    }
    pub fn can_recover(&self, window: &Window) -> bool {
        // A verified LiteLLM user may have several different keys. The key
        // budget response has no public, stable key identifier.
        self.can_identify_account() && !(self.provider.id == "litellm" && window.id == "key")
    }
    pub fn measured_account(&self) -> &MeasuredAccount {
        &self.measured_account
    }
    /// Window positions in the accepted measurement, for its immediate
    /// notification. Subscriptions themselves never use positions.
    pub fn recovered_windows(&self) -> &[usize] {
        &self.recovered
    }
    /// An independently verified history may arrive before the first limit.
    /// Never attach it to a different or explicitly unknown quota identity.
    pub fn permits_history(&self, scope: &str) -> bool {
        match &self.measured_account {
            MeasuredAccount::Verified(expected) => expected == scope,
            MeasuredAccount::Unknown => false,
            MeasuredAccount::Unreported => true,
        }
    }
    pub fn busy(&self) -> bool {
        self.limit_job.busy()
    }
    pub fn cancel(&mut self) {
        self.limit_job.cancel();
        self.account_job.cancel();
        self.local_job.cancel();
    }
    pub fn set_account_consent(&mut self, enabled: bool) {
        self.account_consent = enabled;
        if !enabled {
            self.account = None;
            self.account_job.cancel();
        }
    }
    pub fn apply_account(&mut self, ticket: &Ticket, data: AccountHistory) -> bool {
        if self.account_consent && self.account_job.complete(ticket) {
            self.account = Some(data);
            true
        } else {
            false
        }
    }

    pub fn invalidate(&mut self, scope: &str, alerts: &mut Alerts) {
        self.cancel();
        self.clear_limits(alerts);
        self.scope = scope.to_owned();
    }

    /// Drop remote readings and pending alerts without disturbing an in-flight local scan.
    pub fn clear_limits(&mut self, alerts: &mut Alerts) {
        self.limit_job.cancel();
        self.account_job.cancel();
        alerts.cancel_scope(&self.provider.id, &self.scope);
        self.measured_account = MeasuredAccount::Unreported;
        self.recovered.clear();
        self.retry_after = None;
        self.failure = None;
        self.last_attempt = None;
        self.last_success = None;
        self.account = None;
        self.provider.limits = Limits::default();
        self.provider.plan = None;
        self.provider.fidelity = "official".into();
    }

    /// Empties local caches independently from provider and account state.
    pub fn invalidate_local(&mut self) {
        self.local_job.cancel();
        self.provider.local_usage = None;
        self.provider.history = None;
        self.local_coverage = None;
    }
    pub fn apply_local(&mut self, ticket: &Ticket, row: Provider) -> bool {
        self.apply_local_with_coverage(ticket, row, None)
    }
    /// Only a completed read of this provider may replace the period and daily flags.
    pub fn apply_local_with_coverage(
        &mut self,
        ticket: &Ticket,
        row: Provider,
        coverage: Option<LocalCoverage>,
    ) -> bool {
        if self.provider.id != row.id || !self.local_job.complete(ticket) {
            return false;
        }
        self.local_coverage = row
            .history
            .as_ref()
            .and_then(|history| coverage.map(|flags| (history.updated_at, flags)));
        self.provider.local_usage = row.local_usage;
        self.provider.history = row.history;
        true
    }

    pub fn coverage_at(&self, as_of: Timestamp) -> Option<LocalCoverage> {
        let (stamp, coverage) = self.local_coverage?;
        (stamp == as_of).then_some(coverage)
    }

    pub fn request(&mut self, reason: Reason, cadence: Cadence, at_ms: i64) -> Option<Ticket> {
        if reason != Reason::User
            && (cadence == Cadence::Manual
                || self.busy()
                || self.retry_after.is_some_and(|until| at_ms < until)
                || (reason == Reason::FileChanged && cadence != Cadence::Automatic)
                || matches!(
                    self.failure,
                    Some(Failure::PaidConsent | Failure::Unsupported | Failure::AccessDenied)
                ))
        {
            return None;
        }
        self.last_attempt = Timestamp::from_millisecond(at_ms).ok();
        Some(self.limit_job.begin())
    }

    pub fn retry_after(&self) -> Option<Timestamp> {
        self.retry_after
            .and_then(|at| Timestamp::from_millisecond(at).ok())
    }

    fn bind_account(&mut self, owner: &MeasuredAccount, alerts: &mut Alerts) {
        let changed = self.measured_account != *owner
            && (self.measured_account != MeasuredAccount::Unreported
                || self.provider.limits.updated_at.is_some());
        if changed || *owner == MeasuredAccount::Unknown {
            // Only account-bound data is retired. Local usage and an
            // in-flight device scan belong to the device, not the login.
            self.account_job.cancel();
            self.account = None;
            self.retry_after = None;
            self.last_success = None;
            self.provider.plan = None;
            self.provider.limits = Limits::default();
        }
        self.measured_account = owner.clone();
        alerts.retain_owner(self);
    }

    pub fn accept(
        &mut self,
        ticket: &Ticket,
        result: Result<Provider, Failure>,
        context: Evaluation<'_>,
    ) -> Outcome {
        if !self.limit_job.complete(ticket) {
            return Outcome::Discarded;
        }
        self.recovered.clear();
        let row = match result {
            Err(Failure::Cancelled) => return Outcome::Discarded,
            Err(error) => {
                if ticket.account != MeasuredAccount::Unreported {
                    self.bind_account(&ticket.account, context.alerts);
                }
                self.failure = Some(error);
                if error == Failure::RateLimited {
                    self.retry_after =
                        Some(context.now.as_millisecond().saturating_add(5 * 60_000));
                }
                if retain(error, context.hidden_when_absent)
                    && self.provider.limits.state.readable()
                {
                    self.provider.limits.state = State::Stale;
                } else {
                    if !retain(error, context.hidden_when_absent) {
                        context.alerts.cancel_scope(&self.provider.id, &self.scope);
                    }
                    self.provider.plan = None;
                    self.provider.limits = Limits {
                        state: state(error, self.profile),
                        ..Limits::default()
                    };
                    if matches!(
                        error,
                        Failure::NeedsAuth
                            | Failure::AccessDenied
                            | Failure::Unsupported
                            | Failure::Waiting
                    ) {
                        self.measured_account = MeasuredAccount::Unknown;
                        self.last_success = None;
                        self.account = None;
                        self.account_job.cancel();
                    }
                }
                return Outcome::Accepted(None);
            }
            Ok(row) => row,
        };
        if row.id != self.provider.id || !row.enabled {
            return Outcome::Discarded;
        }
        let snapshot = Snapshot {
            generated_at: context.now,
            providers: vec![row],
        };
        if snapshot.validate(self.profile).is_err() {
            return Outcome::Discarded;
        }
        let Some(row) = snapshot
            .evaluated(self.profile, context.now, context.zone)
            .providers
            .pop()
        else {
            return Outcome::Discarded;
        };
        self.bind_account(&ticket.account, context.alerts);
        if self
            .provider
            .limits
            .updated_at
            .zip(row.limits.updated_at)
            .is_some_and(|(old, new)| new < old)
        {
            return Outcome::Discarded;
        }
        self.failure = None;
        self.retry_after = None;
        if row.limits.state == State::Ready && row.limits.updated_at.is_some() {
            self.last_success = Some(context.now);
        }
        self.provider.plan = row.plan;
        self.provider.fidelity = row.fidelity;
        self.provider.limits = row.limits;
        let mut recovered = Vec::new();
        let alert = context
            .alerts
            .observe(self, context.now, context.thresholds, &mut recovered);
        self.recovered = recovered;
        Outcome::Accepted(alert)
    }
}
