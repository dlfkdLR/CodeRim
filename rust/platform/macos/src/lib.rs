//! Native AppKit adapter for the CodeRim presentation model.
//! The runtime performs disk I/O and service requests. Only value types cross
//! the channel into AppKit, and no Cocoa objects leave its main thread.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(any(target_os = "macos", test))]
mod layout;

#[cfg(any(target_os = "macos", test))]
mod links;

#[cfg(target_os = "macos")]
pub mod chime;

#[cfg(target_os = "macos")]
mod native;

#[cfg(target_os = "macos")]
pub use native::{desktop, run, self_test, verify_flow, verify_layout};

#[cfg(all(target_os = "macos", feature = "panel-bench"))]
pub use native::synthetic_panel;
