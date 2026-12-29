//! The pane owns a transient navigation stack. Session keys, search strings
//! and per-card expansion never go to the preferences file or an action ID.
use super::*;
mod list;
use analytics::{IntervalStyle, Range};
use coderim_domain::periods::Period;
use coderim_presentation::usage::SearchScope;
use coderim_storage::{Dimension, Group};
pub(super) use list::{Labels, ListIndex};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Overview,
    #[default]
    Analytics,
    Limits,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Detail {
    Usage,
    Projects,
    Sessions,
    Project,
    Session,
    Model,
    Account(Period),
}

#[derive(Default, Clone)]
pub(super) struct Screen {
    pub tab: Tab,
    pub detail: Option<Detail>,
    pub destination: u64,
    pub by_model: bool,
    pub show_analysis: bool,
    pub search_scope: SearchScope,
    pub query: String,
    search_origin: Option<Box<(Screen, Selection)>>,
    range_slot: Option<usize>,
    pub show_limits: bool,
    pub periods: BTreeSet<usize>,
    pub sessions: BTreeSet<String>,
    pub more_sessions: bool,
    pub session_page: usize,
    pub project_page: usize,
    pub model_page: usize,
    pub index_page: usize,
    pub activity: BTreeMap<String, (Option<usize>, Option<usize>)>,
}

impl Screen {
    pub fn reset_results(&mut self) {
        self.sessions.clear();
        self.more_sessions = false;
        self.session_page = 0;
        self.project_page = 0;
        self.model_page = 0;
        self.index_page = 0;
        self.activity.clear();
    }
}

#[derive(Default)]
pub(super) struct Navigation {
    pub current: Screen,
    home_tab: Tab,
    pub lists: ListIndex,
    history: Vec<(Screen, Selection)>,
    serial: u64,
    pub generation: u64,
    pub epoch: u64,
    ranges: [Option<Range>; 3],
    pub expanded_limits: BTreeSet<String>,
    pub failed_add: Option<String>,
}

impl Navigation {
    pub fn for_profile(profile: Profile) -> Self {
        let mut nav = Self::default();
        if profile == Profile::Mac {
            nav.home_tab = Tab::Overview;
            nav.current.tab = nav.home_tab;
        }
        nav
    }

    pub fn reset(&mut self) {
        self.history.clear();
        self.current = Screen {
            tab: self.home_tab,
            ..Default::default()
        };
        self.epoch = self.epoch.wrapping_add(1);
        self.ranges = [None; 3];
        self.expanded_limits.clear();
        self.failed_add = None;
        self.advance();
    }

    pub fn clear_search(&mut self) {
        self.current.search_origin = None;
        self.current.query.clear();
    }

    pub fn origins(&self) -> Vec<u64> {
        self.history
            .iter()
            .map(|(s, _)| s)
            .chain([&self.current])
            .flat_map(|s| {
                std::iter::once(s.destination)
                    .chain(s.search_origin.as_ref().map(|origin| origin.0.destination))
            })
            .collect()
    }

    fn advance(&mut self) {
        self.serial = self.serial.wrapping_add(1);
        self.current.destination = self.serial;
    }

    pub fn can_go_back(&self) -> bool {
        !self.history.is_empty()
    }

    pub fn visited(&self, id: &str) -> bool {
        self.history
            .iter()
            .any(|(_, selection)| selection.session.as_deref() == Some(id))
    }

    pub fn switch(&mut self, tab: Tab) {
        if self.current.tab != tab {
            self.current.tab = tab;
            self.advance();
        }
    }
}

fn dimension(key: &str) -> Option<Dimension> {
    match key {
        "project" => Some(Dimension::Project),
        "session" => Some(Dimension::Session),
        "model" => Some(Dimension::Model),
        _ => None,
    }
}

fn period(key: &str) -> Option<Period> {
    match key {
        "today" => Some(Period::Today),
        "week" => Some(Period::Week),
        "month" => Some(Period::Month),
        "all" => Some(Period::AllTime),
        _ => None,
    }
}

fn set_member<T: Ord>(set: &mut BTreeSet<T>, value: T) {
    if !set.remove(&value) {
        set.insert(value);
    }
}

impl App {
    /// Keep the current range when it is available at the destination.
    /// Calendar ranges only belong to detail pages on the Mac.
    pub(super) fn reset_usage_filters(&mut self) {
        let mac = self.paths.profile == Profile::Mac;
        let nav = &mut self.usage;
        self.selection = if mac
            && nav.current.detail.is_none()
            && matches!(self.selection.range, Range::Calendar(_))
        {
            Selection::default()
        } else {
            Selection {
                range: self.selection.range,
                intervals: self.selection.intervals,
                ..Selection::default()
            }
        };
        if self.section == Section::Usage {
            self.search.clear();
        }
        nav.clear_search();
        if mac {
            nav.current.reset_results();
            // Replace the scoped page in place. Back still leads to the
            // original list, with its own search, expansion and scroll.
            if matches!(
                nav.current.detail,
                Some(Detail::Session | Detail::Project | Detail::Model)
            ) {
                nav.current.detail = Some(Detail::Usage);
                nav.advance();
            }
        }
    }

    pub(super) fn push_usage(&mut self, detail: Detail, selection: Selection) {
        let search_changed = self.search != selection.search;
        let nav = &mut self.usage;
        if nav.history.len() == 64 {
            nav.history.remove(0);
        }
        nav.history
            .push((nav.current.clone(), self.selection.clone()));
        nav.current.detail = Some(detail);
        nav.current.show_analysis = false;
        nav.current.range_slot = None;
        nav.current.search_origin = None;
        nav.current.query.clone_from(&selection.search);
        self.search.clone_from(&selection.search);
        nav.current.reset_results();
        nav.advance();
        if self.selection != selection || search_changed {
            self.selection = selection;
            self.analyze();
        }
    }

    pub(super) fn usage_search_scope(&self) -> SearchScope {
        if !self.prefs.show_sessions
            || matches!(
                self.usage.current.detail,
                Some(Detail::Projects | Detail::Session)
            )
        {
            SearchScope::Usage
        } else {
            self.usage.current.search_scope
        }
    }

    pub(super) fn usage_search(&mut self, query: String) {
        if !self.prefs.show_detail || matches!(self.usage.current.detail, Some(Detail::Account(_)))
        {
            return;
        }
        let nav = &mut self.usage;
        if query.is_empty()
            && let Some(origin) = nav.current.search_origin.take()
        {
            (nav.current, self.selection) = *origin;
        } else {
            if !query.is_empty() && nav.current.query.is_empty() {
                nav.current.search_origin =
                    Some(Box::new((nav.current.clone(), self.selection.clone())));
                nav.advance();
            }
            if !query.is_empty() && nav.current.detail.is_none() {
                nav.current.tab = Tab::Analytics;
            }
            nav.current.query = query;
            nav.current.reset_results();
            self.selection.search = match self.usage_search_scope() {
                SearchScope::Sessions => String::new(),
                SearchScope::Usage => self.usage.current.query.clone(),
            };
        }
        self.search.clone_from(&self.usage.current.query);
        // Match permitted source IDs in the same snapshot as the list. A
        // session-only search always leaves the aggregate predicate empty.
        self.analyze();
    }

    fn select_usage_group(&mut self, dim: Dimension, group: &Group) {
        if group.key == "unknown" {
            return;
        }
        let mut next = self.selection.clone();
        let detail = match dim {
            Dimension::Project if self.prefs.show_projects => {
                next.project = Some(group.key.clone());
                next.dimension = if self.prefs.show_sessions {
                    Dimension::Session
                } else {
                    Dimension::Model
                };
                Detail::Project
            }
            Dimension::Session if self.prefs.show_sessions => {
                next.session = Some(group.key.clone());
                next.dimension = Dimension::Model;
                Detail::Session
            }
            Dimension::Model => {
                next.model = Some(group.key.clone());
                next.dimension = Dimension::Day;
                Detail::Model
            }
            _ => return,
        };
        if self.selection != next {
            self.push_usage(detail, next);
        }
    }

    /// Graph links use indices scoped to the accepted report. A late click
    /// cannot select a different row after filtering or reordering.
    fn usage_group_action(&mut self, parts: &[&str]) {
        let [action, kind, index, generation, rest @ ..] = parts else {
            return;
        };
        if generation.parse::<u64>().ok() != Some(self.usage.generation) {
            return;
        }
        let Some(dim) = dimension(kind) else {
            return;
        };
        let Some(report) = &self.analysis else {
            return;
        };
        let Some(group) = index
            .parse::<usize>()
            .ok()
            .and_then(|i| report.groups(dim).get(i))
        else {
            return;
        };
        match *action {
            "pick" => self.select_usage_group(dim, &group.clone()),
            "expand" if dim == Dimension::Session && self.prefs.show_sessions => {
                set_member(&mut self.usage.current.sessions, group.key.clone());
            }
            "child" | "parent"
                if dim == Dimension::Session
                    && self.prefs.show_agents
                    && self.prefs.show_sessions =>
            {
                let target = if *action == "parent" {
                    group.parent_id.as_ref()
                } else {
                    rest.first()
                        .and_then(|n| n.parse::<usize>().ok())
                        .and_then(|i| report.data.children.get(&group.key)?.get(i))
                };
                if let Some(id) = target
                    && id != &group.key
                    && !self.usage.visited(id)
                    && self.selection.session.as_ref() != Some(id)
                {
                    let selection = Selection {
                        range: self.selection.range,
                        intervals: self.selection.intervals,
                        bucket: self.selection.bucket.clone(),
                        session: Some(id.clone()),
                        ..Default::default()
                    };
                    self.push_usage(Detail::Session, selection);
                }
            }
            _ => {}
        }
    }

    pub(super) fn usage_action(&mut self, arg: &str) {
        if self.section != Section::Usage || self.paths.profile != Profile::Mac {
            return;
        }
        let parts = arg.split('/').collect::<Vec<_>>();
        let command = parts[0];
        let key = parts.get(1).copied().unwrap_or("");
        if command == "back" {
            if let Some((screen, selection)) = self.usage.history.pop() {
                self.usage.current = screen;
                if self.selection != selection || self.search != self.usage.current.query {
                    self.search.clone_from(&self.usage.current.query);
                    self.selection = selection;
                    self.analyze();
                }
            } else if self.usage.current.detail.is_some() {
                // The first 64 ancestors may have expired. Return to a
                // useful, unfiltered root instead of leaving a dead button.
                let tab = self.usage.current.tab;
                self.usage.reset();
                self.usage.current.tab = tab;
                self.search.clear();
                self.selection = Selection::default();
                self.analyze();
            }
            return;
        }
        if self.usage.current.detail.is_none() {
            match command {
                "all-limits" if self.usage.current.tab == Tab::Limits => {
                    self.usage.current.show_limits = !self.usage.current.show_limits;
                    return;
                }
                "overview" => return self.usage.switch(Tab::Overview),
                "analytics" if self.prefs.show_detail => return self.usage.switch(Tab::Analytics),
                "limits" => return self.usage.switch(Tab::Limits),
                _ => {}
            }
        }
        if command == "account"
            && let Some(p) = period(key)
            && self
                .services
                .get(self.source.as_str())
                .is_some_and(|s| s.account_consent && s.account.is_some())
        {
            self.push_usage(Detail::Account(p), self.selection.clone());
            return;
        }
        if !self.prefs.show_detail || !self.services.contains_key(self.source.as_str()) {
            return;
        }
        match command {
            "search"
                if self.prefs.show_sessions
                    && !matches!(
                        self.usage.current.detail,
                        Some(Detail::Projects | Detail::Session | Detail::Account(_))
                    ) =>
            {
                let scope = match key {
                    "sessions" => SearchScope::Sessions,
                    "usage" => SearchScope::Usage,
                    _ => return,
                };
                self.usage.current.search_scope = scope;
                if !self.search.is_empty() {
                    self.usage_search(self.search.clone());
                }
            }
            "show-analysis"
                if matches!(
                    self.usage.current.detail,
                    Some(Detail::Projects | Detail::Sessions)
                ) =>
            {
                self.usage.current.show_analysis = !self.usage.current.show_analysis;
            }
            "projects" if self.prefs.show_projects => {
                self.push_usage(Detail::Projects, self.selection.clone());
            }
            "open" => {
                let mut selection = Selection::default();
                let slot = match key {
                    "usage" => Some(0),
                    "projects" => Some(1),
                    "sessions" => Some(2),
                    _ => None,
                };
                let detail = match key {
                    "usage" => Detail::Usage,
                    "projects" if self.prefs.show_projects => {
                        selection.dimension = Dimension::Project;
                        selection.range = Range::Thirty;
                        Detail::Projects
                    }
                    "sessions" if self.prefs.show_sessions => {
                        selection.dimension = Dimension::Session;
                        selection.range = Range::All;
                        Detail::Sessions
                    }
                    _ => {
                        let Some(p) = period(key) else {
                            return;
                        };
                        selection.range = if p == Period::AllTime {
                            Range::All
                        } else {
                            Range::Calendar(p)
                        };
                        selection.intervals = IntervalStyle::Calendar;
                        Detail::Usage
                    }
                };
                if let Some(range) = slot.and_then(|i| self.usage.ranges[i]) {
                    selection.range = range;
                }
                if selection.range == Range::All {
                    selection.intervals = IntervalStyle::Calendar;
                    self.schedule_activity(true);
                }
                self.push_usage(detail, selection);
                self.usage.current.range_slot = slot;
                self.usage.current.search_scope = SearchScope::Sessions;
            }
            "period" => {
                let Some(p) = period(key) else {
                    return;
                };
                set_member(&mut self.usage.current.periods, p as usize);
            }
            "range" => {
                let range = match key {
                    "7" => Range::Seven,
                    "30" => Range::Thirty,
                    "all" => Range::All,
                    _ => match period(key) {
                        Some(p) => Range::Calendar(p),
                        None => return,
                    },
                };
                if self.selection.range != range {
                    if let Some(slot) = self.usage.current.range_slot {
                        self.usage.ranges[slot] = Some(range);
                    }
                    self.selection.range = range;
                    self.selection.bucket = None;
                    self.selection.intervals = if range == Range::All {
                        IntervalStyle::Calendar
                    } else {
                        IntervalStyle::Auto
                    };
                    self.usage.current.reset_results();
                    self.analyze();
                    if range == Range::All {
                        self.schedule_activity(true);
                    }
                }
            }
            "interval" if self.selection.range == Range::All => {
                let style = match key {
                    "calendar" => IntervalStyle::Calendar,
                    "auto" => IntervalStyle::Auto,
                    _ => return,
                };
                if style != self.selection.intervals {
                    self.selection.intervals = style;
                    self.selection.bucket = None;
                    self.analyze();
                }
            }
            "group" if matches!(key, "tokens" | "model") => {
                self.usage.current.by_model = key == "model"
            }
            "clear-date" => {
                self.selection.bucket = None;
                self.analyze();
            }
            "session-only" if self.selection.session.is_some() && self.prefs.show_sessions => {
                let mut next = Selection {
                    session: self.selection.session.clone(),
                    ..Default::default()
                };
                if matches!(self.selection.range, Range::Seven | Range::Thirty) {
                    next.range = self.selection.range;
                }
                self.push_usage(Detail::Session, next);
            }
            "pick" | "expand" | "child" | "parent" => self.usage_group_action(&parts),
            "more" => self.usage.current.more_sessions = !self.usage.current.more_sessions,
            "page" => {
                let screen = &mut self.usage.current;
                let page = match key {
                    "sessions" => &mut screen.session_page,
                    "projects" => &mut screen.project_page,
                    "models" => &mut screen.model_page,
                    "index" => &mut screen.index_page,
                    _ => return,
                };
                match parts.get(2) {
                    Some(&"next") => *page = page.saturating_add(1),
                    Some(&"prev") => *page = page.saturating_sub(1),
                    _ => {}
                }
            }
            "activity" => self.select_activity_series(&parts),
            _ => {}
        }
    }

    fn select_activity_series(&mut self, parts: &[&str]) {
        let [_, name, kind, index] = parts else {
            return;
        };
        let Some(data) = self.visible_conversation() else {
            return;
        };
        let graph = match *name {
            "tools" => &data.tools,
            "skills" => &data.skills,
            "messages" => &data.messages,
            _ => return,
        };
        let Ok(n) = index.parse::<usize>() else {
            return;
        };
        let days = data.days.len();
        let series = graph.series.len();
        let entry = self
            .usage
            .current
            .activity
            .entry((*name).into())
            .or_default();
        let slot = match *kind {
            "day" if n < days => &mut entry.0,
            "series" if n < series => &mut entry.1,
            _ => return,
        };
        *slot = (*slot != Some(n)).then_some(n);
    }
}
