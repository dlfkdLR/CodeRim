//! Version-one DTOs use seconds since 1970. Identifiers with capital "ID"
//! are deliberately spelled exactly as in Swift, Windows and the relay.
use std::collections::HashSet;

use coderim_contracts::{Period, Profile, Snapshot as Companion, State};
use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};

use crate::{Error, MAX_SAFE_INTEGER, Result, decode, segment, timestamp, valid_id};

const MAX_TIME: f64 = 4_102_444_800.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub name: String,
    pub remaining_percent: Option<f64>,
    pub resets_at: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub state: State,
    pub windows: Vec<Window>,
    pub today_tokens: Option<i64>,
    pub local_state: State,
    pub updated_at: Option<f64>,
}

impl Provider {
    /// The relay's provider timestamp belongs to account limits. Local
    /// tokens have their own state and never make an expired quota current.
    pub fn limits_current(&self, now: f64) -> bool {
        matches!(self.state, State::Ready | State::Partial)
            && self.updated_at.is_some_and(|at| now - at <= 300.)
            && !self
                .windows
                .iter()
                .any(|w| w.resets_at.is_some_and(|at| at <= now))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Waiting,
    Working,
    Idle,
    #[default]
    Unavailable,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    #[serde(rename = "providerID")]
    pub provider_id: String,
    pub phase: Phase,
    #[serde(default)]
    pub title: String,
    pub since: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub schema_version: u32,
    pub generated_at: f64,
    pub providers: Vec<Provider>,
    pub sessions: Vec<Session>,
}

pub(crate) fn clean(value: &str, max: usize) -> String {
    value
        .trim()
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(*c,
        '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
        .take(max)
        .collect()
}
fn time_value(value: f64) -> bool {
    (0. ..=MAX_TIME).contains(&value)
}
fn reading(state: State) -> State {
    if state == State::Error {
        State::Unavailable
    } else {
        state
    }
}

impl Snapshot {
    /// All text and numeric fields are selected explicitly. Paths, account
    /// metadata, conversation content, history and raw provider messages are
    /// absent from this wire type. Task titles require separate opt-in.
    pub fn project(
        source: &Companion,
        profile: Profile,
        sessions: &[Session],
        share_titles: bool,
        now: Timestamp,
        zone: &TimeZone,
    ) -> Self {
        let current = source.clone().evaluated(profile, now, zone);
        let providers: Vec<_> = current
            .providers
            .iter()
            .filter(|p| p.enabled && valid_id(&p.id))
            .take(100)
            .map(|p| {
                let first = p.headline(profile);
                let windows = first
                    .into_iter()
                    .chain(
                        p.limits
                            .windows
                            .iter()
                            .filter(|w| first.is_none_or(|head| w.id != head.id)),
                    )
                    .take(2)
                    .map(|w| Window {
                        name: clean(&w.name, 32),
                        remaining_percent: w
                            .used_percent
                            .filter(|p| (0. ..=100.).contains(p))
                            .map(|p| 100. - p),
                        resets_at: w.resets_at.map(timestamp).filter(|v| time_value(*v)),
                    })
                    .collect();
                let local = p.local_usage.as_ref();
                let today_tokens = local
                    // The Mac collector fills all periods with zero before
                    // it has read any usage. A measured zero remains valid.
                    .filter(|usage| profile != Profile::Mac || usage.state.readable())
                    .and_then(|usage| usage.totals.get(&Period::Today))
                    .map(|v| v.total())
                    .filter(|v| (0..=MAX_SAFE_INTEGER).contains(v));
                Provider {
                    id: p.id.clone(),
                    name: clean(&p.name, 32),
                    state: if profile == Profile::Windows && p.limits.state == State::AccessDenied {
                        State::Unavailable
                    } else {
                        reading(p.limits.state)
                    },
                    windows,
                    today_tokens,
                    local_state: local.map_or(State::Unavailable, |l| {
                        if profile == Profile::Windows && l.stale {
                            State::Stale
                        } else {
                            reading(l.state)
                        }
                    }),
                    updated_at: p
                        .limits
                        .updated_at
                        .map(timestamp)
                        .filter(|v| time_value(*v)),
                }
            })
            .collect();
        let selected: HashSet<_> = providers.iter().map(|p| p.id.as_str()).collect();
        let mut sessions: Vec<_> = sessions
            .iter()
            .filter(|s| selected.contains(s.provider_id.as_str()))
            .map(|s| Session {
                provider_id: s.provider_id.clone(),
                phase: s.phase,
                title: if share_titles {
                    clean(&s.title, 60)
                } else {
                    String::new()
                },
                since: s.since.filter(|v| time_value(*v)),
            })
            .collect();
        sessions.sort_by(|a, b| {
            a.phase.cmp(&b.phase).then_with(|| {
                b.since
                    .unwrap_or_default()
                    .total_cmp(&a.since.unwrap_or_default())
            })
        });
        sessions.truncate(64);
        Self {
            schema_version: 1,
            generated_at: timestamp(now),
            providers,
            sessions,
        }
    }
    pub fn same_content(&self, other: &Self) -> bool {
        self.providers == other.providers && self.sessions == other.sessions
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preference {
    #[serde(rename = "providerIDs")]
    pub provider_ids: Vec<String>,
}

impl Preference {
    pub fn validate(&self) -> Result<()> {
        let mut seen = HashSet::new();
        if self.provider_ids.len() > 100
            || !self
                .provider_ids
                .iter()
                .all(|id| valid_id(id) && seen.insert(id))
        {
            return Err(Error::Selection);
        }
        Ok(())
    }
    pub fn includes(&self, id: &str) -> bool {
        self.provider_ids.is_empty() || self.provider_ids.iter().any(|other| other == id)
    }
    pub fn toggle(&self, available: &[ProviderOption], id: &str, enabled: bool) -> Result<Self> {
        if !available.iter().any(|option| option.id == id)
            && !self.provider_ids.iter().any(|existing| existing == id)
        {
            return Err(Error::Selection);
        }
        let mut ids = if self.provider_ids.is_empty() {
            available.iter().map(|option| option.id.clone()).collect()
        } else {
            self.provider_ids.clone()
        };
        if enabled {
            if !ids.iter().any(|old| old == id) {
                ids.push(id.into());
            }
        } else {
            ids.retain(|old| old != id);
        }
        if ids.is_empty() {
            return Err(Error::Selection);
        }
        let next = Self { provider_ids: ids };
        next.validate()?;
        Ok(next)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderOption {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_pinned: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<Phase>,
}

fn valid_options(options: &[ProviderOption], limit: usize) -> bool {
    let mut seen = HashSet::new();
    options.len() <= limit
        && options.iter().all(|option| {
            valid_id(&option.id) && seen.insert(&option.id) && option.name.len() <= 128
        })
}

fn valid_group(id: &str) -> bool {
    id.len() <= 15 && id.split('.').all(|n| matches!(n, "0" | "1" | "2"))
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub first_name: String,
    pub last_name: String,
    pub count: u32,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Picker {
    pub is_open: bool,
    pub page: u32,
    pub page_count: u32,
    pub options: Vec<ProviderOption>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<Group>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_go_back: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_current_pinned: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_pin_current: Option<bool>,
}

impl Picker {
    fn valid(&self) -> bool {
        // Server-provided IDs become SwiftUI identities and intent targets.
        // A page can contain three options or three ranges, never both.
        let groups = self.groups.as_deref().unwrap_or_default();
        let mut seen = HashSet::new();
        valid_options(&self.options, 3)
            && (self.options.is_empty() || groups.is_empty())
            && groups.len() <= 3
            && groups.iter().all(|group| {
                valid_group(&group.id)
                    && seen.insert(&group.id)
                    && (1..=100).contains(&group.count)
                    && group.first_name.len() <= 128
                    && group.last_name.len() <= 128
            })
            && self.mode.as_ref().is_none_or(|s| s.len() <= 32)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub online: bool,
    pub last_seen: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Focus {
    #[serde(rename = "deviceID")]
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub device_index: u32,
    pub device_count: u32,
    pub provider_index: u32,
    pub provider_count: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<Focus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_version: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evaluated_at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_picker: Option<Picker>,
    pub connection: String,
    pub updated_at: f64,
    pub stale_at: f64,
    pub providers: Vec<Provider>,
    pub sessions: Vec<Session>,
    pub additional_session_count: u32,
    pub working_count: u32,
    pub waiting_count: u32,
    pub unavailable_count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

impl Activity {
    pub fn stale(&self, now: f64) -> bool {
        self.connection != "connected" || now >= self.stale_at
    }
    pub fn has_tasks(&self, now: f64) -> bool {
        !self.stale(now) && (self.working_count > 0 || self.waiting_count > 0)
    }
    /// View selection precedes content version. Heartbeats and clock-driven
    /// transitions may share both, so compare evaluation time and staleAt.
    pub fn supersedes(&self, previous: &Self) -> bool {
        let current = self.view_revision.unwrap_or(0);
        let old = previous.view_revision.unwrap_or(0);
        if current != old {
            return current > old;
        }
        let current = self.data_version.unwrap_or(0.);
        let old = previous.data_version.unwrap_or(0.);
        if current != old {
            return current > old;
        }
        if let (Some(a), Some(b)) = (self.evaluated_at, previous.evaluated_at)
            && a != b
        {
            return a > b;
        }
        self.stale_at >= previous.stale_at
    }
    pub fn validate(&self) -> Result<()> {
        if !matches!(self.connection.as_str(), "offline" | "connected")
            || self.providers.len() > 100
            || self.sessions.len() > 64
            || self
                .view_revision
                .is_some_and(|r| r > MAX_SAFE_INTEGER as u64)
            || self.provider_picker.as_ref().is_some_and(|p| !p.valid())
            || self.notice.as_ref().is_some_and(|s| s.len() > 4096)
            || self.focus.as_ref().is_some_and(|f| {
                f.device_count > 16
                    || f.device_index > f.device_count
                    || (f.device_count != 0 && !segment(&f.device_id))
                    || (f.device_count == 0 && !f.device_id.is_empty())
                    || f.device_name.len() > 128
                    || f.platform.len() > 32
                    || f.provider_index > f.provider_count
                    || f.provider_count > 100
            })
        {
            return Err(Error::Invalid);
        }
        let mut seen = HashSet::new();
        for p in &self.providers {
            if !valid_id(&p.id)
                || !seen.insert(&p.id)
                || p.name.len() > 128
                || p.windows.len() > 2
                || p.updated_at.is_some_and(|t| !time_value(t))
                || p.today_tokens
                    .is_some_and(|t| !(0..=MAX_SAFE_INTEGER).contains(&t))
                || p.windows.iter().any(|w| {
                    w.name.len() > 128
                        || w.resets_at.is_some_and(|t| !time_value(t))
                        || w.remaining_percent
                            .is_some_and(|v| !(0. ..=100.).contains(&v))
                })
            {
                return Err(Error::Invalid);
            }
        }
        if !self.sessions.iter().all(|s| {
            valid_id(&s.provider_id) && s.title.len() <= 240 && s.since.is_none_or(time_value)
        }) {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotResponse {
    pub state: Activity,
    pub preferences: Preference,
    pub available_providers: Vec<ProviderOption>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_configured: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub devices: Option<Vec<Device>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_providers: Option<Vec<ProviderOption>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

impl SnapshotResponse {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let value: Self = decode(bytes)?;
        value.validate()?;
        Ok(value)
    }
    pub fn validate(&self) -> Result<()> {
        self.state.validate()?;
        self.preferences.validate()?;
        let mut ids = HashSet::new();
        if let Some(devices) = &self.devices
            && (devices.len() > 16
                || devices.iter().any(|d| {
                    !segment(&d.id)
                        || !ids.insert(&d.id)
                        || d.name.len() > 128
                        || d.platform.len() > 32
                }))
        {
            return Err(Error::Invalid);
        }
        if !valid_options(&self.available_providers, 16 * 100)
            || self
                .display_providers
                .as_ref()
                .is_some_and(|options| !valid_options(options, 100))
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Navigation {
    pub axis: String,
    pub direction: i32,
    pub expected_revision: u64,
    #[serde(rename = "providerID", skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(rename = "deviceID", skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(rename = "groupID", skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picker_version: Option<u8>,
}
impl Navigation {
    pub fn validate(&self) -> Result<()> {
        if !matches!(self.direction, -1 | 1)
            || self.expected_revision > MAX_SAFE_INTEGER as u64
            || self.picker_version.is_some_and(|v| v != 2)
            || !matches!(
                self.axis.as_str(),
                "provider"
                    | "device"
                    | "device-select"
                    | "provider-picker"
                    | "provider-page"
                    | "provider-all"
                    | "provider-back"
                    | "provider-group"
                    | "provider-pin"
            )
            || self
                .provider_id
                .as_ref()
                .is_some_and(|id| !valid_id(id) || self.axis != "provider")
            || self.device_id.as_ref().is_some_and(|id| {
                !segment(id) || (self.axis != "device-select" && self.provider_id.is_none())
            })
            || (self.axis == "device-select" && self.device_id.is_none())
            || (self.axis == "provider-group") != self.group_id.is_some()
            || self.group_id.as_ref().is_some_and(|g| !valid_group(g))
        {
            return Err(Error::Selection);
        }
        Ok(())
    }
}
