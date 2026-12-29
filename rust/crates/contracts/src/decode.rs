//! Decode into an allowlisted public model. Windows retains additional
//! display/restart fields on disk. They must never be copied into CLI JSON.

use crate::{
    CostUsage, Error, History, Limits, LocalUsage, Period, Profile, Provider, SCHEMA_VERSION,
    Snapshot, State, Tokens, Window, validation::valid_limits,
};
use jiff::Timestamp;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    schema_version: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    generated_at: Timestamp,
    providers: Vec<Row>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    id: String,
    name: String,
    enabled: bool,
    fidelity: Option<String>,
    plan: Option<String>,
    local_usage: Option<Local>,
    history: Option<MacHistory>,
    limits: Reading,
    account_scope: Option<String>,
    cached_limits: Option<Reading>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Local {
    scope: String,
    state: State,
    updated_at: Option<Timestamp>,
    periods_as_of: Timestamp,
    time_zone_identifier: String,
    totals: BTreeMap<Period, Tokens>,
    history_complete: Option<bool>,
    #[serde(default)]
    stale: bool,
}

#[derive(Deserialize)]
struct MacHistory {
    scope: String,
    #[serde(flatten)]
    content: History,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reading {
    id: Option<String>,
    state: State,
    updated_at: Option<Timestamp>,
    windows: Vec<Window>,
    stale_after_seconds: Option<f64>,
    message: Option<String>,
    #[serde(rename = "headlineID")]
    headline_id: Option<String>,
    plan: Option<String>,
    cost_usage: Option<CostUsage>,
    account: Option<Account>,
}

#[derive(Deserialize)]
struct Account {
    label: Option<String>,
    source: String,
    region: Option<String>,
}

impl Account {
    fn valid(&self) -> bool {
        let clean = |s: &str| {
            !s.is_empty() && s.trim() == s && s.len() <= 256 && !s.chars().any(char::is_control)
        };
        clean(&self.source)
            && self.label.as_deref().is_none_or(clean)
            && matches!(
                self.region.as_deref(),
                None | Some("global" | "bigmodel-cn")
            )
    }
}

impl Reading {
    fn project(self, id: &str, profile: Profile) -> Result<Limits, Error> {
        let stale_after_seconds = match profile {
            Profile::Mac => self.stale_after_seconds.ok_or(Error::Invalid)?,
            Profile::Windows => {
                if self.id.as_deref() != Some(id)
                    || !self.account.as_ref().is_none_or(Account::valid)
                {
                    return Err(Error::Invalid);
                }
                300.0
            }
        };
        Ok(Limits {
            state: self.state,
            updated_at: self.updated_at,
            windows: self.windows,
            stale_after_seconds,
            message: self.message,
            headline_id: self.headline_id.filter(|_| profile == Profile::Mac),
            cost_usage: self.cost_usage.filter(|_| profile == Profile::Windows),
        })
    }
}

impl Row {
    fn project(mut self, profile: Profile) -> Result<Provider, Error> {
        let (fidelity, plan, history) = match profile {
            Profile::Mac => {
                if self
                    .history
                    .as_ref()
                    .is_some_and(|history| history.scope != profile.scope())
                {
                    return Err(Error::Invalid);
                }
                (
                    self.fidelity.ok_or(Error::Invalid)?,
                    self.plan,
                    self.history.map(|h| h.content),
                )
            }
            Profile::Windows => {
                if self.account_scope.is_some_and(|s| s.chars().count() > 128) {
                    return Err(Error::Invalid);
                }
                if let Some(cached) = self.cached_limits
                    && !valid_limits(&cached.project(&self.id, profile)?, profile)
                {
                    return Err(Error::Invalid);
                }
                ("official".to_owned(), self.limits.plan.take(), None)
            }
        };
        let local_usage = if let Some(local) = self.local_usage {
            if local.scope != profile.scope() {
                return Err(Error::Invalid);
            }
            Some(LocalUsage {
                state: local.state,
                updated_at: local.updated_at,
                periods_as_of: local.periods_as_of,
                time_zone_identifier: local.time_zone_identifier,
                totals: local.totals,
                history_complete: local.history_complete.filter(|_| profile == Profile::Mac),
                stale: profile == Profile::Windows && local.stale,
            })
        } else {
            None
        };
        let limits = self.limits.project(&self.id, profile)?;
        Ok(Provider {
            id: self.id,
            name: self.name,
            enabled: self.enabled,
            fidelity,
            plan,
            local_usage,
            history,
            limits,
        })
    }
}

fn windows_utf8(bytes: &[u8]) -> Result<std::borrow::Cow<'_, [u8]>, Error> {
    // Older Windows tools can write BOM-marked UTF-8 or UTF-16.
    if let Some(body) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        return Ok(body.into());
    }
    let little = bytes.starts_with(b"\xff\xfe");
    if !little && !bytes.starts_with(b"\xfe\xff") {
        return Ok(bytes.into());
    }
    if !bytes.len().is_multiple_of(2) {
        return Err(Error::Invalid);
    }
    let units = bytes[2..].as_chunks::<2>().0.iter().map(|&value| {
        if little {
            u16::from_le_bytes(value)
        } else {
            u16::from_be_bytes(value)
        }
    });
    let text: Result<String, _> = char::decode_utf16(units).collect();
    Ok(text.map_err(|_| Error::Invalid)?.into_bytes().into())
}

impl Snapshot {
    pub fn decode(bytes: &[u8], profile: Profile) -> Result<Self, Error> {
        if bytes.len() > profile.max_bytes() {
            return Err(Error::Invalid);
        }
        let json = match profile {
            Profile::Mac => std::borrow::Cow::Borrowed(bytes),
            Profile::Windows => windows_utf8(bytes)?,
        };
        if json.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
            return Err(Error::Invalid);
        }
        let header: Header = serde_json::from_slice(&json).map_err(|_| Error::Invalid)?;
        if header.schema_version != SCHEMA_VERSION {
            return Err(Error::Unsupported);
        }
        let raw: Envelope = serde_json::from_slice(&json).map_err(|_| Error::Invalid)?;
        let snapshot = Self {
            generated_at: raw.generated_at,
            providers: raw
                .providers
                .into_iter()
                .map(|p| p.project(profile))
                .collect::<Result<Vec<_>, _>>()?,
        };
        snapshot.validate(profile)?;
        Ok(snapshot)
    }
}
