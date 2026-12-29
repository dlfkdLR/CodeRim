//! Only opaque notification serials leave the engine. A banner for one
//! service must never select a different provider or follow a later login.
use super::*;
use coderim_presentation::widget::{Page, Route};

struct LimitWindow {
    id: String,
    group: Option<String>,
    duration: i64,
    resets: Option<Timestamp>,
}

impl From<&contract::Window> for LimitWindow {
    fn from(window: &contract::Window) -> Self {
        Self {
            id: window.id.clone(),
            group: window.group.clone(),
            duration: window.duration_minutes,
            resets: window.resets_at,
        }
    }
}

impl LimitWindow {
    fn matches(&self, window: &contract::Window) -> bool {
        self.id == window.id
            && self.group == window.group
            && self.duration == window.duration_minutes
    }
}

pub(super) struct LimitLink {
    pub(super) provider: String,
    scope: String,
    owner: providers::MeasuredAccount,
    alert: Alert,
    windows: Vec<LimitWindow>,
}

impl LimitLink {
    fn valid(&self, app: &App, now: Timestamp) -> bool {
        let id = self.provider.as_str();
        let Some(service) = app.services.get(id) else {
            return false;
        };
        let row = &service.provider;
        if app.paths.profile != Profile::Mac
            || app.clear_pending(id)
            || !app.prefs.allows_limits(id)
            || app.prefs.monitors.get(id).is_none_or(|m| {
                m.paused || (self.alert != Alert::Recovered && (!app.prefs.thresholds || m.muted))
            })
            || service.scope() != self.scope
            || service.measured_account() != &self.owner
            || row.limits.state != State::Ready
            || row.limits.expired(id, Profile::Mac, now)
        {
            return false;
        }
        !self.windows.is_empty()
            && self.windows.iter().all(|target| {
                if target.resets.is_some_and(|deadline| deadline <= now) {
                    return false;
                }
                let mut matches = row.limits.windows.iter().filter(|w| target.matches(w));
                let Some(window) = matches.next() else {
                    return false;
                };
                matches.next().is_none()
                    && window.used_percent.is_some_and(|used| match self.alert {
                        Alert::Threshold(tier) => {
                            used >= f64::from(tier) && row.headline(Profile::Mac) == Some(window)
                        }
                        Alert::Recovered => used < 100.,
                    })
            })
    }
}

impl App {
    pub(super) fn link_limit_alert(&mut self, id: &str, alert: Alert) {
        let Some(service) = self.services.get(id) else {
            return;
        };
        if self.paths.profile != Profile::Mac {
            return;
        }
        let row = &service.provider;
        let windows = match alert {
            Alert::Threshold(_) => row
                .headline(Profile::Mac)
                .into_iter()
                .map(LimitWindow::from)
                .collect(),
            Alert::Recovered => service
                .recovered_windows()
                .iter()
                .filter_map(|&index| row.limits.windows.get(index))
                .map(LimitWindow::from)
                .collect(),
        };
        let link = LimitLink {
            provider: id.into(),
            scope: service.scope().to_owned(),
            owner: service.measured_account().clone(),
            alert,
            windows,
        };
        // At most the latest crossing of each tier and one recovery per
        // service survive. Repeated checks do not grow the routing table.
        self.limit_links
            .retain(|_, old| old.provider != id || old.alert != alert);
        self.limit_links.insert(self.serial, link);
    }

    pub(super) fn live_limit_alerts(&self, now: Timestamp) -> BTreeSet<u64> {
        self.limit_links
            .iter()
            .filter_map(|(serial, link)| link.valid(self, now).then_some(*serial))
            .collect()
    }

    pub(super) fn retire_limit_alerts(&mut self) {
        if self.paths.profile != Profile::Mac
            || (self.limit_links.is_empty() && self.notice.as_ref().is_none_or(|n| n.task))
        {
            return;
        }
        let live = self.live_limit_alerts(Timestamp::now());
        self.limit_links.retain(|serial, _| live.contains(serial));
        if self
            .notice
            .as_ref()
            .is_some_and(|note| !note.task && !live.contains(&note.serial))
        {
            self.notice = None;
        }
    }

    /// The dispatch guard already checked the serial and any open sheets.
    pub(super) fn open_limit_alert(&mut self, serial: u64) {
        let Some(link) = self.limit_links.get(&serial) else {
            return;
        };
        let id = link.provider.clone();
        let head = self.services[&id].provider.headline(Profile::Mac);
        let reveal = link.alert == Alert::Recovered
            && !self.prefs.show_extra
            && link
                .windows
                .iter()
                .any(|target| head.is_none_or(|h| !target.matches(h)));
        self.open_widget(Route {
            provider: id.clone(),
            page: Page::Limits,
        });
        if reveal && let Some(scope) = self.notch_scope(&id) {
            let surface = if self.section == Section::Usage {
                "usage"
            } else {
                "detail"
            };
            self.toggle_extra_limits(&format!("{surface}/{id}/{scope}"));
        }
        self.request(Effect::ShowSettings, Response::Native);
    }
}
