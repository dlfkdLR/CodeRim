//! A widget selects an existing view only. Resolve against current state,
//! since an extension's timeline can outlive its provider or account.
use super::usage::{Detail, Tab};
use super::*;
use analytics::{IntervalStyle, Range};
use coderim_domain::periods::Period;
use coderim_presentation::widget::{Page, Route};

impl App {
    /// A widget or local task opens its own Usage destination. Back
    /// should never restore a search or filter from a different provider.
    pub(super) fn begin_usage_route(&mut self) {
        self.section = Section::Usage;
        self.search.clear();
        if self.paths.profile == Profile::Mac {
            self.provider_search.clear();
            self.catalog.parent = None;
            self.catalog.focus_history = false;
            self.selected = None;
        }
        self.selection = Selection::default();
        self.usage.reset();
    }

    pub(super) fn open_widget(&mut self, route: Route) {
        self.begin_usage_route();
        let id = route.provider;
        if contract::provider(&id).is_none()
            || !self.services.contains_key(&id)
            || !self.prefs.ordered.contains(&id)
            || self.clear_pending(&id)
        {
            self.analyze();
            return;
        }
        let Some(source) = local_source(&id) else {
            if matches!(route.page, Page::Limits | Page::Overview) {
                self.section = Section::Providers;
                self.selected = Some(id);
            }
            self.analyze();
            return;
        };
        // Even when detailed analytics are hidden, the overview belongs
        // to the connected provider named by the widget.
        self.source = source;
        match route.page {
            Page::Limits => self.usage.current.tab = Tab::Limits,
            Page::History | Page::Today if self.prefs.show_detail => {
                let (range, intervals) = match route.page {
                    Page::Today => (Range::Calendar(Period::Today), IntervalStyle::Calendar),
                    _ => (Range::Thirty, IntervalStyle::Auto),
                };
                self.push_usage(
                    Detail::Usage,
                    Selection {
                        range,
                        intervals,
                        ..Selection::default()
                    },
                );
                return;
            }
            _ => self.usage.current.tab = Tab::Overview,
        }
        self.analyze();
    }
}
