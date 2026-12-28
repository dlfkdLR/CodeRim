use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    Activity, Call, Credential, Error, Method, Navigation, PairingLink, Preference, ProviderOption,
    Relay, Result, SnapshotResponse, Transport, decode, segment,
    transport::{Acknowledgement, Grant, success},
};

/// Only these phone operations can prepare a request. Native code supplies
/// the secret-store value, never an arbitrary URL combined with a bearer.
#[derive(Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Command {
    Create {
        payload: String,
    },
    Claim {
        payload: String,
    },
    Refresh,
    Navigate {
        navigation: Navigation,
    },
    Preferences {
        preferences: Preference,
    },
    Remove {
        #[serde(rename = "deviceID")]
        device_id: String,
    },
    StartToken {
        push_token: String,
    },
    ForgetStartToken,
    Register {
        #[serde(rename = "activityID")]
        activity_id: String,
        push_token: String,
    },
    Stop,
    Resume,
    SignOut,
    DeleteAccount,
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    #[serde(rename = "deviceID")]
    pub device_id: String,
    pub name: String,
    pub platform: String,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Reply {
    Created { stored: String },
    Claimed { claim: Claim },
    Updated { response: Box<SnapshotResponse> },
    Done,
}

fn push(token: &str) -> Result<()> {
    if (64..=512).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        Ok(())
    } else {
        Err(Error::Invalid)
    }
}

impl Command {
    /// An ActivityKit registration has one initial request and the bounded
    /// retries used by the v1 phone. The first failed request has index zero.
    /// Never replay navigation, account changes or permanent rejections.
    pub fn registration_retry_after(&self, attempt: usize, status: u16) -> Option<u64> {
        if !matches!(status, 0 | 408 | 429 | 500..=599) {
            return None;
        }
        let delays: &[u64] = match self {
            Self::StartToken { .. } => &[5, 30, 120],
            Self::Register { .. } => &[2, 5, 15, 30, 60],
            _ => return None,
        };
        let delay = *delays.get(attempt)?;
        Some(if matches!(status, 429 | 503) {
            delay.max(60)
        } else {
            delay
        })
    }

    pub fn prepare(&self, account: Option<&Credential>) -> Result<Call> {
        if let Self::Create { payload } = self {
            let link = PairingLink::parse(payload)?;
            if account.is_some_and(|c| c.endpoint() == link.endpoint()) {
                return Err(Error::Busy);
            }
            return Call::new(
                link.endpoint(),
                None,
                Method::Post,
                "/v1/accounts",
                json!({}),
            );
        }
        let c = account.ok_or(Error::Expired)?;
        match self {
            Self::Create { .. } => Err(Error::Busy),
            Self::Claim { payload } => {
                let link = PairingLink::parse(payload)?;
                Call::new(
                    &link.endpoint,
                    Some(c),
                    Method::Post,
                    "/v1/pairing/claim",
                    json!({"id":link.id,"secret":link.secret}),
                )
            }
            Self::Refresh => Call::authorized(c, Method::Get, "/v1/snapshot", ()),
            Self::Navigate { navigation } => {
                navigation.validate()?;
                Call::authorized(c, Method::Post, "/v1/view", navigation)
            }
            Self::Preferences { preferences } => {
                preferences.validate()?;
                Call::authorized(c, Method::Put, "/v1/preferences", preferences)
            }
            Self::Remove { device_id } => {
                if !segment(device_id) {
                    return Err(Error::Selection);
                }
                Call::authorized(
                    c,
                    Method::Delete,
                    &format!("/v1/devices/{device_id}"),
                    json!({}),
                )
            }
            Self::StartToken { push_token } => {
                push(push_token)?;
                Call::authorized(
                    c,
                    Method::Post,
                    "/v1/push-to-start",
                    json!({"pushToken":push_token}),
                )
            }
            Self::ForgetStartToken => {
                Call::authorized(c, Method::Delete, "/v1/push-to-start", json!({}))
            }
            Self::Register {
                activity_id,
                push_token,
            } => {
                push(push_token)?;
                if !segment(activity_id) || activity_id.contains('_') {
                    return Err(Error::Invalid);
                }
                Call::authorized(
                    c,
                    Method::Post,
                    "/v1/activities",
                    json!({"activityID":activity_id,"pushToken":push_token}),
                )
            }
            Self::Stop => Call::authorized(c, Method::Delete, "/v1/activities", json!({})),
            Self::Resume => Call::authorized(c, Method::Post, "/v1/activities/resume", json!({})),
            Self::SignOut => Call::authorized(c, Method::Delete, "/v1/session", json!({})),
            Self::DeleteAccount => Call::authorized(c, Method::Delete, "/v1/account", json!({})),
        }
    }

    pub fn receive(&self, status: u16, body: &[u8]) -> Result<Reply> {
        success(status, body)?;
        match self {
            Self::Create { payload } => {
                let link = PairingLink::parse(payload)?;
                let grant: Grant = decode(body)?;
                let account = Credential::new(link.endpoint, grant.token, grant.expires_at)?;
                Ok(Reply::Created {
                    stored: account.to_storage()?,
                })
            }
            Self::Claim { .. } => {
                let claim: Claim = decode(body)?;
                if !segment(&claim.device_id)
                    || !matches!(claim.platform.as_str(), "macOS" | "windows")
                {
                    return Err(Error::Invalid);
                }
                Ok(Reply::Claimed { claim })
            }
            Self::Refresh | Self::Navigate { .. } => Ok(Reply::Updated {
                response: Box::new(SnapshotResponse::parse(body)?),
            }),
            _ => {
                decode::<Acknowledgement>(body)?.check()?;
                Ok(Reply::Done)
            }
        }
    }

    pub fn send<T: Transport>(
        &self,
        relay: &Relay<T>,
        account: Option<&Credential>,
    ) -> Result<Reply> {
        let (status, body) = relay.0.execute(&self.prepare(account)?)?;
        self.receive(status, &body)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Selection {
    Provider { id: String },
    Device { id: String },
}
impl Selection {
    pub fn request(&self, response: &SnapshotResponse) -> Result<Navigation> {
        let mut nav = Navigation {
            expected_revision: response.state.view_revision.unwrap_or_default(),
            direction: 1,
            ..Default::default()
        };
        match self {
            Self::Provider { id } => {
                if !response
                    .display_providers
                    .iter()
                    .flatten()
                    .any(|p| p.id == *id)
                {
                    return Err(Error::Selection);
                }
                nav.axis = "provider".into();
                nav.provider_id = Some(id.clone());
                nav.device_id = Some(
                    response
                        .state
                        .focus
                        .as_ref()
                        .ok_or(Error::Selection)?
                        .device_id
                        .clone(),
                );
            }
            Self::Device { id } => {
                if !response.devices.iter().flatten().any(|d| d.id == *id) {
                    return Err(Error::Selection);
                }
                nav.axis = "device-select".into();
                nav.device_id = Some(id.clone());
            }
        }
        nav.validate()?;
        Ok(nav)
    }
}
impl Navigation {
    /// A stale expectedRevision returns today's screen unchanged. The client
    /// must verify both IDs before announcing a successful explicit choice.
    pub fn matches(&self, next: &Activity) -> bool {
        self.device_id
            .as_ref()
            .is_none_or(|wanted| next.focus.as_ref().is_some_and(|f| f.device_id == *wanted))
            && self
                .provider_id
                .as_ref()
                .is_none_or(|wanted| next.providers.first().is_some_and(|p| p.id == *wanted))
    }
}
impl SnapshotResponse {
    pub fn filter_options(&self) -> Vec<ProviderOption> {
        let mut options = self.available_providers.clone();
        for id in &self.preferences.provider_ids {
            if !options.iter().any(|p| p.id == *id) {
                options.push(ProviderOption {
                    id: id.clone(),
                    name: id.clone(),
                    ..Default::default()
                });
            }
        }
        options
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActivityAction {
    #[default]
    None,
    Start,
    Stop,
}
/// Serializable phone-local lifecycle state. Only an explicit user start sends
/// Resume. Token rotation never undoes Stop, and relay push owns remote starts.
#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ActivityPolicy {
    pub suppressed: bool,
    /// Older records default to false. A pending stop belongs only to the
    /// computer and login recorded with this policy.
    pub pending_stop: bool,
    pub automatic: bool,
    pub idle_since: Option<f64>,
}
impl ActivityPolicy {
    pub fn stop(&mut self) {
        *self = Self {
            suppressed: true,
            pending_stop: true,
            ..Default::default()
        };
    }
    pub fn resume(&mut self) {
        *self = Self::default();
    }
    pub fn evaluate(
        &mut self,
        response: &SnapshotResponse,
        now: f64,
        active: bool,
        foreground: bool,
        permitted: bool,
    ) -> ActivityAction {
        if !foreground {
            return ActivityAction::None;
        }
        let push = response.push_configured.unwrap_or(false);
        // A stale or offline computer cannot confirm that the stopped task
        // actually finished. Wait for a fresh idle sample or an explicit Show.
        if self.suppressed {
            if !response.state.stale(now) && !response.state.has_tasks(now) {
                self.resume();
            } else if active {
                // A previously requested activity can appear after Stop.
                return ActivityAction::Stop;
            }
        }
        if response.state.has_tasks(now) {
            self.idle_since = None;
            if !push && !active && !self.suppressed && permitted {
                self.automatic = true;
                return ActivityAction::Start;
            }
        } else {
            if !active || !self.automatic || push {
                self.idle_since = None;
                self.automatic = false;
            } else if self.idle_since.is_some_and(|start| start > now) {
                self.idle_since = Some(now);
            } else if now - *self.idle_since.get_or_insert(now) >= 120. {
                self.automatic = false;
                self.idle_since = None;
                return ActivityAction::Stop;
            }
        }
        ActivityAction::None
    }
}

/// Only the local activity lifecycle travels through the separate phone
/// store. No dashboard text, provider state, credentials or requests belong
/// here. Older installations simply have no record.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivityRecord {
    version: u8,
    connection: String,
    computer: String,
    policy: ActivityPolicy,
}

#[derive(Default)]
pub struct Phone {
    credential: Option<Credential>,
    generation: u64,
    response: Option<SnapshotResponse>,
    activity_device: Option<String>,
    pub activity: ActivityPolicy,
}

impl Phone {
    pub(crate) fn stop_activity(&mut self, island: Option<&Activity>) {
        // The system can retain an Activity across a cold, offline launch.
        // Scope Stop to that same binding even before the first successful
        // dashboard read, without storing any of its display content.
        if self.response.is_none()
            && let Some(focus) = island.and_then(|state| state.focus.as_ref())
            && segment(&focus.device_id)
        {
            self.activity_device = Some(focus.device_id.clone());
        }
        self.activity.stop();
    }

    pub(crate) fn activity_record(&self) -> Option<String> {
        if !self.activity.suppressed && !self.activity.automatic {
            return None;
        }
        serde_json::to_string(&ActivityRecord {
            version: 1,
            connection: self.credential.as_ref()?.connection_id(),
            computer: self.activity_device.clone()?,
            policy: self.activity,
        })
        .ok()
    }

    pub(crate) fn restore_activity(&mut self, saved: &str) {
        let Some(credential) = self.credential.as_ref() else {
            return;
        };
        if saved.len() <= 1024
            && let Ok(record) = serde_json::from_str::<ActivityRecord>(saved)
            && record.version == 1
            && record.connection == credential.connection_id()
            && segment(&record.computer)
            && record.policy.automatic != record.policy.suppressed
            && (!record.policy.pending_stop || record.policy.suppressed)
            && record
                .policy
                .idle_since
                .is_none_or(|t| record.policy.automatic && t.is_finite() && t >= 0.)
        {
            self.activity_device = Some(record.computer);
            self.activity = record.policy;
        }
    }

    pub(crate) fn remove_cached_response(&mut self, removed: &str) -> bool {
        self.response = None;
        let removed_current = self
            .activity_device
            .as_deref()
            .is_none_or(|id| id == removed);
        if removed_current {
            self.activity_device = None;
            self.activity = ActivityPolicy::default();
        }
        removed_current
    }
    pub fn restore(&mut self, credential: Credential) {
        self.clear();
        self.credential = Some(credential);
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn credential(&self) -> Option<&Credential> {
        self.credential.as_ref()
    }
    pub fn response(&self) -> Option<&SnapshotResponse> {
        self.response.as_ref()
    }
    pub fn clear(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Default::default()
        };
    }
    pub fn apply(
        &mut self,
        generation: u64,
        next: SnapshotResponse,
        island: Option<&Activity>,
    ) -> Result<bool> {
        if self.credential.is_none() || self.generation != generation {
            return Err(Error::Cancelled);
        }
        next.validate()?;
        if self
            .response
            .as_ref()
            .is_some_and(|old| !next.state.supersedes(&old.state))
            || island.is_some_and(|current| !next.state.supersedes(current))
        {
            return Ok(false);
        }
        // Only an accepted server view can switch the current computer. A
        // failed selection, stale reply or provider change retains Stop.
        if let Some(focus) = &next.state.focus
            && !focus.device_id.is_empty()
        {
            if self.activity_device.as_ref() != Some(&focus.device_id) {
                self.activity_device = Some(focus.device_id.clone());
                self.activity.suppressed = false;
                self.activity.pending_stop = false;
                self.activity.idle_since = None;
            }
        } else if next.devices.as_ref().is_some_and(|devices| {
            !devices
                .iter()
                .any(|d| self.activity_device.as_ref() == Some(&d.id))
        }) {
            self.activity_device = None;
            self.activity = ActivityPolicy::default();
        }
        self.response = Some(next);
        Ok(true)
    }
    /// Claim on the existing account only for the same origin. For an origin
    /// change the candidate must be durably saved before ending the old login.
    pub fn enroll<T: Transport>(
        &mut self,
        relay: &Relay<T>,
        link: &PairingLink,
        save: impl FnOnce(&Credential) -> Result<()>,
    ) -> Result<Claim> {
        let claim = Command::Claim {
            payload: link.payload(),
        };
        let join = |c: &Credential| -> Result<Claim> {
            match claim.send(relay, Some(c))? {
                Reply::Claimed { claim } => Ok(claim),
                _ => Err(Error::Invalid),
            }
        };
        if let Some(current) = self.credential.as_ref()
            && current.endpoint() == link.endpoint()
        {
            return join(current);
        }
        let create = Command::Create {
            payload: link.payload(),
        };
        let Reply::Created { stored } = create.send(relay, self.credential.as_ref())? else {
            return Err(Error::Invalid);
        };
        let candidate = Credential::from_storage(&stored)?;
        let joined = match join(&candidate).and_then(|joined| save(&candidate).map(|_| joined)) {
            Ok(joined) => joined,
            Err(error) => {
                let _ = Command::DeleteAccount.send(relay, Some(&candidate));
                return Err(error);
            }
        };
        let old = self.credential.take();
        self.restore(candidate);
        if let Some(old) = old {
            let _ = Command::SignOut.send(relay, Some(&old));
        }
        Ok(joined)
    }
    /// Ordinary sign-out is local first, even when offline. Account deletion
    /// is destructive and retains local access until the relay confirms.
    pub fn sign_out<T: Transport>(&mut self, relay: &Relay<T>, delete_account: bool) -> Result<()> {
        let credential = self.credential.clone().ok_or(Error::Expired)?;
        if delete_account {
            Command::DeleteAccount.send(relay, Some(&credential))?;
            self.clear();
        } else {
            self.clear();
            Command::SignOut.send(relay, Some(&credential))?;
        }
        Ok(())
    }
}
