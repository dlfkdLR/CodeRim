//! Private 7- and 30-calendar-day activity. Each series is ranked over the
//! whole range, including zero-count days. Time zone changes need no reread
//! of a transcript because rows carry the actual instant of the action.
use super::{Error, Result, Store, Version, version};
use jiff::{ToSpan, Zoned, civil::Date};
use rusqlite::{Connection, TransactionBehavior, params};

fn has_resolution(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('conversation_events') WHERE name='resolved')",
        [],
        |r|r.get(0),
    )?)
}

/// Charts are optional additions to v3. Do not change the activation
/// receipt just to install their schema. A prior projection without owner
/// links can only be refreshed after the source is available and verified.
pub(super) fn initialize(db: &mut Connection) -> Result<()> {
    const SCHEMA: &str = include_str!("conversation.sql");
    if has_resolution(db)?
        && db.table_exists(None, "conversation_owners")?
        && db.table_exists(None, "conversation_stale")?
    {
        db.execute_batch(SCHEMA)?;
        return Ok(());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let refresh = !has_resolution(&tx)?
        || !tx.table_exists(None, "conversation_owners")?
        || !tx.table_exists(None, "conversation_stale")?;
    tx.execute_batch(SCHEMA)?;
    if !has_resolution(&tx)? {
        tx.execute_batch("ALTER TABLE conversation_events ADD COLUMN resolved TEXT")?;
    }
    if refresh {
        tx.execute_batch(
            "INSERT OR IGNORE INTO conversation_stale SELECT id FROM conversation_sources",
        )?;
    }
    tx.commit()?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    /// None is the aggregate of all names outside the top five.
    pub label: Option<String>,
    pub counts: Vec<i64>,
    pub total: i64,
}

impl Series {
    fn empty(label: Option<String>, days: usize) -> Self {
        Self {
            label,
            counts: vec![0; days],
            total: 0,
        }
    }

    fn add(&mut self, day: usize) {
        self.counts[day] += 1;
        self.total += 1;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chart {
    pub all: Series,
    pub series: Vec<Series>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub version: Version,
    pub days: Vec<Date>,
    pub messages: Chart,
    pub tools: Chart,
    pub skills: Chart,
}

struct Builder {
    chart: Chart,
    current: Option<Series>,
}

impl Builder {
    fn new(days: usize) -> Self {
        Self {
            chart: Chart {
                all: Series::empty(None, days),
                series: Vec::new(),
            },
            current: None,
        }
    }

    // SQL streams observations in label order. Only the current series and
    // the highest-ranked five need to stay in memory, even for very large
    // catalogs. A late-arriving name can still outrank an earlier one.
    fn observe(&mut self, day: usize, label: &str) {
        self.chart.all.add(day);
        if self.current.as_ref().and_then(|s| s.label.as_deref()) != Some(label) {
            self.rank_current();
        }
        self.current
            .get_or_insert_with(|| Series::empty(Some(label.into()), self.chart.all.counts.len()))
            .add(day);
    }

    fn rank_current(&mut self) {
        if let Some(series) = self.current.take() {
            self.chart.series.push(series);
            self.chart
                .series
                .sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.label.cmp(&b.label)));
            self.chart.series.truncate(5);
        }
    }

    fn finish(mut self) -> Chart {
        self.rank_current();
        let mut other = self.chart.all.clone();
        for item in &self.chart.series {
            other.total -= item.total;
            for (value, used) in other.counts.iter_mut().zip(&item.counts) {
                *value -= *used;
            }
        }
        if other.total > 0 {
            self.chart.series.push(other);
        }
        self.chart
    }
}

impl Store {
    /// Device token totals retain their history across profiles. A
    /// conversation chart covers only the folders the user selected.
    pub fn select_conversation_profile(&mut self, root: &std::path::Path) {
        use sha2::{Digest, Sha256};
        self.conversation_profile =
            format!("{:x}", Sha256::digest(root.as_os_str().as_encoded_bytes()));
    }

    pub(crate) fn has_conversation_source(&self, key: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM conversation_sources s
                 WHERE source=?1 AND profile=?2
                   AND NOT EXISTS (SELECT 1 FROM conversation_stale WHERE source=s.id))",
            )?
            .query_row([key, &self.conversation_profile], |row| row.get(0))?)
    }

    pub fn conversation(&self, now: &Zoned, days: usize, include_agents: bool) -> Result<Snapshot> {
        self.read_consistently(|view| view.conversation_at(now, days, include_agents))
    }

    fn conversation_at(&self, now: &Zoned, days: usize, include_agents: bool) -> Result<Snapshot> {
        if !matches!(days, 7 | 30) {
            return Err(Error::Invalid);
        }
        let days = (0..days)
            .rev()
            .map(|n| {
                now.date()
                    .checked_sub((n as i64).days())
                    .map_err(|_| Error::Invalid)
            })
            .collect::<Result<Vec<_>>>()?;
        let starts = days
            .iter()
            .map(|d| {
                d.to_zoned(now.time_zone().clone())
                    .map(|z| z.timestamp().as_millisecond())
                    .map_err(|_| Error::Invalid)
            })
            .collect::<Result<Vec<_>>>()?;
        let mut charts = std::array::from_fn::<_, 3, _>(|_| Builder::new(days.len()));
        let tx = &self.db;
        let version = version(tx)?;
        let available = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='conversation_events')",
            [],
            |row| row.get::<_, bool>(0),
        )?;
        if available {
            // One observation can have multiple retained file copies. Prefer
            // a resolved model over a waiting fallback and count the call
            // once even if both an archived and a live copy were collected.
            let resolution = if has_resolution(tx)? { ",resolved" } else { "" };
            let mut statement = tx.prepare_cached(&format!(
                "WITH entries AS (
                  SELECT kind,label,at,row_number() OVER(
                    PARTITION BY kind,event{resolution} ORDER BY waiting IS NOT NULL, label='Unknown', at, ns, source
                  ) AS occurrence
                  FROM conversation_events
                  WHERE at>=?1 AND (at,ns)<=(?2,?3) AND (?4 OR agent=0)
                    AND source IN (SELECT id FROM conversation_sources WHERE profile=?5)
                 )
                 SELECT kind,label,at FROM entries WHERE occurrence=1 ORDER BY kind,label",
            ))?;
            let at = now.timestamp();
            let mut rows = statement.query(params![
                starts[0],
                at.as_millisecond(),
                at.as_nanosecond().rem_euclid(1_000_000) as u32,
                include_agents,
                self.conversation_profile
            ])?;
            while let Some(row) = rows.next()? {
                let chart = charts
                    .get_mut(row.get::<_, usize>(0)?)
                    .ok_or(Error::Invalid)?;
                let label = row.get_ref(1)?.as_str().map_err(|_| Error::Invalid)?;
                let at: i64 = row.get(2)?;
                let day = starts
                    .partition_point(|t| *t <= at)
                    .checked_sub(1)
                    .ok_or(Error::Invalid)?;
                chart.observe(day, label);
            }
        }
        let [messages, tools, skills] = charts.map(Builder::finish);
        Ok(Snapshot {
            version,
            days,
            messages,
            tools,
            skills,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    /// None is the sum after the five largest named groups.
    pub label: Option<String>,
    pub turns: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Traits {
    pub version: Version,
    pub models: Vec<Share>,
    pub efforts: Vec<Share>,
    pub speeds: Vec<Share>,
}

impl Store {
    /// Counts by responding turn, never by tokens or number of streamed
    /// blocks. Missing effort and speed data do not contribute to the
    /// denominators of the respective shares.
    pub fn conversation_traits(
        &self,
        now: &Zoned,
        days: usize,
        include_agents: bool,
        session: &str,
    ) -> Result<Traits> {
        self.read_consistently(|view| view.traits_at(now, days, include_agents, session))
    }

    fn traits_at(
        &self,
        now: &Zoned,
        days: usize,
        include_agents: bool,
        session: &str,
    ) -> Result<Traits> {
        if !matches!(days, 7 | 30) || session.is_empty() {
            return Err(Error::Invalid);
        }
        let start = now
            .date()
            .checked_sub(((days - 1) as i64).days())
            .and_then(|day| day.to_zoned(now.time_zone().clone()))
            .map_err(|_| Error::Invalid)?
            .timestamp()
            .as_millisecond();
        let tx = &self.db;
        let version = version(tx)?;
        let mut counts: [Vec<Share>; 3] = Default::default();
        let available = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='conversation_turns')",
            [],
            |row| row.get::<_, bool>(0),
        )?;
        if available {
            let mut sql = tx.prepare_cached(
                "WITH turns AS (
                  SELECT model,effort,speed,
                    row_number() OVER (PARTITION BY event ORDER BY effort IS NULL,speed IS NULL,at,ns,source) AS ordinal
                  FROM conversation_turns
                  WHERE session=?1 AND at>=?2 AND (at,ns)<=(?3,?4)
                   AND (?5 OR agent=0)
                   AND source IN (SELECT id FROM conversation_sources WHERE profile=?6)
                ), names AS (
                  SELECT 0 AS kind, model AS name FROM turns WHERE ordinal=1
                  UNION ALL SELECT 1,effort FROM turns WHERE ordinal=1 AND effort IS NOT NULL
                  UNION ALL SELECT 2,speed FROM turns WHERE ordinal=1 AND speed IS NOT NULL
                )
                SELECT kind,name,count(*) FROM names
                GROUP BY kind,name ORDER BY kind,count(*) DESC,name",
            )?;
            let at = now.timestamp();
            let mut rows = sql.query(params![
                session,
                start,
                at.as_millisecond(),
                at.as_nanosecond().rem_euclid(1_000_000) as u32,
                include_agents,
                self.conversation_profile
            ])?;
            while let Some(row) = rows.next()? {
                let group = &mut counts[row.get::<_, usize>(0)?];
                let turns: i64 = row.get(2)?;
                if let Some(other) = group.get_mut(5) {
                    other.turns += turns;
                } else {
                    let label = if group.len() == 5 {
                        None
                    } else {
                        Some(row.get(1)?)
                    };
                    group.push(Share { label, turns });
                }
            }
        }
        let [models, efforts, speeds] = counts;
        Ok(Traits {
            version,
            models,
            efforts,
            speeds,
        })
    }
}
