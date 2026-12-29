//! Credential-free companion projections and the two distinct schema-v1
//! contracts. No links to the database, provider network code or login store.
//!
//! Raw Windows restart metadata is validated at the boundary and never enters
//! a public Snapshot. Use Snapshot::encode to publish, or Snapshot::cli_json
//! for the Windows command/period projection and Mac's unabridged CLI output.

#![forbid(unsafe_code)]

mod decode;
mod encode;
#[cfg(not(target_family = "wasm"))]
mod files;
mod freshness;
mod model;
mod validation;

use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[cfg(not(target_family = "wasm"))]
pub use files::{
    default_snapshot_path, read_bounded, read_snapshot, write_atomic, write_once, write_snapshot,
};
pub use jiff::Timestamp;
pub use model::*;

pub const SCHEMA_VERSION: u32 = 1;

/// The desktop and the static guide share both language strings and the
/// routing from stable configuration keys to service-specific captions.
pub const CONNECTION_FIELDS: &str = include_str!("../resources/connection-fields.json");

pub fn connection_label_key<'a>(id: &str, key: &'a str) -> &'a str {
    match (id, key) {
        ("bedrock" | "doubao", "api_key") => "secret_access_key",
        ("windsurf", "token") => "windsurf_account",
        _ => key,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("No usage snapshot was found. Open CodeRim Preview and refresh usage.")]
    Missing,
    #[error("Update CodeRim Preview and its CLI to read this snapshot version.")]
    Unsupported,
    #[error("The usage snapshot is invalid. Refresh it in CodeRim Preview.")]
    Invalid,
    #[error("The usage snapshot is unavailable. Check local file access.")]
    Unavailable,
    #[error("The usage snapshot could not be published.")]
    Write,
}

#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Descriptor {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default)]
    pub paid: bool,
    #[serde(default)]
    pub guide: String,
    #[serde(default)]
    pub guide_ko: String,
    #[serde(default)]
    pub units: Vec<String>,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub logo: String,
}

impl Descriptor {
    /// Distinguish products in pickers without changing names in v1 output.
    pub fn display_name(&self) -> &str {
        match self.id.as_str() {
            "gemini-cli" => "Gemini CLI",
            "opencode-zen" => "OpenCode Zen",
            _ => &self.name,
        }
    }
}

/// This projection is shared by the command-line picker and validation
/// of Windows v1 snapshots. Its IDs match the native app and widget catalogs.
pub fn catalog() -> &'static [Descriptor] {
    static CATALOG: LazyLock<Vec<Descriptor>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../resources/providers.json"))
            .expect("embedded provider catalog must be valid")
    });
    &CATALOG
}

pub fn provider(id: &str) -> Option<&'static Descriptor> {
    catalog().iter().find(|descriptor| descriptor.id == id)
}
