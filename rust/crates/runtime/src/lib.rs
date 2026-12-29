//! Runtime coordinators own identities and worker ordering, never native UI handles.
#![forbid(unsafe_code)]
pub mod accounts;
pub mod activity;
pub mod analytics;
pub mod diagnostics;
pub mod history;
pub mod legacy;
pub mod legacy_vault;
pub mod profile;
pub mod refresh;
pub mod settings;
pub mod signin;
pub mod vault;
pub mod workers;
