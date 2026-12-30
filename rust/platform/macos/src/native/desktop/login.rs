//! Only invoked after an explicit selection of a saved Codex account. The
//! official tool authenticates it. Local claims bind the selection across
//! review, normal desktop shutdown and a possible credential rotation.
mod file;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use file::Home;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Unsafe,
    Changed,
    Busy,
    Backup,
}
type Result<T> = std::result::Result<T, Error>;

pub type Id = [u8; 32];

pub struct Identity {
    pub id: Id,
    pub email: String,
    pub workspace: String,
}

#[derive(Deserialize)]
struct Document<'a> {
    auth_mode: Option<&'a str>,
    #[serde(rename = "OPENAI_API_KEY")]
    api_key: Option<serde::de::IgnoredAny>,
    #[serde(borrow)]
    tokens: Tokens<'a>,
}

#[derive(Deserialize)]
struct Tokens<'a> {
    access_token: &'a str,
    refresh_token: &'a str,
    id_token: &'a str,
    account_id: &'a str,
}

#[derive(Deserialize)]
struct Claims {
    sub: String,
    email: String,
    #[serde(rename = "https://api.openai.com/auth")]
    auth: Option<Workspace>,
}

#[derive(Deserialize)]
struct Workspace {
    chatgpt_account_id: Option<String>,
}

fn parse(bytes: &[u8]) -> Result<Identity> {
    let doc: Document<'_> = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
    let t = doc.tokens;
    let valid =
        |s: &str| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control);
    if doc.api_key.is_some()
        || doc.auth_mode.is_some_and(|m| m != "chatgpt")
        || !valid(t.account_id)
        || [t.access_token, t.refresh_token, t.id_token]
            .iter()
            .any(|s| {
                s.is_empty()
                    || s.len() > 65_536
                    || s.chars().any(|c| c.is_control() || c.is_whitespace())
            })
    {
        return Err(Error::Invalid);
    }
    let mut parts = t.id_token.split('.');
    let payload = parts.nth(1).ok_or(Error::Invalid)?;
    if parts.next().is_none() || parts.next().is_some() {
        return Err(Error::Invalid);
    }
    let raw = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(payload.trim_end_matches('='))
            .map_err(|_| Error::Invalid)?,
    );
    let claims: Claims = serde_json::from_slice(&raw).map_err(|_| Error::Invalid)?;
    if !valid(&claims.email)
        || !valid(&claims.sub)
        || claims
            .auth
            .and_then(|a| a.chatgpt_account_id)
            .is_some_and(|id| id != t.account_id)
    {
        return Err(Error::Invalid);
    }
    // A plan name or a shared email address is not a workspace identity.
    let id = Sha256::new()
        .chain_update(t.account_id)
        .chain_update([0])
        .chain_update(claims.sub)
        .finalize()
        .into();
    Ok(Identity {
        id,
        email: claims.email,
        workspace: t.account_id.into(),
    })
}

pub fn identity(folder: &Path) -> Result<Option<Identity>> {
    Home::open(folder)?
        .read()?
        .map(|data| parse(&data))
        .transpose()
}

/// References only. The UI, application events, preferences and errors never
/// contain a login document. A signed-out home has no departing account.
pub struct Switch<'a> {
    pub current: &'a Path,
    pub previous: Option<Id>,
    pub target: &'a Path,
    pub selected: Id,
    pub backup: Option<&'a Path>,
}

impl Switch<'_> {
    pub fn commit(&self, valid: impl Fn() -> bool, saved: impl FnOnce() -> bool) -> Result<()> {
        let current = Home::open(self.current)?;
        let target = Home::open(self.target)?;
        current.lock()?;
        target.lock()?;
        let end = Instant::now() + Duration::from_secs(3);
        while self.previous.is_some() && current.held()? {
            if Instant::now() >= end {
                return Err(Error::Busy);
            }
            if !valid() {
                return Err(Error::Changed);
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let original = current.read()?;
        let next = target.read()?.ok_or(Error::Invalid)?;
        if !valid()
            || parse(&next)?.id != self.selected
            || Some(self.selected) == self.previous
            || original
                .as_ref()
                .map(|b| parse(b).map(|i| i.id))
                .transpose()?
                != self.previous
        {
            return Err(Error::Changed);
        }
        if let Some(old) = &original {
            let slot = Home::open(self.backup.ok_or(Error::Backup)?)?;
            slot.lock()?;
            let last = slot.read()?;
            if let Some(bytes) = &last
                && Some(parse(bytes)?.id) != self.previous
            {
                return Err(Error::Changed);
            }
            if last.as_ref() != Some(old) {
                slot.replace(last.as_deref().map(Vec::as_slice), old, &valid)?;
            }
            if slot.read()? != original || !valid() || !saved() {
                return Err(Error::Backup);
            }
        }
        current.replace(original.as_deref().map(Vec::as_slice), &next, || {
            valid() && target.read().is_ok_and(|v| v.as_ref() == Some(&next))
        })
    }
}

#[cfg(test)]
mod tests;
