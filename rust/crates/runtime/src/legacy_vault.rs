//! In-place migration of CodeRim's pre-Rust macOS Keychain items.
//!
//! Only the saved account's identity is linked. Source items are never
//! deleted, rewritten or stored in preferences, backups, logs or CLI output.
use crate::{
    accounts::Account,
    settings::{Settings, opaque_id},
    vault::{Vault, VaultError},
};
use coderim_contracts::provider;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use zeroize::Zeroizing;

pub type ItemBytes = Zeroizing<Vec<u8>>;

mod profiles;
mod providers;
pub use profiles::resolve;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Item<'a> {
    Codex,
    Claude,
    Ollama,
    Provider(&'a str),
}

impl<'a> Item<'a> {
    /// Do not offer a Keychain prompt for browser sessions, OAuth tokens,
    /// or file-only providers that this importer cannot safely map.
    pub fn supports(id: &str) -> bool {
        matches!(id, "codex" | "claude" | "ollama") || providers::supports(id)
    }

    pub fn for_provider(id: &'a str) -> Result<Self, VaultError> {
        match id {
            "codex" => Ok(Self::Codex),
            "claude" => Ok(Self::Claude),
            "ollama" => Ok(Self::Ollama),
            other if provider(other).is_some_and(|s| !s.fields.is_empty()) => {
                Ok(Self::Provider(other))
            }
            _ => Err(VaultError::Invalid),
        }
    }

    // Service names belong to CodeRim. Do not derive them from an arbitrary
    // file, a supplied service name or the running app's bundle identifier.
    pub fn address(self) -> Result<(&'static str, &'a str), VaultError> {
        Ok(match self {
            Self::Codex => ("com.hecholp.codexmeter.saved-codex-accounts.v1", "accounts"),
            Self::Claude => ("dev.codexmeter.saved-claude-accounts.v1", "accounts"),
            Self::Ollama => ("dev.codexmeter.ollama-api-key", "codexmeter"),
            Self::Provider(id) if Self::for_provider(id)? == self => (
                "dev.codexmeter.CodexMeter.extended-providers",
                match id {
                    "glm" => "zai",
                    "opencode-zen" => "opencode",
                    "opencode" => "opencodego",
                    "gemini-cli" => "gemini",
                    "gemini" => "antigravity",
                    _ => id,
                },
            ),
            _ => return Err(VaultError::Invalid),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Keychain access was unavailable")]
    Locked,
    #[error("Unrecognized CodeRim account data")]
    Invalid,
    #[error("The reviewed data has changed")]
    Changed,
    #[error("The account limit was reached")]
    Full,
    #[error("Could not save the new settings")]
    Commit,
    #[error("Keychain changes could not be fully undone")]
    Rollback,
}

impl From<VaultError> for Error {
    fn from(err: VaultError) -> Self {
        match err {
            VaultError::Unavailable => Self::Locked,
            VaultError::Invalid => Self::Invalid,
            VaultError::Missing => Self::Changed,
        }
    }
}

struct Data {
    entries: Vec<Account>,
    fields: BTreeMap<String, Zeroizing<String>>,
    digest: [u8; 32],
}

impl Data {
    fn read(vault: &dyn Vault, id: &str, root: &Path) -> Result<Option<Self>, Error> {
        if !Item::supports(id) {
            return Err(Error::Invalid);
        }
        let item = Item::for_provider(id)?;
        let raw = match vault.previous(item) {
            Ok(bytes) => bytes,
            Err(VaultError::Missing) => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        if raw.is_empty() || raw.len() > 4_194_304 {
            return Err(Error::Invalid);
        }
        let mut data = Self {
            entries: Vec::new(),
            fields: BTreeMap::new(),
            digest: Sha256::digest(&*raw).into(),
        };
        match item {
            Item::Codex | Item::Claude => data.entries = profiles::accounts(id, &raw, root)?,
            Item::Ollama | Item::Provider(_) => data.fields = providers::settings(id, &raw)?,
        }
        Ok(Some(data))
    }
}

/// This is a transient review inside the desktop process. Even the review
/// retains only identity labels, field names and a change detector.
#[derive(Clone, PartialEq, Eq)]
pub struct Review {
    id: String,
    pub labels: Vec<String>,
    pub skipped: usize,
    pub fields: Vec<String>,
    digest: [u8; 32],
}

impl Review {
    pub fn provider(&self) -> &str {
        &self.id
    }
    pub fn count(&self) -> usize {
        self.labels.len() + self.fields.len()
    }
}

fn load(
    vault: &dyn Vault,
    id: &str,
    root: &Path,
    settings: &Settings,
) -> Result<Option<(Review, Data)>, Error> {
    let Some(mut data) = Data::read(vault, id, root)? else {
        return Ok(None);
    };
    let monitor = settings.monitors.get(id);
    let mut existing = BTreeSet::new();
    let mut existing_sources = BTreeSet::new();
    if let Some(m) = monitor {
        for k in &m.accounts {
            let entry = Account::load(vault, id, k).map_err(|_| Error::Locked)?;
            existing.insert(entry.scope);
            if let Some(binding) = entry.previous {
                existing_sources.insert(binding);
            }
        }
    }
    let total = data.entries.len();
    data.entries.retain(|entry| {
        !existing.contains(&entry.scope)
            && entry
                .previous
                .as_ref()
                .is_some_and(|v| !existing_sources.contains(v))
    });
    if monitor.map_or(0, |m| m.accounts.len()) + data.entries.len() > 12 {
        return Err(Error::Full);
    }
    let mut skipped = total - data.entries.len();
    // A connection is atomic. Never merge an older API key with a newer
    // destination, or enable billing or collection while importing it.
    if !data.fields.is_empty() {
        let mut conflict = monitor.is_some_and(|m| !m.fields.is_empty());
        for name in &provider(id).ok_or(Error::Invalid)?.fields {
            match vault.load(id, name) {
                Ok(_) => conflict = true,
                Err(VaultError::Missing) => (),
                Err(e) => return Err(e.into()),
            }
        }
        if conflict {
            skipped += data.fields.len();
            data.fields.clear();
        }
    }
    let review = Review {
        id: id.to_owned(),
        labels: data
            .entries
            .iter()
            .map(|a| format!("{} · {}", a.label, a.workspace))
            .collect(),
        fields: data.fields.keys().cloned().collect(),
        skipped,
        digest: data.digest,
    };
    Ok(Some((review, data)))
}

pub fn review(
    vault: &dyn Vault,
    id: &str,
    root: &Path,
    prefs: &Settings,
) -> Result<Option<Review>, Error> {
    Ok(load(vault, id, root, prefs)?.map(|(review, _)| review))
}

pub fn apply(
    vault: &dyn Vault,
    review: &Review,
    root: &Path,
    prefs: &Settings,
) -> Result<Settings, Error> {
    let id = review.provider();
    if !prefs.matches_saved(root).unwrap_or(false) || review.count() == 0 {
        return Err(Error::Changed);
    }
    let (again, data) = load(vault, id, root, prefs)?.ok_or(Error::Changed)?;
    if *review != again {
        return Err(Error::Changed);
    }
    let mut next = prefs.clone();
    let mut created = Vec::new();
    let commit = (|| {
        let monitor = next.monitor(id).map_err(|_| Error::Invalid)?;
        for account in data.entries {
            let key = account
                .save(vault, id, monitor)
                .map_err(|_| Error::Commit)?;
            created.push(key);
        }
        if !data.fields.is_empty() {
            monitor.revision = opaque_id().map_err(|_| Error::Commit)?;
            monitor.paused = true;
            for (name, value) in data.fields {
                vault.create(id, &name, &value)?;
                created.push(name.clone());
                if vault.load(id, &name)?.as_str() != value.as_str() {
                    return Err(Error::Commit);
                }
                monitor.fields.insert(name);
            }
        }
        if !monitor.validate(id) {
            return Err(Error::Invalid);
        }
        // A login prompt or another instance may have changed the source.
        let source = vault.previous(Item::for_provider(id)?)?;
        if <[u8; 32]>::from(Sha256::digest(&*source)) != review.digest {
            return Err(Error::Changed);
        }
        next.save_after(root, prefs).map_err(|_| Error::Commit)
    })();
    if let Err(err) = commit {
        let mut cleanup_failed = false;
        for key in created.iter().rev() {
            cleanup_failed |= vault.remove(id, key).is_err();
        }
        return Err(if cleanup_failed { Error::Rollback } else { err });
    }
    Ok(next)
}

#[cfg(test)]
mod tests;
