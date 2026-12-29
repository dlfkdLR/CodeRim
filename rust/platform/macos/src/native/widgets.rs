//! WidgetKit may defer a request. Only throttle ordinary data refreshes
//! here. Never let the throttle discard the last update in a burst.
use super::{DesktopState, Duration, Instant, Shell, after, services};
use objc2::MainThreadOnly;
use std::cell::Cell;

const INTERVAL: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Refresh {
    last: Cell<Option<Instant>>,
    pending: Cell<Option<Instant>>,
}

#[derive(Debug, Eq, PartialEq)]
enum Request {
    None,
    Now,
    Later(Instant, Duration),
}

impl Refresh {
    fn schedule(&self, now: Instant, urgent: bool) -> Request {
        if !urgent && let Some(last) = self.last.get() {
            let elapsed = now.saturating_duration_since(last);
            if elapsed < INTERVAL {
                let due = last + INTERVAL;
                return if self.pending.replace(Some(due)).is_none() {
                    Request::Later(due, INTERVAL - elapsed)
                } else {
                    Request::None
                };
            }
        }
        self.pending.set(None);
        self.last.set(Some(now));
        Request::Now
    }

    fn fire(&self, due: Instant, now: Instant) -> Request {
        if self.pending.get() != Some(due) {
            return Request::None;
        }
        self.schedule(now, true)
    }

    fn changed(&self, previous: &DesktopState, model: &DesktopState, now: Instant) -> Request {
        let urgent = previous.widget_revision.invalidation != model.widget_revision.invalidation
            || previous.privacy != model.privacy
            || previous.rings.len() != model.rings.len()
            || previous
                .rings
                .iter()
                .zip(&model.rings)
                .any(|(a, b)| a.id != b.id || a.state != b.state);
        if urgent
            || previous.widget_revision != model.widget_revision
            || previous.rings != model.rings
        {
            self.schedule(now, urgent)
        } else {
            Request::None
        }
    }
}

impl Shell {
    pub(super) fn start_widgets(&self) {
        // A deletion may have finished during recovery before the first frame.
        if !self.smoke && services::bundled() {
            self.request_widgets(self.widgets.schedule(Instant::now(), true));
        }
    }

    pub(super) fn update_widgets(&self, previous: &DesktopState, model: &DesktopState) {
        if !self.smoke && services::bundled() {
            self.request_widgets(self.widgets.changed(previous, model, Instant::now()));
        }
    }

    fn request_widgets(&self, request: Request) {
        match request {
            Request::None => {}
            Request::Now => {
                services::invoke(self.app.mtm(), services::Service::ReloadWidgets);
            }
            Request::Later(due, delay) => after(self.id, delay, move |shell| {
                shell.request_widgets(shell.widgets.fire(due, Instant::now()));
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_publication_reloads_without_a_change_in_quota_or_a_followup_frame() {
        let clock = Refresh::default();
        let t = Instant::now();
        let mut current = DesktopState::default();
        assert_eq!(clock.schedule(t, true), Request::Now);
        assert_eq!(clock.changed(&current, &current, t), Request::None);
        let old = current.clone();
        current.widget_revision.publication = 1;
        let due = t + INTERVAL;
        assert_eq!(
            clock.changed(&old, &current, t + Duration::from_secs(7)),
            Request::Later(due, Duration::from_secs(53))
        );
        let old = current.clone();
        current.widget_revision.publication = 2;
        assert_eq!(
            clock.changed(&old, &current, t + Duration::from_secs(8)),
            Request::None
        );
        assert_eq!(clock.fire(due, due), Request::Now);
        assert_eq!(clock.fire(due, due), Request::None);
    }

    #[test]
    fn erased_data_invalidates_queued_reload_even_with_coalesced_publications() {
        let clock = Refresh::default();
        let t = Instant::now();
        assert_eq!(clock.schedule(t, true), Request::Now);
        assert_eq!(
            clock.schedule(t, false),
            Request::Later(t + INTERVAL, INTERVAL)
        );
        let old = DesktopState::default();
        let mut new = old.clone();
        new.widget_revision.invalidation = 2;
        new.widget_revision.publication = 3;
        let cleared = t + Duration::from_secs(15);
        assert_eq!(clock.changed(&old, &new, cleared), Request::Now);
        assert_eq!(clock.changed(&new, &new, cleared), Request::None);
        let due = cleared + INTERVAL;
        assert_eq!(
            clock.schedule(cleared, false),
            Request::Later(due, INTERVAL)
        );
        assert_eq!(clock.fire(t + INTERVAL, t + INTERVAL), Request::None);
        assert_eq!(clock.fire(due, due), Request::Now);
    }
}
