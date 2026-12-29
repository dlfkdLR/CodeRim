//! CodeRim mobile relay. All protocol decisions, SQL statements, rate limits
//! and APNs state transitions live in Rust. A call is synchronous. Network
//! deliveries return receipts which are reconciled in a later transaction.
#![deny(unsafe_op_in_unsafe_fn)]

use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error {
    pub status: u16,
    pub code: &'static str,
}
pub type Result<T> = std::result::Result<T, Error>;

pub const INTERNAL: Error = Error::new(500, "internal_error");
pub const INVALID: Error = Error::new(400, "invalid_request");
pub const EXPIRED: Error = Error::new(401, "pairing_expired");
pub const LIMIT: Error = Error::new(429, "try_again_later");

impl Error {
    pub const fn new(status: u16, code: &'static str) -> Self {
        Self { status, code }
    }
}

impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        INTERNAL
    }
}

/// Only SQL bindings, system entropy/crypto and locale collation leave Rust.
/// Implementations must complete the requested call synchronously.
pub trait Platform {
    fn invoke(&self, operation: &'static str, input: Value) -> Result<Value>;
}

pub fn require(condition: bool, code: &'static str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::new(400, code))
    }
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or_default()
}
fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn field(value: &Value, key: &str) -> Result<String> {
    value[key].as_str().map(str::to_owned).ok_or(INTERNAL)
}
fn yes(value: &Value) -> bool {
    value.as_bool().unwrap_or_default()
}
fn remove(value: &mut Value, name: &str) {
    if let Some(object) = value.as_object_mut() {
        object.remove(name);
    }
}

fn timestamp(n: f64) -> Value {
    if n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0 {
        json!(n as i64)
    } else {
        json!(n)
    }
}
fn safe_integer(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|n| n.abs() <= 9_007_199_254_740_991.0 && n.fract() == 0.0)
}

pub mod model;
pub mod pairing;
pub mod picker;
pub mod store;
pub use store::Store;
pub mod budget;
#[derive(Clone, Copy, Default)]
struct Presence {
    received: f64,
    generated: f64,
}
pub struct Relay {
    store: Store,
    budget: budget::Budget,
    push_configured: bool,
    seen: std::collections::BTreeMap<String, Presence>,
}

impl Relay {
    pub fn new(platform: impl Platform + 'static) -> Self {
        Self {
            store: Store(Box::new(platform)),
            budget: budget::Budget::default(),
            push_configured: false,
            seen: Default::default(),
        }
    }
}

mod account;
mod activities;
mod bridge;
mod delivery;
mod router;
#[cfg(test)]
mod tests;
#[cfg(target_arch = "wasm32")]
mod wasm;
