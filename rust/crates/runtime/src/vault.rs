//! Preview-only service namespace. User-entered connection details and
//! profile references are never read from another application's keychain.
use super::settings::{Monitor, valid_id};
use coderim_contracts::provider;
use std::collections::BTreeMap;
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum VaultError {
    #[error("OS credential store unavailable")]
    Unavailable,
    #[error("connection details missing")]
    Missing,
    #[error("invalid connection details")]
    Invalid,
}

pub trait Vault: Send + Sync {
    fn load(&self, id: &str, field: &str) -> Result<String, VaultError>;
    fn store(&self, id: &str, field: &str, value: &str) -> Result<(), VaultError>;
    fn remove(&self, id: &str, field: &str) -> Result<(), VaultError>;
    fn config(&self, id: &str, monitor: &Monitor) -> Result<BTreeMap<String, String>, VaultError> {
        if !monitor.validate(id) {
            return Err(VaultError::Invalid);
        }
        monitor
            .fields
            .iter()
            .filter(|k| {
                !k.starts_with("oauth_client_")
                    && !matches!(k.as_str(), "profile_token" | "profile_account")
            })
            .map(|k| Ok((k.clone(), self.load(id, k)?)))
            .collect()
    }
}

pub struct SystemVault {
    ns: String,
}
impl SystemVault {
    pub fn new(namespace: &str) -> Result<Self, VaultError> {
        if !valid_id(namespace) {
            return Err(VaultError::Invalid);
        }
        Ok(Self {
            ns: format!("app.coderim.preview.{namespace}"),
        })
    }
    #[cfg(any(windows, target_os = "macos"))]
    fn entry(&self, id: &str, field: &str) -> Result<keyring::Entry, VaultError> {
        if id == "mobile" && field == "pairing" {
            return keyring::Entry::new(&self.ns, "mobile-pairing")
                .map_err(|_| VaultError::Unavailable);
        }
        let schema = provider(id).ok_or(VaultError::Invalid)?;
        if !schema.fields.iter().any(|k| k == field)
            && !(id == "codex" && matches!(field, "profile_token" | "profile_account"))
            && !valid_id(field)
        {
            return Err(VaultError::Invalid);
        }
        keyring::Entry::new(&self.ns, &format!("{id}-{field}")).map_err(|_| VaultError::Unavailable)
    }
}
#[cfg(any(windows, target_os = "macos"))]
impl Vault for SystemVault {
    fn load(&self, id: &str, field: &str) -> Result<String, VaultError> {
        self.entry(id, field)?
            .get_password()
            .map_err(|err| match err {
                keyring::Error::NoEntry => VaultError::Missing,
                _ => VaultError::Unavailable,
            })
    }
    fn store(&self, id: &str, field: &str, value: &str) -> Result<(), VaultError> {
        if value.is_empty() || value.len() > 16_384 || value.chars().any(char::is_control) {
            return Err(VaultError::Invalid);
        }
        self.entry(id, field)?
            .set_password(value)
            .map_err(|_| VaultError::Unavailable)
    }
    fn remove(&self, id: &str, field: &str) -> Result<(), VaultError> {
        match self.entry(id, field)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(VaultError::Unavailable),
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
impl Vault for SystemVault {
    fn load(&self, id: &str, _: &str) -> Result<String, VaultError> {
        let _ = (&self.ns, provider(id));
        Err(VaultError::Unavailable)
    }
    fn store(&self, _: &str, _: &str, _: &str) -> Result<(), VaultError> {
        Err(VaultError::Unavailable)
    }
    fn remove(&self, _: &str, _: &str) -> Result<(), VaultError> {
        Err(VaultError::Unavailable)
    }
}
