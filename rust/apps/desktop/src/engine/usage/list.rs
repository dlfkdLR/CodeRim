//! Compute one ranking index on the read worker. Its row numbers are valid
//! only for the report accepted with the same ticket. No labels are retained.
use super::*;
use std::{borrow::Cow, collections::HashMap};

#[derive(Default)]
pub(in crate::engine) struct ListIndex {
    pub matches: Option<Vec<usize>>,
    pub sessions: Vec<bool>,
    pub projects: Vec<bool>,
}

pub(in crate::engine) struct Labels {
    sessions: bool,
    projects: bool,
    time: bool,
    ko: bool,
}

fn duplicates<'a>(labels: impl ExactSizeIterator<Item = Cow<'a, str>>) -> Vec<bool> {
    let mut seen = HashMap::with_capacity(labels.len());
    let mut repeated = vec![false; labels.len()];
    for (i, label) in labels.enumerate() {
        if let Some(previous) = seen.insert(label, i) {
            repeated[previous] = true;
            repeated[i] = true;
        }
    }
    repeated
}

impl Labels {
    pub fn new(prefs: &Settings) -> Self {
        Self {
            sessions: prefs.show_sessions && !prefs.privacy,
            projects: prefs.show_projects && !prefs.privacy,
            time: prefs.show_time && !prefs.privacy,
            ko: prefs.ko,
        }
    }

    pub fn session<'a>(&self, group: &'a Group, zone: &TimeZone) -> Cow<'a, str> {
        if group.key == "unknown" {
            return Cow::Borrowed(if self.ko {
                "미지정 세션"
            } else {
                "Unknown session"
            });
        }
        if group.label != group.key && !group.label.is_empty() {
            return Cow::Borrowed(&group.label);
        }
        let project = group
            .project
            .as_deref()
            .filter(|p| self.projects && !p.is_empty());
        let date = self
            .time
            .then(|| Timestamp::from_millisecond(group.latest_ms).ok())
            .flatten()
            .map(|t| t.to_zoned(zone.clone()).date());
        match (project, date) {
            (Some(p), Some(d)) => Cow::Owned(format!("{p} · {d}")),
            (Some(p), None) => Cow::Borrowed(p),
            (None, Some(d)) => Cow::Owned(d.to_string()),
            (None, None) => Cow::Borrowed(if self.ko {
                "제목 없는 세션"
            } else {
                "Untitled session"
            }),
        }
    }

    pub fn index(&self, report: &Report, query: &str, zone: &TimeZone) -> ListIndex {
        let mut index = ListIndex::default();
        if self.sessions {
            if report.selection.search.is_empty() && !query.trim().is_empty() {
                let needle = coderim_storage::DisplaySearch::localized(query);
                index.matches = Some(analytics::matching_session_indices(
                    report,
                    &needle,
                    zone,
                    self.projects,
                ));
            }
            index.sessions = duplicates(
                report
                    .groups(Dimension::Session)
                    .iter()
                    .map(|g| self.session(g, zone)),
            );
        }
        if self.projects {
            index.projects = duplicates(
                report
                    .groups(Dimension::Project)
                    .iter()
                    .map(|g| Cow::Borrowed(g.label.as_str())),
            );
        }
        index
    }
}
