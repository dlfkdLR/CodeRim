//! Calendar-aware chart and drill-down projection. The screen chooses a
//! filter by a short-lived index, so project and chat IDs stay out of commands.
use crate::history::Error;
use coderim_domain::periods::{Bounds, Period, WeekStart, previous};
use coderim_presentation::{Bar, Chart, count};
use coderim_storage::{
    Analysis, Dimension, Group, PartialCause, Query, SessionLabels, Statistics, Store,
};
use jiff::{ToSpan, Zoned};
mod intervals;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Range {
    #[default]
    Seven,
    Thirty,
    All,
    Calendar(Period),
}
/// Calendar matches the original Usage dashboard. Auto retains the finer
/// short-range buckets of the first Rust preview.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum IntervalStyle {
    Calendar,
    #[default]
    Auto,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Grain {
    Hour,
    #[default]
    Day,
    Month,
    Year,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub intervals: IntervalStyle,
    pub range: Range,
    pub dimension: Dimension,
    pub model: Option<String>,
    pub session: Option<String>,
    pub project: Option<String>,
    pub search: String,
    pub bucket: Option<String>,
}
impl Default for Selection {
    fn default() -> Self {
        Self {
            range: Range::Seven,
            intervals: IntervalStyle::Auto,
            dimension: Dimension::Model,
            model: None,
            session: None,
            project: None,
            search: String::new(),
            bucket: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub previous: i64,
    pub change: i64,
    pub percentage: Option<f64>,
    pub incomplete: bool,
}
impl Comparison {
    pub fn new(current: i64, previous: i64, incomplete: bool) -> Self {
        let change = current.saturating_sub(previous);
        Self {
            previous,
            change,
            percentage: (previous > 0).then(|| change as f64 * 100. / previous as f64),
            incomplete,
        }
    }
}

/// Aggregated from days after model-wide price coverage has been applied.
/// Empty dates have a measured zero on the chart. An unpriced request is
/// never rendered as a free request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bucket {
    pub grain: Grain,
    pub start_ms: i64,
    /// Exclusive calendar boundary. Observations stop at Report::through_ms.
    pub end_ms: i64,
    pub cached: i64,
    pub models: BTreeMap<String, i64>,
    pub partial: bool,
    pub label: String,
    pub tokens: i64,
    pub input: i64,
    pub output: i64,
    pub excluded_tokens: i64,
    pub nanos: Option<i128>,
}

impl Bucket {
    pub fn segments(&self, cached: bool) -> Vec<i64> {
        if cached {
            vec![
                self.input.saturating_sub(self.cached),
                self.cached,
                self.output,
            ]
        } else {
            vec![self.input, self.output]
        }
    }

    fn add(&mut self, day: &Group) {
        self.partial |= day.overflow;
        self.cached = self.cached.saturating_add(day.usage.cached);
        for (name, n) in &day.models {
            let total = self.models.entry(name.clone()).or_default();
            *total = total.saturating_add(*n);
        }
        self.tokens = self.tokens.saturating_add(day.usage.total());
        self.input = self.input.saturating_add(day.usage.input);
        self.output = self.output.saturating_add(day.usage.output);
        self.excluded_tokens = self
            .excluded_tokens
            .saturating_add(day.cost.excluded_tokens);
        if let Some(cost) = day.cost.subtotal
            && day.usage.total() > 0
        {
            self.nanos = Some(self.nanos.unwrap_or(0).saturating_add(cost.nanos()));
        }
    }

    fn detail(&self, ko: bool, include_cost: bool) -> String {
        let input = count(self.input, false);
        let output = count(self.output, false);
        let mut detail = if ko {
            format!("토큰 · 입력 {input} · 출력 {output}")
        } else {
            format!("tokens · Input {input} · Output {output}")
        };
        if include_cost && self.tokens > 0 {
            if let Some(value) = self.nanos {
                detail.push_str(if ko {
                    " · API 추정 "
                } else {
                    " · API estimate "
                });
                detail.push_str(&usd(value));
            }
            if self.excluded_tokens != 0 {
                let n = count(self.excluded_tokens, false);
                detail.push_str(&if ko {
                    format!(" · 비용에서 {n} 토큰 제외")
                } else {
                    format!(" · {n} tokens excluded from cost")
                });
            }
        }
        detail
    }
}

/// Keep sub-microdollar usage visible and avoid rounding large nanodollar
/// amounts through a floating-point conversion.
pub fn usd(nanos: i128) -> String {
    let n = nanos.unsigned_abs();
    let sign = if nanos < 0 { "-" } else { "" };
    let whole = n / 1_000_000_000;
    let fraction = n % 1_000_000_000;
    if !fraction.is_multiple_of(1000) {
        format!("{sign}USD {whole}.{fraction:09}")
    } else {
        format!("{sign}USD {whole}.{:06}", fraction / 1000)
    }
}

#[derive(Debug, Clone)]
pub struct Report {
    session_search: SessionSearch,
    pub through_ms: i64,
    pub chart_partial: bool,
    /// Covers the full chart even when `data` is scoped to a selected bucket.
    pub chart_partial_cause: Option<PartialCause>,
    pub chart_cost: coderim_domain::pricing::Estimate,
    /// Unfiltered local total covered by today's estimate, including unpriced tokens.
    pub today_cost_tokens: i64,
    pub today_cost: Option<coderim_domain::pricing::Estimate>,
    pub chart_tokens: i64,
    /// Full chart order, including zero-valued models for a selected date.
    pub model_order: Vec<String>,
    pub period_partial: [bool; 4],
    pub stats: Statistics,
    pub selection: Selection,
    pub data: Analysis,
    pub session: Option<Group>,
    pub comparison: Option<Comparison>,
    pub model_changes: BTreeMap<String, Comparison>,
    pub prior_nanos: Option<i128>,
    /// A model with missing price inputs on unrelated days may be fully
    /// priced in the selected interval, while excluded from the full chart.
    pub repriced_tokens: i64,
    pub buckets: Vec<Bucket>,
}

#[derive(Clone, Default)]
struct SessionSearch {
    needle: String,
    ids: std::collections::BTreeSet<String>,
    hide_time: bool,
    hide_sessions: bool,
}

impl std::fmt::Debug for SessionSearch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionSearch").finish_non_exhaustive()
    }
}

/// Row numbers refer to the original ranking. Searching this list cannot
/// affect comparisons, project totals, charts or the ID used for disclosure.
pub fn matching_session_indices(
    report: &Report,
    search: &coderim_storage::DisplaySearch,
    zone: &jiff::tz::TimeZone,
    show_projects: bool,
) -> Vec<usize> {
    let state = &report.session_search;
    if state.hide_sessions {
        return Vec::new();
    }
    let rows = report.groups(Dimension::Session);
    if search.is_empty() {
        return (0..rows.len()).collect();
    }
    let mut dates = crate::activity::DateSearch::new(zone, search, !state.hide_time);
    rows.iter()
        .enumerate()
        .filter_map(|(index, group)| {
            let hit = (group.label != group.key && search.matches(&group.label))
                || search.matches_id(&group.key)
                || (state.needle == search.query() && state.ids.contains(&group.key))
                || (show_projects && group.project.as_deref().is_some_and(|s| search.matches(s)))
                || dates.matches(group.latest_ms, search);
            hit.then_some(index)
        })
        .collect()
}

impl Report {
    /// A set of opaque keys from the in-memory Codex catalog. Drop it on
    /// query or permission changes. No raw identifier enters the report.
    pub fn set_session_id_matches(&mut self, query: &str, ids: std::collections::BTreeSet<String>) {
        self.session_search.ids.clear();
        self.session_search.needle.clear();
        if !self.session_search.hide_sessions && !query.trim().is_empty() && !ids.is_empty() {
            self.session_search.needle.push_str(query.trim());
            self.session_search.ids = ids;
        }
    }

    pub fn groups(&self, dimension: Dimension) -> &[Group] {
        self.data.by(self.selection.dimension, dimension)
    }

    pub fn model_segments(&self, bucket: &Bucket) -> Vec<i64> {
        let mut series = self
            .model_order
            .iter()
            .take(5)
            .map(|id| bucket.models.get(id).copied().unwrap_or(0))
            .collect::<Vec<_>>();
        if self.model_order.len() > 5 {
            let leading = series.iter().copied().fold(0_i64, i64::saturating_add);
            series.push(bucket.tokens.saturating_sub(leading).max(0));
        }
        series
    }

    pub fn chart(&self, title: &str, ko: bool, include_cost: bool) -> Chart {
        Chart {
            title: title.to_owned(),
            bars: self
                .buckets
                .iter()
                .enumerate()
                .map(|(i, bucket)| Bar {
                    label: bucket.label.clone(),
                    value: bucket.tokens,
                    detail: bucket.detail(ko, include_cost),
                    action: Some(format!("bucket/{i}")),
                })
                .collect(),
        }
    }
}

fn bounds(now: &Zoned, week: WeekStart, range: Range) -> Result<(i64, Option<(i64, i64)>), Error> {
    let start = |days: i64| -> Result<i64, Error> {
        Ok(now
            .date()
            .checked_sub(days.days())?
            .to_zoned(now.time_zone().clone())?
            .timestamp()
            .as_millisecond())
    };
    match range {
        Range::Calendar(p) => Ok((Bounds::new(now, week)?.start(p), previous(now, week, p)?)),
        Range::All => Ok((i64::MIN, None)),
        Range::Seven | Range::Thirty => {
            let n = if range == Range::Seven { 7i64 } else { 30i64 };
            Ok((
                start(n - 1)?,
                Some((
                    start(2 * n - 1)?,
                    now.datetime()
                        .checked_sub(n.days())?
                        .to_zoned(now.time_zone().clone())?
                        .timestamp()
                        .as_millisecond(),
                )),
            ))
        }
    }
}

pub fn report(
    store: &Store,
    now: &Zoned,
    week: WeekStart,
    selection: Selection,
) -> Result<Report, Error> {
    report_with_labels(store, now, week, selection, &SessionLabels::default())
}

pub fn report_with_labels(
    store: &Store,
    now: &Zoned,
    week: WeekStart,
    selection: Selection,
    labels: &SessionLabels,
) -> Result<Report, Error> {
    store.read_consistently(|view| report_at(view, now, week, selection, labels))
}

fn report_at(
    store: &Store,
    now: &Zoned,
    week: WeekStart,
    mut selection: Selection,
    labels: &SessionLabels,
) -> Result<Report, Error> {
    let (start, prior) = bounds(now, week, selection.range)?;
    let through = now.timestamp().as_millisecond();
    let stats = store.statistics()?;
    let mut query = Query {
        labels: Some(labels),
        from_ms: start,
        through_ms: through,
        dimension: Dimension::Day,
        zone: now.time_zone().clone(),
        search: &selection.search,
        model: selection.model.as_deref(),
        project_id: selection.project.as_deref(),
        session_id: selection.session.as_deref(),
    };
    let hourly = selection.range == Range::Calendar(Period::Today);
    let days = store.timeline(&query, hourly)?;
    let mut series = intervals::buckets(&days, now, start, &selection)?;
    let intervals = series
        .iter()
        .map(|b| (b.start_ms, b.end_ms))
        .collect::<Vec<_>>();
    let coverage = store.incomplete_intervals(&intervals, through)?;
    let mut models = BTreeMap::<String, i64>::new();
    for (bucket, partial) in series.iter_mut().zip(coverage) {
        bucket.partial |= partial;
        for (key, n) in &bucket.models {
            let total = models.entry(key.clone()).or_default();
            *total = total.saturating_add(*n);
        }
    }
    let mut models = models.into_iter().collect::<Vec<_>>();
    models.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let model_order = models.into_iter().map(|(key, _)| key).collect();
    if let Some(key) = &selection.bucket {
        let (first, end) = intervals::bounds(key, now, &series)?;
        // A pinned hour includes its original UTC offset. After travel an
        // equivalent hour may have a new label, or split across two bars.
        // Preserve independent day, month and year filters.
        if hourly && key.contains(' ') {
            selection.bucket = series
                .iter()
                .find(|b| (b.start_ms, b.end_ms) == (first, end))
                .map(|b| b.label.clone());
        }
        let from = start.max(first);
        let until = through.min(end - 1);
        if from <= until && selection.bucket.is_some() {
            query.from_ms = from;
            query.through_ms = until;
        } else {
            selection.bucket = None;
        }
    }
    query.dimension = selection.dimension;
    // Only a bucket whose next boundary has passed can include the
    // entire last millisecond. Today's bucket may be sampled at .999.
    let data = store.dashboard(&query, query.through_ms < through)?;
    if data.version != days.version {
        return Err(coderim_storage::Error::Conflict.into());
    }
    let session = query.session_id.and_then(|_| {
        data.by(query.dimension, Dimension::Session)
            .first()
            .cloned()
    });
    let calendar = Bounds::new(now, week)?;
    let period_partial = store.calendar_incomplete(calendar)?;
    // The overview always describes this Mac today. Its estimate must not
    // inherit a search, selected model or exclusions from older days.
    let (today_cost_tokens, today_cost) = if store.provider() == coderim_ingest::Source::Codex {
        let today = Query {
            from_ms: calendar.today,
            ..Query::all(through)
        };
        let measured = store.analyze(&today)?;
        let total = measured.usage.total();
        (total, (total > 0).then_some(measured.cost))
    } else {
        (0, None)
    };
    let mut comparison = None;
    let mut prior_nanos = None;
    let mut model_changes = BTreeMap::new();
    if let Some((from, until)) = prior
        && selection.bucket.is_none()
    {
        query.from_ms = from;
        query.through_ms = until;
        let other = store.analyze(&query)?;
        if data.version != other.version {
            return Err(coderim_storage::Error::Conflict.into());
        }
        let incomplete =
            data.partial || other.partial || stats.first_ms.is_none_or(|time| time > from);
        comparison = Some(Comparison::new(
            data.usage.total(),
            other.usage.total(),
            incomplete,
        ));
        if data.cost.excluded_tokens == 0 && other.cost.excluded_tokens == 0 {
            prior_nanos = other.cost.subtotal.map(|x| x.nanos());
        }
        if selection.dimension == Dimension::Model {
            let previous = other
                .groups
                .into_iter()
                .map(|g| (g.key, g.usage.total()))
                .collect::<BTreeMap<_, _>>();
            for current in &data.groups {
                let before = previous.get(&current.key).copied().unwrap_or(0);
                model_changes.insert(
                    current.key.clone(),
                    Comparison::new(current.usage.total(), before, incomplete),
                );
            }
        }
    }
    let repriced_tokens = selection.bucket.as_ref().map_or(0, |key| {
        // Daily rows also cover day drill-downs within a monthly/yearly chart.
        days.groups
            .iter()
            .filter(|day| {
                if hourly {
                    day.latest_ms >= query.from_ms && day.latest_ms <= query.through_ms
                } else {
                    day.key.starts_with(key)
                }
            })
            .fold(0_i64, |sum, day| {
                sum.saturating_add(day.cost.excluded_tokens)
            })
            .saturating_sub(data.cost.excluded_tokens)
            .max(0)
    });
    Ok(Report {
        session_search: SessionSearch {
            hide_time: labels.hide_time,
            hide_sessions: labels.hide_sessions,
            ..Default::default()
        },
        through_ms: through,
        today_cost_tokens,
        today_cost,
        chart_partial: days.partial,
        chart_partial_cause: days.partial_cause,
        chart_cost: days.cost,
        chart_tokens: days.usage.total(),
        model_order,
        period_partial,
        repriced_tokens,
        stats,
        selection,
        data,
        session,
        comparison,
        model_changes,
        prior_nanos,
        buckets: series,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use coderim_ingest::Source;
    #[test]
    fn local_weekends_and_months_do_not_use_fixed_seconds() {
        let now = "2026-03-10T13:15[America/New_York]"
            .parse::<Zoned>()
            .unwrap();
        let (from, prior) = bounds(&now, WeekStart::Monday, Range::Seven).unwrap();
        let local = |t| {
            jiff::Timestamp::from_millisecond(t)
                .unwrap()
                .to_zoned(now.time_zone().clone())
                .datetime()
                .to_string()
        };
        assert_eq!(local(from), "2026-03-04T00:00:00");
        assert_eq!(local(prior.unwrap().1), "2026-03-03T13:15:00");
        let (from, prior) = bounds(&now, WeekStart::Monday, Range::Calendar(Period::Week)).unwrap();
        assert_eq!(local(from), "2026-03-09T00:00:00");
        assert_eq!(local(prior.unwrap().1), "2026-03-03T13:15:00");
        assert_eq!(Comparison::new(50, 0, true).percentage, None);
        assert_eq!(Comparison::new(50, 100, false).percentage, Some(-50.));
    }

    #[test]
    fn selection_can_predate_the_filtered_chart_and_expires_outside_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
        let now = "2024-03-07T13:15[Asia/Seoul]".parse::<Zoned>().unwrap();
        for key in ["2020", "2024-02", "2024-02-29"] {
            let selected = Selection {
                range: Range::All,
                bucket: Some(key.into()),
                ..Selection::default()
            };
            let result = report(&store, &now, WeekStart::Monday, selected).unwrap();
            assert_eq!(result.selection.bucket.as_deref(), Some(key));
            assert_eq!(result.data.usage.total(), 0);
            assert!(result.comparison.is_none());
        }
        let selected = Selection {
            range: Range::Seven,
            bucket: Some("2024-02-29".into()),
            ..Selection::default()
        };
        let result = report(&store, &now, WeekStart::Monday, selected).unwrap();
        assert!(result.selection.bucket.is_none());
        assert!(result.comparison.is_some());
        for key in ["", "2000-02-30", "2023-02-29", "invalid"] {
            let selected = Selection {
                bucket: Some(key.into()),
                ..Selection::default()
            };
            assert!(report(&store, &now, WeekStart::Monday, selected).is_err());
        }
    }

    #[test]
    fn chart_keeps_empty_days_and_does_not_assume_complete_history() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
        let now = "2024-03-01T13:15[Asia/Seoul]".parse::<Zoned>().unwrap();
        let selected = Selection {
            range: Range::Thirty,
            ..Selection::default()
        };
        let result = report(&store, &now, WeekStart::Monday, selected).unwrap();
        assert_eq!(result.buckets.len(), 30);
        assert_eq!(result.buckets[28].label, "2024-02-29");
        assert!(result.comparison.unwrap().incomplete);
        assert_eq!(result.chart_partial_cause, None);
        assert_eq!(result.data.partial_cause, None);
        store
            .record_sources(result.data.version.epoch, 1, 1)
            .unwrap();
        let unreadable = report(&store, &now, WeekStart::Monday, result.selection).unwrap();
        assert_eq!(
            unreadable.chart_partial_cause,
            Some(PartialCause::Unreadable)
        );
        assert_eq!(
            unreadable.data.partial_cause,
            Some(PartialCause::Unreadable)
        );
        assert!(
            unreadable
                .buckets
                .iter()
                .all(|b| b.partial && b.tokens == 0)
        );
    }
}
