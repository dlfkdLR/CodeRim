//! A widget selects an existing view only. Resolve against current state,
//! since an extension's timeline can outlive its provider or account.
use super::usage::{Detail, Tab};
use super::*;
use analytics::{IntervalStyle, Range};
use coderim_domain::periods::Period;
use coderim_presentation::widget::{Page, Route};

impl App {
    pub(super) fn open_widget(&mut self, route: Route) {
        self.section = Section::Usage;
        self.search.clear();
        self.provider_search.clear();
        self.selected = None;
        self.selection = Selection::default();
        self.usage.reset();
        let id = route.provider;
        if self.prefs.privacy
            || contract::provider(&id).is_none()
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
        match route.page {
            Page::Limits | Page::Overview => {
                self.source = source;
                self.usage.current.tab = if route.page == Page::Limits {
                    Tab::Limits
                } else {
                    Tab::Overview
                };
            }
            Page::History | Page::Today if self.prefs.show_detail => {
                self.source = source;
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
            _ => {}
        }
        self.analyze();
    }
}
