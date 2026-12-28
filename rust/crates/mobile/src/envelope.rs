use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use url::Url;

use crate::{Error, PAIRING_SECONDS, Result, segment, timestamp};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Endpoint(String);

impl Endpoint {
    pub fn parse(value: &str) -> Result<Self> {
        let value = value.trim();
        let authority = value.strip_prefix("https://").ok_or(Error::Origin)?;
        let authority = authority.strip_suffix('/').unwrap_or(authority);
        if authority.is_empty()
            || authority.contains(['/', '\\', '@', '#', '?', '%'])
            || authority
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
            || value.len() > 448
        {
            return Err(Error::Origin);
        }
        let url = Url::parse(value).map_err(|_| Error::Origin)?;
        if url.host_str().is_none() || url.path() != "/" || url.port() == Some(0) {
            return Err(Error::Origin);
        }
        Ok(Self(url.origin().ascii_serialization()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, PartialEq)]
pub struct PairingLink {
    pub(crate) endpoint: Endpoint,
    pub(crate) id: String,
    pub(crate) secret: String,
}

impl fmt::Debug for PairingLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PairingLink([redacted])")
    }
}

impl PairingLink {
    fn new(endpoint: Endpoint, id: String, secret: String) -> Result<Self> {
        if ![&id, &secret]
            .iter()
            .all(|value| (16..=64).contains(&value.len()) && segment(value))
        {
            return Err(Error::Pairing);
        }
        let link = Self {
            endpoint,
            id,
            secret,
        };
        if link.payload().len() > 512 {
            return Err(Error::TooLarge);
        }
        Ok(link)
    }
    pub fn parse(value: &str) -> Result<Self> {
        if value.len() > 512 {
            return Err(Error::TooLarge);
        }
        let mut parts = value.split('\n');
        if parts.next() != Some("CODERIM-PAIR-1") {
            return Err(Error::Pairing);
        }
        let origin = parts.next().ok_or(Error::Pairing)?;
        let id = parts.next().ok_or(Error::Pairing)?;
        let secret = parts.next().ok_or(Error::Pairing)?;
        if parts.next().is_some() || origin != origin.trim() {
            return Err(Error::Pairing);
        }
        Self::new(Endpoint::parse(origin)?, id.into(), secret.into())
    }
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }
    /// Only for the pairing sheet or an explicit copy action. Never log this value.
    pub fn payload(&self) -> String {
        format!(
            "CODERIM-PAIR-1\n{}\n{}\n{}",
            self.endpoint.as_str(),
            self.id,
            self.secret
        )
    }
}

#[derive(Clone, Debug)]
pub struct Offer {
    pub link: PairingLink,
    pub expires_at: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawOffer {
    id: String,
    secret: String,
    expires_at: f64,
}
impl Offer {
    pub(crate) fn from_wire(
        endpoint: Endpoint,
        value: RawOffer,
        started: Timestamp,
    ) -> Result<Self> {
        let limit = timestamp(started) + PAIRING_SECONDS as f64;
        let expires_at = value.expires_at.min(limit);
        if expires_at <= timestamp(started) {
            return Err(Error::Expired);
        }
        Ok(Self {
            link: PairingLink::new(endpoint, value.id, value.secret)?,
            expires_at,
        })
    }
    pub fn expired(&self, now: Timestamp) -> bool {
        timestamp(now) >= self.expires_at
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    endpoint: String,
    token: String,
    expires_at: f64,
}

/// Save only the serialized representation to the OS secret store. The
/// original expiry is informational because the relay renews a live login.
#[derive(Clone, PartialEq)]
pub struct Credential {
    endpoint: Endpoint,
    pub(crate) token: String,
    pub(crate) expires_at: f64,
}
impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credential([redacted])")
    }
}
impl Credential {
    pub fn new(endpoint: Endpoint, token: String, expires_at: f64) -> Result<Self> {
        if token.len() < 32 || !segment(&token) || !expires_at.is_finite() || expires_at <= 0. {
            return Err(Error::Invalid);
        }
        Ok(Self {
            endpoint,
            token,
            expires_at,
        })
    }
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }
    pub fn connection_id(&self) -> String {
        format!("{:x}", Sha256::digest(self.token.as_bytes()))
    }
    pub fn to_storage(&self) -> Result<String> {
        serde_json::to_string(&Stored {
            endpoint: self.endpoint.as_str().into(),
            token: self.token.clone(),
            expires_at: self.expires_at,
        })
        .map_err(|_| Error::Storage)
    }
    pub fn from_storage(value: &str) -> Result<Self> {
        if value.len() > 4096 {
            return Err(Error::TooLarge);
        }
        let v: Stored = serde_json::from_str(value).map_err(|_| Error::Storage)?;
        Self::new(Endpoint::parse(&v.endpoint)?, v.token, v.expires_at)
    }
}
