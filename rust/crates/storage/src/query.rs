//! Streaming analytics. Aggregates store counters per model, not individual
//! events. A reader holds one snapshot across all result sets.
use super::{Error, Result, Store, Version, version};
use coderim_domain::{
    Usage, UsageEvent,
    pricing::{Estimate, Estimator},
};
use coderim_ingest::{OVERSIZED_RECORD, UNRESOLVED_BASELINE};
use jiff::{Timestamp, tz::TimeZone};
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Dimension {
    Model,
    Project,
    Session,
    Day,
    Role,
}

/// Search metadata for one in-memory request. The index may label an
/// existing event, but it can never create a session or contribute usage.
/// No source ID or absolute directory is needed here.
#[derive(Default)]
pub struct SessionLabels {
    pub names: BTreeMap<String, (String, String)>,
    pub matched_ids: BTreeSet<String>,
    pub project_keys: BTreeMap<String, String>,
    pub hide_sessions: bool,
    pub hide_projects: bool,
    pub hide_time: bool,
    /// Installed by the presentation client at the start of a query.
    pub display_search: Option<fn(&str) -> crate::DisplaySearch>,
}

impl SessionLabels {
    fn display<'a>(
        &'a self,
        session: Option<&'a str>,
        stored_id: Option<&'a str>,
        stored_name: Option<&'a str>,
    ) -> (Option<&'a str>, Option<&'a str>, Option<&'a str>) {
        let entry = session.and_then(|key| self.names.get(key));
        let title = entry
            .map(|v| v.0.as_str())
            .filter(|v| !self.hide_sessions && !v.is_empty());
        let Some((_, label)) = entry.filter(|(_, v)| !self.hide_projects && !v.is_empty()) else {
            return (title, stored_id, stored_name);
        };
        let index_key = session
            .and_then(|key| self.project_keys.get(key))
            .map(String::as_str);
        let generic = stored_name.is_none_or(|v| {
            ["", "/", "codex", ".codex", "unknown project"]
                .iter()
                .any(|g| g.eq_ignore_ascii_case(v))
        });
        // A generic directory may contain tasks from many different
        // projects. Never merge all those tasks by the .codex path.
        if generic || stored_id.is_none() {
            let key = index_key.or(session);
            (title, key, Some(label.as_str()))
        } else {
            // Keep the event's project identity when a session has moved.
            // Only a saved project name can override a real folder label.
            (
                title,
                stored_id,
                index_key.map(|_| label.as_str()).or(stored_name),
            )
        }
    }
}

pub struct Query<'a> {
    pub labels: Option<&'a SessionLabels>,
    pub from_ms: i64,
    pub through_ms: i64,
    pub dimension: Dimension,
    pub zone: TimeZone,
    pub search: &'a str,
    pub model: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub session_id: Option<&'a str>,
}

impl Query<'_> {
    pub fn all(now_ms: i64) -> Self {
        Self {
            labels: None,
            from_ms: i64::MIN,
            through_ms: now_ms,
            dimension: Dimension::Model,
            zone: TimeZone::UTC,
            search: "",
            model: None,
            project_id: None,
            session_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Group {
    pub key: String,
    pub label: String,
    pub usage: Usage,
    pub cost: Estimate,
    pub events: u64,
    pub latest_ms: i64,
    pub earliest_ms: i64,
    pub parent_id: Option<String>,
    pub sessions: usize,
    pub direct_children: usize,
    /// Inline details are private to the desktop reader. Do not expand CLI exports.
    #[serde(skip)]
    pub project: Option<String>,
    #[serde(skip)]
    pub models: BTreeMap<String, i64>,
    #[serde(skip)]
    pub images: i64,
    #[serde(skip)]
    pub overflow: bool,
}

/// The primary reason a token total may be incomplete. Record-specific
/// causes describe the latest evidence within the selected time window.
/// Only aggregate flags are exposed, without source identifiers or diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartialCause {
    Overflow,
    Unreadable,
    HistoryCleared,
    Legacy,
    OversizedRecord,
    UnresolvedBaseline,
    IncompleteRecords,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Analysis {
    pub version: Version,
    pub groups: Vec<Group>,
    pub usage: Usage,
    pub cost: Estimate,
    pub images: i64,
    pub selected_project: Option<String>,
    pub partial: bool,
    pub partial_cause: Option<PartialCause>,
    /// The primary dimension stays in groups, preserving the existing CLI path.
    pub breakdowns: BTreeMap<Dimension, Vec<Group>>,
    /// In-range descendants, independent of a project or session filter.
    pub children: BTreeMap<String, Vec<String>>,
}

impl Analysis {
    pub fn by(&self, primary: Dimension, dimension: Dimension) -> &[Group] {
        if dimension == primary {
            &self.groups
        } else {
            self.breakdowns.get(&dimension).map_or(&[], Vec::as_slice)
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Single,
    Timeline { hourly: bool },
    Dashboard,
}

struct Bucket {
    label: String,
    project: Option<String>,
    usage: Usage,
    overflow: bool,
    cost: Estimator,
    count: u64,
    latest_ms: i64,
    earliest_ms: i64,
    parent_id: Option<String>,
    sessions: BTreeSet<String>,
    models: BTreeMap<String, i64>,
    images: i64,
}
impl Bucket {
    fn new(label: String) -> Self {
        Self {
            label,
            project: None,
            usage: Usage::ZERO,
            overflow: false,
            cost: Estimator::default(),
            count: 0,
            latest_ms: i64::MIN,
            earliest_ms: i64::MAX,
            parent_id: None,
            sessions: Default::default(),
            models: BTreeMap::new(),
            images: 0,
        }
    }
    fn observe(&mut self, at: i64, model: Option<&str>, u: Usage, high: Option<bool>) {
        let (sum, overflow) = self.usage.sum_with_overflow(u);
        self.usage = sum;
        self.overflow |= overflow;
        self.cost.observe(model, u, high);
        self.count += 1;
        self.latest_ms = self.latest_ms.max(at);
        self.earliest_ms = self.earliest_ms.min(at);
    }
    fn finish(self, key: String, scope: &Estimate) -> Group {
        Group {
            key,
            label: self.label,
            project: self.project,
            usage: self.usage,
            cost: self.cost.finish_with_coverage(scope),
            events: self.count,
            latest_ms: self.latest_ms,
            earliest_ms: self.earliest_ms,
            parent_id: self.parent_id,
            sessions: self.sessions.len(),
            direct_children: 0,
            models: self.models,
            images: self.images,
            overflow: self.overflow,
        }
    }
}

fn usage(row: &Row<'_>) -> rusqlite::Result<Usage> {
    Ok(Usage {
        input: row.get(0)?,
        cached: row.get(1)?,
        cache_write: row.get(2)?,
        output: row.get(3)?,
    })
}

fn text<'a>(row: &'a Row<'_>, column: usize) -> Result<Option<&'a str>> {
    row.get_ref(column)?
        .as_str_or_null()
        .map_err(|_| Error::Invalid)
}

/// Most indexed scans visit thousands of events on the same local day.
/// Cache that day's actual boundaries, including 23/25-hour DST transitions.
#[derive(Default)]
struct LocalDay {
    start: i64,
    end: i64,
    label: String,
}

impl LocalDay {
    fn at(&mut self, at: i64, zone: &TimeZone) -> Result<&str> {
        if !(self.start..self.end).contains(&at) {
            let day = Timestamp::from_millisecond(at)
                .map_err(|_| Error::Invalid)?
                .to_zoned(zone.clone())
                .date();
            self.start = day
                .to_zoned(zone.clone())
                .map_err(|_| Error::Invalid)?
                .timestamp()
                .as_millisecond();
            self.end = day
                .tomorrow()
                .and_then(|day| day.to_zoned(zone.clone()))
                .map_or(i64::MAX, |day| day.timestamp().as_millisecond());
            self.label = day.to_string();
        }
        Ok(&self.label)
    }
}

impl Store {
    /// Low-level compatibility export. Iterate by ID so output remains
    /// deterministic regardless of import order and chunk boundaries.
    pub fn visit_events(&self, mut visit: impl FnMut(UsageEvent) -> Result<()>) -> Result<()> {
        let fraction = self.fraction();
        let mut stmt = self.db.prepare(&format!(
            "SELECT input,cached,written,output,id,at,session_id,parent_id,
            model,project_id,project_name,high_context,position,{fraction} FROM events ORDER BY id",
        ))?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            visit(UsageEvent {
                provider: self.provider.as_str().to_owned(),
                usage: usage(r)?,
                id: r.get(4)?,
                occurred_ms: r.get(5)?,
                sub_ms_ns: r.get(13)?,
                session_id: r.get(6)?,
                parent_id: r.get(7)?,
                model: r.get(8)?,
                project_id: r.get(9)?,
                project_name: r.get(10)?,
                high_context: r.get(11)?,
                position: r.get(12)?,
            })?;
        }
        Ok(())
    }

    /// An inclusive instant, even when that instant happens to be at
    /// 23:59:59.999. Future submillisecond events remain invisible.
    pub fn analyze(&self, query: &Query<'_>) -> Result<Analysis> {
        self.analyze_until(query, 0)
    }

    /// A completed calendar bucket ends just before the next local midnight.
    /// Include the final millisecond in full, including imported fractions.
    pub fn analyze_closed_bucket(&self, query: &Query<'_>) -> Result<Analysis> {
        self.analyze_until(query, 999_999)
    }

    fn analyze_until(&self, query: &Query<'_>, end_ns: u32) -> Result<Analysis> {
        self.read_consistently(|view| view.analyze_at(query, end_ns, Shape::Single))
    }

    /// An older gap does not turn a complete Today total into an estimate.
    pub fn calendar_incomplete(
        &self,
        bounds: coderim_domain::periods::Bounds,
    ) -> Result<[bool; 4]> {
        self.read_consistently(|view| {
            let quality = view.history_quality()?;
            let last: Option<i64> = view.db.query_row(
                &format!(
                    "SELECT max(at) FROM evidence WHERE at<=?1 AND (at<>?1 OR {}=0)",
                    view.fraction()
                ),
                [bounds.now_ms],
                |row| row.get(0),
            )?;
            let cutoff = version(&view.db)?.cutoff_ms;
            let latest = last.max(quality.through).max(cutoff);
            Ok(
                [bounds.today, bounds.week, bounds.month, i64::MIN].map(|start| {
                    quality.undated()
                        || (quality.backfill && start == i64::MIN)
                        || latest.is_some_and(|at| at >= start)
                }),
            )
        })
    }

    /// Mark ordered, non-overlapping calendar intervals with missing evidence.
    /// One ordered cursor is shared across all buckets, even for years of data.
    /// Each interval is [start, end), clipped to the inclusive observation time.
    pub fn incomplete_intervals(
        &self,
        intervals: &[(i64, i64)],
        as_of_ms: i64,
    ) -> Result<Vec<bool>> {
        if intervals.is_empty() {
            return Ok(Vec::new());
        }
        if intervals.iter().any(|(start, end)| start >= end)
            || intervals.windows(2).any(|pair| pair[0].1 > pair[1].0)
        {
            return Err(Error::Invalid);
        }
        self.read_consistently(|view| {
            let quality = view.history_quality()?;
            let cutoff = version(&view.db)?.cutoff_ms;
            let mut partial = intervals
                .iter()
                .map(|&(start, _)| start <= as_of_ms && quality.interval_cause(start, cutoff).is_some())
                .collect::<Vec<_>>();
            let mut statement = view.db.prepare_cached(&format!(
                "SELECT at FROM evidence WHERE at BETWEEN ?1 AND ?2 AND (at<>?2 OR {}=0) ORDER BY at",
                view.fraction()
            ))?;
            let mut rows = statement.query([intervals[0].0, as_of_ms])?;
            let mut index = 0;
            while let Some(row) = rows.next()? {
                let at: i64 = row.get(0)?;
                while index < intervals.len() && at >= intervals[index].1 { index += 1; }
                if index == intervals.len() { break; }
                if at >= intervals[index].0 { partial[index] = true; }
            }
            Ok(partial)
        })
    }

    /// Query date × model or hour × model under one model-wide price policy.
    /// Hour keys are elapsed instants relative to the actual local midnight.
    /// A repeated wall-clock hour is therefore never folded into its neighbor.
    pub fn timeline(&self, query: &Query<'_>, hourly: bool) -> Result<Analysis> {
        if query.dimension != Dimension::Day || hourly && query.from_ms == i64::MIN {
            return Err(Error::Invalid);
        }
        self.read_consistently(|view| view.analyze_at(query, 0, Shape::Timeline { hourly }))
    }

    /// Populate all cards during a single filtered pass over the selected
    /// events. The number of queries never depends on chart or session count.
    pub fn dashboard(&self, query: &Query<'_>, closed: bool) -> Result<Analysis> {
        let end_ns = if closed { 999_999 } else { 0 };
        self.read_consistently(|view| view.analyze_at(query, end_ns, Shape::Dashboard))
    }

    fn analyze_at(&self, query: &Query<'_>, end_ns: u32, shape: Shape) -> Result<Analysis> {
        if query.from_ms > query.through_ms {
            return Err(Error::Invalid);
        }
        let tx = &self.db;
        let version = version(tx)?;
        let empty = SessionLabels::default();
        let labels = query.labels.unwrap_or(&empty);
        let needle = labels.display_search.unwrap_or(crate::DisplaySearch::new)(query.search);
        let search_day = !labels.hide_time && needle.is_date();
        let mut total = Bucket::new(String::new());
        let mut dimensions = vec![query.dimension];
        if shape == Shape::Dashboard {
            for dimension in [
                Dimension::Model,
                Dimension::Project,
                Dimension::Session,
                Dimension::Role,
                Dimension::Day,
            ] {
                if dimension != query.dimension
                    && !(dimension == Dimension::Project && labels.hide_projects)
                    && !(dimension == Dimension::Session && labels.hide_sessions)
                {
                    dimensions.push(dimension);
                }
            }
        }
        let mut buckets = dimensions
            .iter()
            .map(|d| (*d, BTreeMap::<String, Bucket>::new()))
            .collect::<Vec<_>>();
        let by_date = dimensions.contains(&Dimension::Day);
        let mut hour = (i64::MIN, String::new());
        let mut sessions = std::collections::BTreeSet::new();
        let filtered = !needle.is_empty() || query.model.is_some() || query.project_id.is_some();
        let mut day = LocalDay::default();
        let mut selected_project = None;
        let fraction = self.fraction();
        {
            let mut stmt = tx.prepare_cached(&format!(
                "SELECT input,cached,written,output,at,model,coalesce(events.project_id,sessions.project_id),
                coalesce(events.project_name,CASE WHEN events.project_id IS NULL OR events.project_id=sessions.project_id THEN sessions.project_name END),
                session_id,high_context,coalesce(events.parent_id,sessions.parent_id),sessions.started_ms
                FROM events LEFT JOIN sessions ON events.session_id=sessions.id
                WHERE at BETWEEN ?1 AND ?2 AND (?3 IS NULL OR coalesce(model,'unknown')=?3)
                AND (at<>?2 OR {fraction}<=?5)
                AND (?4 IS NULL OR coalesce(session_id,'unknown')=?4)",
            ))?;
            let mut rows = stmt.query(params![
                query.from_ms,
                query.through_ms,
                query.model,
                query.session_id,
                end_ns
            ])?;
            while let Some(row) = rows.next()? {
                let at: i64 = row.get(4)?;
                let model = text(row, 5)?;
                let stored_id = text(row, 6)?;
                let stored_name = text(row, 7)?;
                let session = text(row, 8)?;
                let parent = text(row, 10)?;
                let (title, project_id, project) = labels.display(session, stored_id, stored_name);
                if query
                    .project_id
                    .is_some_and(|wanted| project_id.unwrap_or("unknown") != wanted)
                {
                    continue;
                }
                let date = if search_day || by_date {
                    Some(day.at(at, &query.zone)?)
                } else {
                    None
                };
                if !needle.is_empty() {
                    let matches = |v: Option<&str>| v.is_some_and(|s| needle.matches(s));
                    let id = |v: Option<&str>| v.is_some_and(|s| needle.matches_id(s));
                    let chat = !labels.hide_sessions
                        && (session.is_some_and(|key| labels.matched_ids.contains(key))
                            || id(session)
                            || id(parent)
                            || matches(title));
                    let folder = !labels.hide_projects
                        && (matches(project) || id(project_id) || matches(stored_name));
                    if !chat && !folder && !id(model) && !(search_day && id(date)) {
                        continue;
                    }
                }
                if selected_project.is_none() && !labels.hide_projects && query.project_id.is_some()
                {
                    selected_project = project.map(str::to_owned);
                }
                if filtered
                    && let Some(id) = session
                    && !sessions.contains(id)
                {
                    sessions.insert(id.to_owned());
                }
                let u = usage(row)?;
                let high = row.get(9)?;
                total.observe(at, model, u, high);
                let time_key = if matches!(shape, Shape::Timeline { hourly: true }) {
                    let start = at - (at - query.from_ms) % 3_600_000;
                    if hour.0 != start {
                        hour = (start, start.to_string());
                    }
                    Some(hour.1.as_str())
                } else {
                    date
                };
                for (dim, groups) in &mut buckets {
                    let key = match dim {
                        Dimension::Model => model,
                        Dimension::Project => project_id,
                        Dimension::Session => session,
                        Dimension::Day => time_key,
                        Dimension::Role => Some(if parent.is_some() {
                            "child"
                        } else if session.is_some() {
                            "main"
                        } else {
                            "other"
                        }),
                    }
                    .unwrap_or("unknown");
                    let group = match groups.get_mut(key) {
                        Some(group) => group,
                        None => groups.entry(key.to_owned()).or_insert_with(|| {
                            let name = match dim {
                                Dimension::Project => project.unwrap_or(key),
                                Dimension::Session => title.unwrap_or(key),
                                _ => key,
                            };
                            Bucket::new(name.to_owned())
                        }),
                    };
                    if let Some(id) = session
                        && !group.sessions.contains(id)
                    {
                        group.sessions.insert(id.to_owned());
                    }
                    if *dim == Dimension::Session {
                        if shape == Shape::Dashboard
                            && !labels.hide_projects
                            && !labels.hide_sessions
                            && group.latest_ms < at
                        {
                            let label = project.filter(|name| !name.is_empty());
                            if group.project.as_deref() != label {
                                group.project = label.map(str::to_owned);
                            }
                        }
                        if group.parent_id.is_none() {
                            group.parent_id = parent.filter(|p| *p != key).map(str::to_owned);
                        }
                        if let Some(start) = row.get::<_, Option<i64>>(11)?
                            && start <= at
                            && version.cutoff_ms.is_none_or(|cutoff| start > cutoff)
                        {
                            group.earliest_ms = group.earliest_ms.min(start);
                        }
                    }
                    if *dim == Dimension::Project
                        && group.label == key
                        && let Some(name) = project
                    {
                        group.label = name.to_owned();
                    }
                    if shape != Shape::Single
                        && matches!(
                            dim,
                            Dimension::Project | Dimension::Session | Dimension::Day
                        )
                    {
                        let name = model.unwrap_or("unknown");
                        let n = match group.models.get_mut(name) {
                            Some(n) => n,
                            None => group.models.entry(name.to_owned()).or_default(),
                        };
                        *n = n.saturating_add(u.total());
                    }
                    group.observe(at, model, u, high);
                }
            }
        }
        let cost = total.cost.finish();
        let mut children = BTreeMap::<String, Vec<String>>::new();
        let mut session_groups = buckets
            .iter_mut()
            .find(|(d, _)| *d == Dimension::Session)
            .map(|(_, groups)| groups);
        if let Some(groups) = &session_groups
            && !groups.is_empty()
        {
            // Store only children of sessions the current viewer can see.
            // On drill-down their own links are resolved on the next query.
            let mut stmt = tx.prepare_cached(&format!(
                "SELECT DISTINCT coalesce(e.parent_id,s.parent_id),e.session_id
                 FROM events e LEFT JOIN sessions s ON s.id=e.session_id
                 WHERE e.at BETWEEN ?1 AND ?2 AND (e.at<>?2 OR {fraction}<=?3)
                    AND coalesce(e.parent_id,s.parent_id) IS NOT NULL
                    AND e.session_id <> coalesce(e.parent_id,s.parent_id)
                 ORDER BY 1, 2"
            ))?;
            let mut rows = stmt.query(params![query.from_ms, query.through_ms, end_ns])?;
            while let Some(row) = rows.next()? {
                let parent: String = row.get(0)?;
                if groups.contains_key(&parent) {
                    children.entry(parent).or_default().push(row.get(1)?);
                }
            }
        }
        let quality = self.history_quality()?;
        let mut partial_cause = if total.overflow {
            Some(PartialCause::Overflow)
        } else {
            quality.interval_cause(query.from_ms, version.cutoff_ms)
        };
        if partial_cause.is_none() {
            // Walk the evidence_time index backwards. Only a fixed numeric
            // category leaves SQLite, even for unfamiliar imported reasons.
            partial_cause = tx
                .prepare_cached(&format!(
                    "SELECT CASE reason WHEN ?4 THEN 1 WHEN ?5 THEN 2 ELSE 0 END
                     FROM evidence WHERE at BETWEEN ?1 AND ?2 AND (at<>?2 OR {fraction}<=?3)
                     ORDER BY at DESC LIMIT 1"
                ))?
                .query_row(
                    params![
                        query.from_ms,
                        query.through_ms,
                        end_ns,
                        OVERSIZED_RECORD,
                        UNRESOLVED_BASELINE
                    ],
                    |row| {
                        Ok(match row.get::<_, i64>(0)? {
                            1 => PartialCause::OversizedRecord,
                            2 => PartialCause::UnresolvedBaseline,
                            _ => PartialCause::IncompleteRecords,
                        })
                    },
                )
                .optional()?;
        }
        let mut images = 0_i64;
        {
            // A v18 session has a total, not a date per image. Assign only
            // the unmatched remainder to its start. Once dated observations
            // are complete there is no undated remainder in any interval.
            let mut stmt=tx.prepare_cached(&format!("WITH counts AS (
                SELECT session_id AS sid,sum(count) AS n FROM images WHERE at BETWEEN ?1 AND ?2
                    AND (at<>?2 OR {fraction}<=?3) GROUP BY session_id
            ), legacy AS (
                SELECT id AS sid, max(legacy_image_count-coalesce(
                    (SELECT sum(count) FROM images WHERE session_id=sessions.id),0),0) AS n FROM sessions
                WHERE legacy_image_count>0 AND (started_ms BETWEEN ?1 AND ?2
                    OR (started_ms IS NULL AND ?1=-9223372036854775808))
            ) SELECT sid,sum(n) FROM (SELECT * FROM counts UNION ALL SELECT * FROM legacy) GROUP BY sid"))?;
            let mut rows = stmt.query(params![query.from_ms, query.through_ms, end_ns])?;
            while let Some(r) = rows.next()? {
                let id: Option<String> = r.get(0)?;
                if query
                    .session_id
                    .is_some_and(|required| id.as_deref().unwrap_or("unknown") != required)
                    || (filtered && !id.as_ref().is_some_and(|id| sessions.contains(id)))
                {
                    continue;
                }
                let n: i64 = r.get(1)?;
                images = images.saturating_add(n);
                if let Some(groups) = &mut session_groups
                    && let Some(session) = groups.get_mut(id.as_deref().unwrap_or("unknown"))
                {
                    session.images = session.images.saturating_add(n);
                }
            }
        }
        let mut breakdowns = BTreeMap::new();
        for (dimension, values) in buckets {
            let mut groups = values
                .into_iter()
                .map(|(key, value)| {
                    let mut group = value.finish(key, &cost);
                    if dimension == Dimension::Session {
                        group.direct_children = children.get(&group.key).map_or(0, Vec::len);
                    }
                    group
                })
                .collect::<Vec<_>>();
            groups.sort_by(|a, b| {
                b.usage
                    .total()
                    .cmp(&a.usage.total())
                    .then(a.key.cmp(&b.key))
            });
            breakdowns.insert(dimension, groups);
        }
        let groups = breakdowns.remove(&query.dimension).unwrap_or_default();
        Ok(Analysis {
            breakdowns,
            children,
            version,
            groups,
            usage: total.usage,
            cost,
            images,
            selected_project,
            partial: partial_cause.is_some(),
            partial_cause,
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Statistics {
    pub files: u64,
    pub unavailable: u64,
    pub scanned: bool,
    pub events: u64,
    pub first_ms: Option<i64>,
    pub latest_ms: Option<i64>,
    pub size_bytes: u64,
    pub images: i64,
}
impl Store {
    /// Only aggregate counts from the most recent pass. An older database
    /// (including read-only v1 migrations) has no inventory until first scan.
    pub(super) fn inventory(&self) -> Result<Option<(u64, u64)>> {
        let exists: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='source_inventory')",
            [], |row| row.get(0),
        )?;
        if !exists {
            return Ok(None);
        }
        Ok(self
            .db
            .query_row(
                "SELECT files,unavailable FROM source_inventory WHERE singleton=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    /// An unsuccessful read may have concerned any day, even if no token
    /// was parsed. Persist it across read-only recovery and clear it after
    /// the next complete pass. Do not mark the imported history as edited.
    pub fn record_sources(&mut self, epoch: i64, files: u64, unavailable: u64) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if version(&tx)?.epoch != epoch {
            return Err(Error::Conflict);
        }
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS source_inventory (
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),
            files INTEGER NOT NULL CHECK(files>=0),
            unavailable INTEGER NOT NULL CHECK(unavailable>=0)
        ) STRICT;",
        )?;
        let changed = tx.execute(
            "INSERT INTO source_inventory VALUES(1,?1,?2)
             ON CONFLICT(singleton) DO UPDATE SET files=excluded.files,unavailable=excluded.unavailable
             WHERE files<>excluded.files OR unavailable<>excluded.unavailable",
            params![files,unavailable],
        )?;
        if changed > 0 {
            tx.execute("UPDATE metadata SET revision=revision+1", [])?;
        }
        tx.commit()?;
        Ok(())
    }
}

impl Store {
    /// First whole millisecond at which tokens or coverage may change.
    /// Merge both timestamp indexes, preferring a whole-millisecond record
    /// to a fractional one at the same timestamp.
    pub fn next_event_ms(&self, through: i64) -> Result<Option<i64>> {
        let sql = format!(
            "SELECT at,({0}>0) FROM events
             WHERE at>=?1 AND (at>?1 OR {0}>0)
             UNION ALL
             SELECT at,({0}>0) FROM evidence
             WHERE at>=?1 AND (at>?1 OR {0}>0)
             ORDER BY 1,2 LIMIT 1",
            self.fraction()
        );
        Ok(self
            .db
            .query_row(&sql, [through], |row| {
                let at: i64 = row.get(0)?;
                Ok(at.saturating_add(row.get::<_, i64>(1)?))
            })
            .optional()?)
    }

    pub fn statistics(&self) -> Result<Statistics> {
        self.read_consistently(Self::read_statistics)
    }
    fn read_statistics(&self) -> Result<Statistics> {
        let inventory = self.inventory()?;
        let (files, unavailable) = inventory.unwrap_or_default();
        let mut stats=self.db.query_row(
            "SELECT (SELECT count(*) FROM events), (SELECT min(at) FROM events), (SELECT max(at) FROM events), (SELECT page_count FROM pragma_page_count)*(SELECT page_size FROM pragma_page_size)",
            [],|r|Ok(Statistics{files,unavailable,scanned:inventory.is_some(),events:r.get(0)?,first_ms:r.get(1)?,latest_ms:r.get(2)?,size_bytes:r.get(3)?,images:0}))?;
        stats.images=self.db.query_row(
            "SELECT coalesce(sum(n),0) FROM (SELECT max(n) AS n FROM (
               SELECT session_id AS sid,sum(count) AS n FROM images GROUP BY session_id
               UNION ALL SELECT id AS sid,legacy_image_count AS n FROM sessions WHERE legacy_image_count>0
            ) GROUP BY sid)",[],|r|r.get(0))?;
        Ok(stats)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SessionTotal {
    pub parent: Option<String>,
    pub tokens: i64,
}
impl Store {
    pub fn session_totals(&self, through_ms: i64) -> Result<BTreeMap<String, SessionTotal>> {
        let mut totals = BTreeMap::<String, SessionTotal>::new();
        let mut stmt =
            self.db.prepare_cached(&format!(
            "SELECT e.session_id,coalesce(e.parent_id,s.parent_id),e.input,e.output FROM events e
              LEFT JOIN sessions s ON s.id=e.session_id WHERE e.session_id IS NOT NULL AND e.at<=?1
              AND (e.at<>?1 OR {}=0)", self.fraction()))?;
        let mut rows = stmt.query([through_ms])?;
        while let Some(row) = rows.next()? {
            let entry = totals.entry(row.get(0)?).or_default();
            if entry.parent.is_none() {
                entry.parent = row.get(1)?;
            }
            entry.tokens = entry
                .tokens
                .saturating_add(row.get(2)?)
                .saturating_add(row.get(3)?);
        }
        Ok(totals)
    }
}
