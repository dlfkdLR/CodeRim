//! A provider picker's public state. No connection values reach the native sheet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ready,
    Setup,
    Checking,
    Registered,
    Failed,
    SaveFailed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub status: Status,
    pub detail: String,
    /// An opaque, account-bound action, absent while busy, paused or billable.
    pub retry: Option<String>,
}
