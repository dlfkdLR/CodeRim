//! Device totals and recovery guidance shared by Overview and Analytics.
use super::*;

impl App {
    pub(in crate::engine) fn source_needs_access(&self, provider: &Provider) -> bool {
        let id = &provider.id;
        self.failed.contains(id)
            || self.missing_sources(id)
            || provider
                .local_usage
                .as_ref()
                .is_some_and(|l| matches!(l.state, State::AccessDenied | State::Error))
    }

    pub(super) fn missing_sources(&self, id: &str) -> bool {
        self.stats.get(id).is_some_and(|s| s.unavailable > 0)
            || self
                .analysis
                .as_ref()
                .is_some_and(|r| r.stats.unavailable > 0)
    }
}
