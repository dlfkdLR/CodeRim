//! CodeRim's v1 phone/desktop relay client. Only the bounded mobile projection
//! can enter a publish job. Cloud calls are explicit and run on a worker.
//! The optional HTTP adapter is independent of the pure protocol/state layer.
//!
//! See the crate README for an engine integration example.
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

mod controller;
mod desktop;
mod envelope;
mod model;
mod phone;
mod transport;

pub use controller::{Context, Controller, Dispatch, Intent, Notice, VaultWrite};
pub use desktop::{Completion, Desktop, Event, Job};
pub use envelope::{Credential, Endpoint, Offer, PairingLink};
pub use model::{
    Activity, Device, Focus, Group, Navigation, Phase, Picker, Preference, Provider,
    ProviderOption, Session, Snapshot, SnapshotResponse, Window,
};
pub use phone::{ActivityAction, ActivityPolicy, Claim, Command, Phone, Reply, Selection};
#[cfg(all(
    feature = "http",
    any(target_os = "macos", windows, target_os = "linux")
))]
pub use transport::Https;
pub use transport::{Call, Method, Relay, Transport};

pub const DEFAULT_RELAY: &str = "https://coderim-relay.pages.dev";
pub const REQUEST_LIMIT: usize = 262_144;
pub const RESPONSE_LIMIT: usize = 524_288;
pub const PAIRING_SECONDS: i64 = 300;
pub const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("Choose an HTTPS relay origin without credentials, path or query.")]
    Origin,
    #[error("Scan a valid CodeRim pairing code.")]
    Pairing,
    #[error("The connection or pairing code has expired.")]
    Expired,
    #[error("The relay could not be reached.")]
    Offline,
    #[error("The request or response is too large.")]
    TooLarge,
    #[error("The relay response could not be read.")]
    Invalid,
    #[error("The relay rejected this operation ({0}).")]
    Rejected(u16),
    #[error("Finish the current operation before starting another.")]
    Busy,
    #[error("This action requires a current device and provider selection.")]
    Selection,
    #[error("The connection could not be stored on this device.")]
    Storage,
    #[error("The operation was cancelled.")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn valid_id(id: &str) -> bool {
    (1..=48).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}
pub(crate) fn segment(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
pub(crate) fn timestamp(t: jiff::Timestamp) -> f64 {
    t.as_nanosecond() as f64 / 1e9
}
pub(crate) fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    if bytes.len() > RESPONSE_LIMIT {
        return Err(Error::TooLarge);
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Invalid)
}
