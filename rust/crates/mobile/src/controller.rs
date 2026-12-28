//! Asynchronous native execution. All transition decisions and compensating
//! requests live here. A host only executes the returned transport/vault
//! operation once and reports its serial. Work is scoped to one controller.
use serde::{Deserialize, Serialize};

use crate::{
    Activity, ActivityAction, Call, Claim, Command, Credential, Error, Navigation, PairingLink,
    Phone, Preference, Reply, Result, Selection, SnapshotResponse,
};

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Context {
    pub now: f64,
    pub foreground: bool,
    pub active: bool,
    pub permitted: bool,
    /// False for unsigned/local builds. A configured relay cannot start an
    /// Activity if this build has no push entitlement.
    pub supports_push: bool,
    /// A signed build with a configured relay can still fail to register
    /// this phone. Keep foreground tasks usable until registration recovers.
    pub push_start_failed: bool,
    pub island: Option<Activity>,
    /// Optional local lifecycle record. Only read on Restore.
    pub saved_activity: Option<String>,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Intent {
    Restore {
        stored: String,
    },
    Connect {
        payload: String,
    },
    Refresh,
    Select {
        selection: Selection,
    },
    Toggle {
        id: String,
        enabled: bool,
    },
    ShowAll,
    Remove {
        #[serde(rename = "deviceID")]
        device_id: String,
    },
    Show,
    Stop,
    SignOut,
    DeleteAccount,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Error(Error),
    Connected(String),
    PairingExpired,
    StoppedOffline,
    SignedOutOffline,
    StorageNotCleared,
    ActivityPermission,
}

/// A missing value means remove the secret-store entry. This struct is
/// serializable for a direct FFI transfer. Never persist the enclosing frame.
#[derive(Serialize)]
pub struct VaultWrite {
    pub stored: Option<String>,
}

#[derive(Default, Serialize)]
#[must_use]
pub struct Dispatch {
    pub id: u64,
    pub request: Option<Call>,
    pub vault: Option<VaultWrite>,
    pub activity: ActivityAction,
    pub update: bool,
}

/// A failed local logout may leave a valid login in the OS store. Persist
/// only its opaque binding and the server result in the lifecycle record.
/// A future launch retries local deletion before preparing any HTTP call.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Removal {
    version: u8,
    remove_connection: String,
    relay_unconfirmed: bool,
}

enum Step {
    Create(PairingLink),
    Claim(Option<Credential>),
    Save(Credential, Claim),
    Rollback(Error),
    Retire,
    Read(Option<Navigation>, bool),
    Edit(Option<String>),
    Show,
    Stop,
    DeleteAccount,
    Forget(Option<Credential>, Removal),
    Revoke,
}
struct Pending {
    id: u64,
    step: Step,
    command: Option<Command>,
}

#[derive(Default)]
pub struct Controller {
    phone: Phone,
    serial: u64,
    pending: Option<Pending>,
    updated: Option<f64>,
    notice: Option<Notice>,
    offline: bool,
    refresh_failed: bool,
    stop_retry_after: Option<f64>,
    removal: Option<Removal>,
}
impl Controller {
    pub fn response(&self) -> Option<&SnapshotResponse> {
        self.phone.response()
    }
    pub fn credential(&self) -> Option<&Credential> {
        self.phone.credential()
    }
    /// Keep the lifecycle checkpoint separate from the account. Retain a
    /// failed logout until the OS confirms removal of the matching login.
    pub fn activity_record(&self) -> Option<String> {
        if let Some(pending) = &self.removal {
            return serde_json::to_string(pending).ok();
        }
        self.phone.activity_record()
    }
    pub fn needs_removal(&self) -> bool {
        self.removal.is_some()
    }
    pub fn activity_suppressed(&self) -> bool {
        self.phone.activity.suppressed
    }
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }
    pub fn last_refresh(&self) -> Option<f64> {
        self.updated
    }
    pub fn offline(&self) -> bool {
        self.offline
    }
    /// Foreground-only cadence. Keep normal navigation responsive, back
    /// off after a missed read, and honor the relay's overload notices.
    pub fn refresh_seconds(&self) -> u64 {
        if matches!(self.notice, Some(Notice::Error(Error::Rejected(429 | 503))))
            || self.response().is_some_and(|r| r.notice.is_some())
        {
            60
        } else if self.offline || self.refresh_failed {
            20
        } else {
            5
        }
    }
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }
    fn issue(&mut self, step: Step, command: Option<Command>) -> Dispatch {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.pending = Some(Pending {
            id: self.serial,
            step,
            command,
        });
        Dispatch {
            id: self.serial,
            ..Default::default()
        }
    }
    fn send_as(
        &mut self,
        step: Step,
        command: Command,
        account: Option<&Credential>,
    ) -> Result<Dispatch> {
        let request = command.prepare(account)?;
        let mut work = self.issue(step, Some(command));
        work.request = Some(request);
        Ok(work)
    }
    fn send(&mut self, step: Step, command: Command) -> Result<Dispatch> {
        let c = self.credential().cloned();
        self.send_as(step, command, c.as_ref())
    }
    fn store(&mut self, step: Step, stored: Option<String>) -> Dispatch {
        let mut work = self.issue(step, None);
        work.vault = Some(VaultWrite { stored });
        work
    }
    fn refresh(&mut self, selection: Option<Navigation>, retry: bool) -> Result<Dispatch> {
        self.send(Step::Read(selection, retry), Command::Refresh)
    }
    fn forget(&mut self, revoke: bool) -> Result<Dispatch> {
        let removal = Removal {
            version: 1,
            remove_connection: self.credential().ok_or(Error::Expired)?.connection_id(),
            relay_unconfirmed: revoke,
        };
        let old = if revoke {
            self.credential().cloned()
        } else {
            None
        };
        self.phone.clear();
        self.refresh_failed = false;
        self.stop_retry_after = None;
        self.updated = None;
        self.offline = false;
        let mut work = self.store(Step::Forget(old, removal), None);
        work.activity = ActivityAction::Stop;
        Ok(work)
    }
    fn rollback(&mut self, c: &Credential, reason: Error) -> Result<Dispatch> {
        self.send_as(Step::Rollback(reason), Command::DeleteAccount, Some(c))
    }
    fn fail(&mut self, error: Error) -> Dispatch {
        self.notice = Some(Notice::Error(error));
        if error == Error::Offline {
            self.offline = true;
        }
        Dispatch::default()
    }
    pub fn begin(&mut self, intent: Intent, cx: &Context) -> Result<Dispatch> {
        if self.is_busy() {
            return Err(Error::Busy);
        }
        if let Some(removal) = &self.removal {
            return if matches!(intent, Intent::SignOut) {
                Ok(self.store(Step::Forget(None, removal.clone()), None))
            } else {
                Err(Error::Storage)
            };
        }
        if !matches!(&intent, Intent::Refresh) {
            self.notice = None;
            self.refresh_failed = false;
        }
        match intent {
            Intent::Restore { stored } => {
                if self.credential().is_some() {
                    return Err(Error::Busy);
                }
                let credential = Credential::from_storage(&stored)?;
                if let Some(record) = &cx.saved_activity
                    && record.len() <= 1024
                    && let Ok(removal) = serde_json::from_str::<Removal>(record)
                    && removal.version == 1
                    && removal.remove_connection == credential.connection_id()
                {
                    self.removal = Some(removal.clone());
                    return Ok(self.store(Step::Forget(None, removal), None));
                }
                self.phone.restore(credential);
                if let Some(record) = &cx.saved_activity {
                    self.phone.restore_activity(record);
                }
                self.refresh(None, true)
            }
            Intent::Connect { payload } => {
                let link = PairingLink::parse(&payload)?;
                if self
                    .credential()
                    .is_some_and(|c| c.endpoint() == link.endpoint())
                {
                    self.send(Step::Claim(None), Command::Claim { payload })
                } else {
                    self.send(Step::Create(link), Command::Create { payload })
                }
            }
            Intent::Refresh => self.refresh(None, true),
            Intent::Select { selection } => {
                let nav = selection.request(self.response().ok_or(Error::Selection)?)?;
                self.send(
                    Step::Read(Some(nav.clone()), true),
                    Command::Navigate { navigation: nav },
                )
            }
            Intent::Toggle { id, enabled } => {
                let current = self.response().ok_or(Error::Selection)?;
                let preferences =
                    current
                        .preferences
                        .toggle(&current.filter_options(), &id, enabled)?;
                self.send(Step::Edit(None), Command::Preferences { preferences })
            }
            Intent::ShowAll => self.send(
                Step::Edit(None),
                Command::Preferences {
                    preferences: Preference::default(),
                },
            ),
            Intent::Remove { device_id } => {
                if !self
                    .response()
                    .is_some_and(|s| s.devices.iter().flatten().any(|d| d.id == device_id))
                {
                    return Err(Error::Selection);
                }
                self.send(
                    Step::Edit(Some(device_id.clone())),
                    Command::Remove { device_id },
                )
            }
            Intent::Show => {
                if !cx.permitted {
                    self.notice = Some(Notice::ActivityPermission);
                    return Ok(Dispatch::default());
                }
                if self.response().is_none() {
                    return Err(Error::Selection);
                }
                self.send(Step::Show, Command::Resume)
            }
            Intent::Stop => {
                self.phone.stop_activity(cx.island.as_ref());
                self.stop_retry_after = None;
                let mut work = self.send(Step::Stop, Command::Stop)?;
                work.activity = ActivityAction::Stop;
                Ok(work)
            }
            Intent::SignOut => self.forget(true),
            Intent::DeleteAccount => self.send(Step::DeleteAccount, Command::DeleteAccount),
        }
    }

    fn take(&mut self, id: u64, vault: bool) -> Result<Pending> {
        if !self
            .pending
            .as_ref()
            .is_some_and(|p| p.id == id && p.command.is_none() == vault)
        {
            return Err(Error::Cancelled);
        }
        self.pending.take().ok_or(Error::Cancelled)
    }
    pub fn saved(&mut self, id: u64, success: bool) -> Result<Dispatch> {
        let p = self.take(id, true)?;
        match p.step {
            Step::Save(candidate, joined) => {
                if !success {
                    return self.rollback(&candidate, Error::Storage);
                }
                let old = self.credential().cloned();
                self.phone.restore(candidate);
                self.stop_retry_after = None;
                self.updated = None;
                self.offline = false;
                self.notice = Some(Notice::Connected(joined.name));
                if let Some(c) = old {
                    let mut work = self.send_as(Step::Retire, Command::SignOut, Some(&c))?;
                    work.activity = ActivityAction::Stop;
                    Ok(work)
                } else {
                    self.refresh(None, true)
                }
            }
            Step::Forget(old, removal) => {
                if success {
                    if let Some(pending) = self.removal.take() {
                        self.notice = pending
                            .relay_unconfirmed
                            .then_some(Notice::SignedOutOffline);
                    }
                } else {
                    self.removal = Some(removal);
                    self.notice = Some(Notice::StorageNotCleared);
                }
                if let Some(c) = old {
                    self.send_as(Step::Revoke, Command::SignOut, Some(&c))
                } else {
                    Ok(Dispatch::default())
                }
            }
            _ => Err(Error::Cancelled),
        }
    }

    pub fn received(
        &mut self,
        id: u64,
        status: u16,
        body: &[u8],
        cx: &Context,
    ) -> Result<Dispatch> {
        let pending = self.take(id, false)?;
        let command = pending.command.ok_or(Error::Cancelled)?;
        let reply = if status == 0 {
            Err(Error::Offline)
        } else {
            command.receive(status, body)
        };
        match pending.step {
            Step::Rollback(reason) => return Ok(self.fail(reason)),
            Step::Retire => return self.refresh(None, true),
            Step::Revoke => {
                if let Some(pending) = &mut self.removal {
                    pending.relay_unconfirmed = reply.is_err();
                } else if reply.is_err() && self.notice.is_none() {
                    self.notice = Some(Notice::SignedOutOffline);
                }
                return Ok(Dispatch::default());
            }
            Step::Create(link) => {
                let stored = match reply {
                    Ok(Reply::Created { stored }) => stored,
                    Err(error) => return Ok(self.fail(error)),
                    _ => return Err(Error::Invalid),
                };
                let candidate = Credential::from_storage(&stored)?;
                let claim = Command::Claim {
                    payload: link.payload(),
                };
                return self.send_as(
                    Step::Claim(Some(candidate.clone())),
                    claim,
                    Some(&candidate),
                );
            }
            Step::Claim(candidate) => {
                // Both v1 relays use 401 for an expired *offer* as well as
                // an expired account. A second computer's expired QR must
                // not sign the current phone out or stop its activity.
                #[derive(Deserialize)]
                struct Failure<'a> {
                    error: &'a str,
                }
                if candidate.is_none()
                    && status == 401
                    && body.len() <= 1024
                    && let Ok(Failure {
                        error: "pairing_expired",
                    }) = serde_json::from_slice(body)
                {
                    self.notice = Some(Notice::PairingExpired);
                    return Ok(Dispatch::default());
                }
                let claim = match reply {
                    Ok(Reply::Claimed { claim }) => claim,
                    Err(error) => {
                        return if let Some(c) = candidate {
                            self.rollback(&c, error)
                        } else if error == Error::Expired {
                            self.notice = Some(Notice::Error(Error::Expired));
                            self.forget(false)
                        } else {
                            Ok(self.fail(error))
                        };
                    }
                    _ => return Err(Error::Invalid),
                };
                if let Some(c) = candidate {
                    let stored = c.to_storage()?;
                    return Ok(self.store(Step::Save(c, claim), Some(stored)));
                }
                self.notice = Some(Notice::Connected(claim.name));
                return self.refresh(None, true);
            }
            _ => {}
        }
        let reply = match reply {
            Ok(reply) => reply,
            Err(Error::Expired) => {
                self.notice = Some(Notice::Error(Error::Expired));
                return self.forget(false);
            }
            Err(_) if matches!(pending.step, Step::Stop) => {
                if matches!(status, 429 | 503) {
                    self.stop_retry_after = Some(cx.now + 60.);
                }
                self.notice = Some(Notice::StoppedOffline);
                return Ok(Dispatch::default());
            }
            Err(error) => {
                self.refresh_failed = matches!(pending.step, Step::Read(None, _));
                return Ok(self.fail(error));
            }
        };
        match (pending.step, reply) {
            (Step::Read(selection, retry), Reply::Updated { response }) => {
                let generation = self.phone.generation();
                if !self
                    .phone
                    .apply(generation, *response, cx.island.as_ref())?
                {
                    if retry {
                        return self.refresh(selection, false);
                    }
                    self.refresh_failed = selection.is_none();
                    return Ok(self.fail(Error::Selection));
                }
                self.updated = Some(cx.now);
                self.offline = false;
                if self.refresh_failed || self.notice == Some(Notice::Error(Error::Offline)) {
                    self.refresh_failed = false;
                    self.notice = None;
                }
                let state = self.response().ok_or(Error::Invalid)?;
                if selection.is_some_and(|nav| !nav.matches(&state.state)) {
                    self.notice = Some(Notice::Error(Error::Selection));
                }
                let mut activity = self.phone.activity;
                let mut effective = self.response().ok_or(Error::Invalid)?.clone();
                let remote = cx.supports_push && effective.push_configured == Some(true);
                if !remote || cx.push_start_failed {
                    effective.push_configured = Some(false);
                }
                let action =
                    activity.evaluate(&effective, cx.now, cx.active, cx.foreground, cx.permitted);
                self.phone.activity = activity;
                if !activity.pending_stop {
                    self.stop_retry_after = None;
                    if self.notice == Some(Notice::StoppedOffline) {
                        self.notice = None;
                    }
                }
                // Retry an interrupted Stop only after accepting a fresh view
                // of the same computer. Switching computers, reaching idle
                // or explicitly resuming has already retired that request.
                // A retry failure cannot loop or replay a view selection.
                let retry_stop = activity.pending_stop
                    && cx.foreground
                    && remote
                    && effective.state.has_tasks(cx.now)
                    && self
                        .stop_retry_after
                        .is_none_or(|at| at <= cx.now || at > cx.now + 60.);
                let mut work = if retry_stop {
                    self.stop_retry_after = Some(cx.now + 60.);
                    self.send(Step::Stop, Command::Stop)?
                } else {
                    Dispatch::default()
                };
                work.activity = action;
                work.update = true;
                Ok(work)
            }
            (Step::Edit(removed), Reply::Done) => {
                // Invalidate the dashboard immediately on a confirmed removal.
                // A failed next refresh cannot keep displaying a removed device.
                let stop = if let Some(id) = removed {
                    self.updated = None;
                    self.phone.remove_cached_response(&id)
                } else {
                    false
                };
                let mut work = self.refresh(None, true)?;
                if stop {
                    work.activity = ActivityAction::Stop;
                }
                Ok(work)
            }
            (Step::Show, Reply::Done) => {
                self.phone.activity.resume();
                self.stop_retry_after = None;
                Ok(Dispatch {
                    activity: ActivityAction::Start,
                    update: true,
                    ..Default::default()
                })
            }
            (Step::DeleteAccount, Reply::Done) => self.forget(false),
            (Step::Stop, Reply::Done) => {
                self.phone.activity.pending_stop = false;
                self.stop_retry_after = None;
                if self.notice == Some(Notice::StoppedOffline) {
                    self.notice = None;
                }
                Ok(Dispatch::default())
            }
            _ => Err(Error::Invalid),
        }
    }
}
