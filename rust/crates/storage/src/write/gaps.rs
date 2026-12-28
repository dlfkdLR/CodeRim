//! A source-local delta may span more than one counter observation. Preserve
//! the total while it is the only evidence. If another copy proves a closer
//! baseline in the same session, assign that prefix to its own event exactly
//! once. Normal readings and imported events need no extra persistent rows.

use super::{
    Batch, NormalizationState, Result, Usage, UsageEvent, Writer,
    continuation::{Counters, include_batch},
};
use coderim_domain::pricing::HIGH_CONTEXT_THRESHOLD;
use coderim_ingest::CounterStep;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
struct Gap {
    before: NormalizationState,
    total: Usage,
    last: Option<Usage>,
}

pub(super) fn subtract(a: Usage, b: Usage) -> Option<Usage> {
    let value = Usage {
        input: a.input.checked_sub(b.input)?,
        cached: a.cached.checked_sub(b.cached)?,
        cache_write: match a.cache_write.zip(b.cache_write) {
            Some((a, b)) => Some(a.checked_sub(b)?),
            None => None,
        },
        output: a.output.checked_sub(b.output)?,
    };
    value.is_valid().then_some(value)
}

fn same_counts(a: Usage, b: Usage) -> bool {
    (a.input, a.cached, a.output) == (b.input, b.cached, b.output)
}

impl Gap {
    fn narrow(&self, previous: NormalizationState) -> Option<Usage> {
        let old = self.before.high_water?;
        let prior = previous.high_water?;
        if !prior.is_valid()
            || !old.is_valid()
            || !self.total.is_valid()
            || subtract(prior, old)?.total() == 0
        {
            return None;
        }
        let mut delta = subtract(self.total, prior)?;
        if delta.total() == 0 {
            return None;
        }
        if let Some(last) = self.last {
            // The counter may still span additional unobserved turns. It
            // cannot be shortened below the last reported turn.
            subtract(delta, last)?;
            if same_counts(delta, last) {
                delta.cache_write = delta.cache_write.or(last.cache_write);
            }
        }
        delta.is_valid().then_some(delta)
    }
}

impl Writer<'_> {
    /// A rotated first row or another sparse copy can be inside a gap whose
    /// checkpoint already points past it. For completed files its earlier
    /// endpoint can also establish the closest confirmed counter.
    pub(super) fn gap_predecessors(
        &self,
        states: &mut Counters,
        session: &str,
        earliest: i64,
        latest: i64,
    ) -> Result<()> {
        let mut stmt = self.tx.prepare_cached(
            "SELECT event_id,json_extract(projection,'$.before')
             FROM codex_gaps
             WHERE session_id=?1 AND at>=?2 AND confirmed=1
               AND json_extract(projection,'$.before.last_observed_ms')<=?3",
        )?;
        let mut rows = stmt.query(params![session, earliest, latest])?;
        while let Some(row) = rows.next()? {
            let before: NormalizationState = serde_json::from_str(&row.get::<_, String>(1)?)?;
            if !before.partial && self.covered(session, &row.get::<_, String>(0)?, &before)? {
                super::continuation::consider(states, before);
            }
        }
        Ok(())
    }

    pub(super) fn track_gap(
        &self,
        source: &str,
        event: &UsageEvent,
        step: &CounterStep,
    ) -> Result<()> {
        let (Some(session), Some(previous), Some(_)) = (
            event.session_id.as_deref(),
            step.before.high_water,
            step.before.last_observed_ms,
        ) else {
            return Ok(());
        };
        if step.last.is_some_and(|last| {
            same_counts(event.usage, last)
                || !last.is_valid()
                || subtract(event.usage, last).is_none()
        }) || !previous.is_valid()
            || subtract(step.total, previous) != Some(event.usage)
            || event.usage.total() < 2
        {
            return Ok(());
        }
        let gap = Gap {
            before: step.before,
            total: step.total,
            last: step.last,
        };
        self.tx
            .prepare_cached(
                "INSERT INTO codex_gaps(event_id,pending_source,session_id,at,projection)
                 VALUES(?1,?2,?3,?4,?5)",
            )?
            .execute(params![
                event.id,
                source,
                session,
                event.occurred_ms,
                serde_json::to_string(&gap)?
            ])?;
        Ok(())
    }

    /// An unresolved leading counter in a second source must not shrink a
    /// complete reading. A cleared predecessor may still bound a later delta.
    fn covered(&self, session: &str, target: &str, point: &NormalizationState) -> Result<bool> {
        let Some(at) = point.last_observed_ms else {
            return Ok(false);
        };
        if self.excluded(at, point.last_sub_ms_ns) {
            return Ok(true);
        }
        self.tx.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM events WHERE session_id=?1 AND at=?2 AND sub_ms_ns=?3 AND id<>?4)"
        )?.query_row(params![session,at,point.last_sub_ms_ns,target],|r|r.get(0)).map_err(Into::into)
    }

    pub(super) fn refine_gaps(
        &mut self,
        session: &str,
        batch: &Batch,
        mut resolved: Counters,
    ) -> Result<u64> {
        let (earliest, latest) = batch
            .counters
            .iter()
            .map(|step| batch.events[step.index].occurred_ms)
            .chain(resolved.keys().map(|k| k.0))
            .fold((i64::MAX, i64::MIN), |(a, b), t| (a.min(t), b.max(t)));
        let mut cursor = (earliest, 0_i64);
        let mut changed = 0;
        let mut points = None;
        let mut direct = BTreeMap::new();
        loop {
            // Read one sparse row at a time. Build the in-batch index only
            // if this session actually has an overlapping interval.
            let next = self
                .tx
                .prepare_cached(
                    "SELECT g.at,g.rowid,g.event_id,g.projection,e.sub_ms_ns
                 FROM codex_gaps g JOIN events e ON e.id=g.event_id
                 WHERE g.session_id=?1 AND (g.at,g.rowid)>(?2,?3)
                   AND json_extract(g.projection,'$.before.last_observed_ms')<=?4
                 ORDER BY g.at,g.rowid LIMIT 1",
                )?
                .query_row(params![session, cursor.0, cursor.1, latest], |r| {
                    Ok((
                        (r.get(0)?, r.get(1)?),
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, u32>(4)?,
                    ))
                })
                .optional()?;
            let Some((key, id, projection, fraction)) = next else {
                break;
            };
            cursor = key;
            let mut gap: Gap = serde_json::from_str(&projection)?;
            let at = (cursor.0, fraction);
            let states = match points.as_ref() {
                Some(states) => states,
                None => {
                    let mut states = self.counters(session, None)?;
                    for p in std::mem::take(&mut resolved).into_values().flatten() {
                        super::continuation::consider(&mut states, p);
                    }
                    include_batch(&mut states, session, batch);
                    self.gap_predecessors(&mut states, session, earliest, latest)?;
                    for step in &batch.counters {
                        let event = &batch.events[step.index];
                        if event.session_id.as_deref() == Some(session) {
                            direct.insert(event.id.as_str(), (step.before, event));
                        }
                    }
                    points.insert(states)
                }
            };
            let start = (
                gap.before.last_observed_ms.unwrap_or(i64::MIN),
                gap.before.last_sub_ms_ns,
            );
            // The same event ID includes the time, ordinal, last usage and
            // cumulative count. It proves ordering even at identical times.
            let exact = direct.get(id.as_str()).map(|(before, _)| *before);
            let prior = states.range(..at).next_back().and_then(|(_, p)| *p);
            let mut replacement = None;
            for (candidate, in_order) in [(exact, true), (prior, false)] {
                let Some(point) = candidate else { continue };
                let Some(time) = point.last_observed_ms.map(|ms| (ms, point.last_sub_ms_ns)) else {
                    continue;
                };
                if time < start || time > at || (!in_order && time == start) {
                    continue;
                }
                let Some(delta) = gap.narrow(point) else {
                    continue;
                };
                if (!in_order || point.partial) && !self.covered(session, &id, &point)? {
                    continue;
                }
                if replacement.is_none_or(|(_, old)| subtract(old, delta).is_some()) {
                    replacement = Some((point, delta));
                }
            }
            let Some((point, mut usage)) = replacement else {
                continue;
            };
            // The old endpoint may predate cache-write accounting. Preserve
            // the richer split if a complete copy arrived in this same batch.
            let matched = direct
                .get(id.as_str())
                .map(|(_, event)| *event)
                .filter(|event| same_counts(event.usage, usage));
            if let Some(event) = matched {
                usage.cache_write = usage.cache_write.or(event.usage.cache_write);
            }
            let done = gap.last.is_some_and(|last| same_counts(last, usage));
            let high = if usage.input <= HIGH_CONTEXT_THRESHOLD {
                Some(false)
            } else {
                matched
                    .and_then(|event| event.high_context)
                    .or_else(|| (gap.last == Some(usage)).then_some(true))
            };
            self.tx.prepare_cached(
                "UPDATE events SET input=?2,cached=?3,written=?4,output=?5,high_context=?6 WHERE id=?1"
            )?.execute(params![id,usage.input,usage.cached,usage.cache_write,usage.output,high])?;
            if done {
                self.tx
                    .prepare_cached("DELETE FROM codex_gaps WHERE event_id=?1")?
                    .execute([id])?;
            } else {
                gap.before = point;
                self.tx
                    .prepare_cached("UPDATE codex_gaps SET projection=?1 WHERE event_id=?2")?
                    .execute(params![serde_json::to_string(&gap)?, id])?;
            }
            self.pending = None;
            changed += 1;
        }
        Ok(changed)
    }
}
