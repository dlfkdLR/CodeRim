//! CodeRim's Windows tray, non-activating edge panel and settings window.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(any(windows, test))]
mod actions;
#[cfg(any(windows, test))]
mod model;

#[cfg(windows)]
mod native;
#[cfg(windows)]
pub use native::{run, self_test, verify_flow};

#[cfg(any(windows, test))]
mod notifications;
