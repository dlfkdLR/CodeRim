//! A rotated macOS source may begin with a previous session's cumulative
//! total. Delay that single row until the exact previous counters are known.
//! Never use a filename, guessed delta, missing last usage or future sample.

use super::{Batch, NormalizationState, Platform, Result, Writer};
use crate::collect::{IN_PROGRESS, INCOMPLETE_EOF};
use coderim_ingest::{Continuation, UNRESOLVED_BASELINE};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;

pub(super) type Counters = BTreeMap<(i64, u32), Option<NormalizationState>>;

/// A replacement can take many transactions to reach the overlapping rows.
/// Save only a complete, retained endpoint. Never retain source metadata or
/// promote an unfinished, discarded or imported cursor into new evidence.
pub(crate) fn retire_checkpoints(db: &Connection, source: Option<&str>) -> Result<u64> {
    let abandoned = db
        .prepare_cached(
            "DELETE FROM codex_anchors WHERE pending_source<>''
               AND (?1 IS NULL OR pending_source=?1)",
        )?
        .execute([source])?;
    let interrupted = db
        .prepare_cached(
            "UPDATE codex_gaps SET pending_source=NULL WHERE pending_source IS NOT NULL
               AND (?1 IS NULL OR pending_source=?1)",
        )?
        .execute([source])?;
    let inserted = db
        .prepare_cached(
            "INSERT OR IGNORE INTO codex_anchors(target,event_id,session_id,state)
         SELECT e.id,e.id,e.session_id,json_extract(c.state,'$.normalization')
         FROM checkpoints c JOIN events e ON e.rowid=(
             SELECT rowid FROM events
             WHERE session_id=json_extract(c.state,'$.session_id')
               AND at=json_extract(c.state,'$.normalization.last_observed_ms')
               AND sub_ms_ns=json_extract(c.state,'$.normalization.last_sub_ms_ns')
             LIMIT 1)
         WHERE (?1 IS NULL OR c.source=?1) AND c.stamp LIKE 'complete:%'
           AND json_extract(c.state,'$.normalization.high_water') IS NOT NULL
           AND coalesce(json_extract(c.state,'$.normalization.partial'),0)=0",
        )?
        .execute([source])?;
    Ok((abandoned + interrupted + inserted) as u64)
}

pub(super) fn consider(states: &mut Counters, counter: NormalizationState) {
    let Some(time) = counter.last_observed_ms else {
        return;
    };
    let time = (time, counter.last_sub_ms_ns);
    let value = states.entry(time).or_insert(Some(counter));
    if value.is_some_and(|state| state.high_water != counter.high_water) {
        *value = None;
    } else if value.is_some_and(|state| state.partial) && !counter.partial {
        // Exact and partial copies of the very same counter are not
        // ambiguous. Prefer the proven one regardless of their scan order.
        *value = Some(counter);
    }
}

pub(super) fn include_batch(states: &mut Counters, session: &str, batch: &Batch) {
    for step in &batch.counters {
        let event = &batch.events[step.index];
        if event.session_id.as_deref() != Some(session) {
            continue;
        }
        consider(states, step.before);
        consider(
            states,
            NormalizationState {
                high_water: Some(step.total),
                last_observed_ms: Some(event.occurred_ms),
                last_sub_ms_ns: event.sub_ms_ns,
                ..Default::default()
            },
        );
    }
}

impl Writer<'_> {
    pub(crate) fn retire_source(&mut self, source: &str) -> Result<()> {
        self.retire_chart(source, false)?;
        if self.provider == coderim_ingest::Source::Codex {
            self.progress_only += retire_checkpoints(&self.tx, Some(source))?;
        }
        Ok(())
    }

    /// The matching point may precede more observations or a metadata-only
    /// batch. Keep only the nearest earlier event for this head and source.
    /// Do not use it until the entire source has reached EOF.
    fn stage_predecessor(
        &mut self,
        source: &str,
        session: &str,
        batch: &Batch,
        candidate: &Continuation,
    ) -> Result<()> {
        let when = (candidate.event.occurred_ms, candidate.sub_ms_ns);
        let Some((point, step)) = batch.counters.iter().rev().find_map(|step| {
            let point = &batch.events[step.index];
            (point.session_id.as_deref() == Some(session) && point.instant() < when)
                .then_some((point, step))
        }) else {
            return Ok(());
        };
        let state = NormalizationState {
            high_water: Some(step.total),
            last_observed_ms: Some(point.occurred_ms),
            last_sub_ms_ns: point.sub_ms_ns,
            ..Default::default()
        };
        self.progress_only += self
            .tx
            .prepare_cached(
                "INSERT OR REPLACE INTO codex_anchors(event_id,session_id,state,pending_source,target)
                 SELECT id,session_id,?2,?3,?4 FROM events WHERE id=?1",
            )?
            .execute(params![
                point.id,
                serde_json::to_string(&state)?,
                source,
                candidate.event.id
            ])? as u64;
        Ok(())
    }

    pub(super) fn reconcile_segments(
        &mut self,
        source: &str,
        session: &str,
        batch: &Batch,
        terminal: bool,
        resolved: &mut Counters,
    ) -> Result<u64> {
        if let Some(candidate) = &batch.continuation {
            let inserted = self.tx.prepare_cached(
                "INSERT OR IGNORE INTO codex_continuations(source,position,at,session_id,projection)
                 SELECT source,position,at,?4,?5 FROM evidence
                 WHERE source=?1 AND position=?2 AND at=?3 AND reason=?6",
            )?.execute(params![
                source, candidate.event.position, candidate.event.occurred_ms, session,
                serde_json::to_string(candidate)?, UNRESOLVED_BASELINE
            ])?;
            self.staged_projection(source, &candidate.event, inserted);
        }

        // Read one projected row at a time and close the statement before
        // updating the database. A copied log may have several evidence rows.
        let mut changed = 0;
        let mut after = 0_i64;
        let mut counters = None;
        loop {
            let row = self
                .tx
                .prepare_cached(
                    "SELECT rowid,source,projection FROM codex_continuations
                 WHERE session_id=?1 AND rowid>?2 ORDER BY rowid LIMIT 1",
                )?
                .query_row(params![session, after], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .optional()?;
            let Some((rowid, owner, projection)) = row else {
                break;
            };
            after = rowid;
            let candidate: Continuation = serde_json::from_str(&projection)?;
            let event = &candidate.event;
            if event.session_id.as_deref() != Some(session)
                || self.excluded(event.occurred_ms, candidate.sub_ms_ns)
                || self.replay_before.is_some_and(|t| event.occurred_ms <= t)
            {
                continue;
            }
            let mut existing = self
                .tx
                .prepare_cached("SELECT EXISTS(SELECT 1 FROM events WHERE id=?1 AND at=?2)")?
                .query_row(params![event.id, event.occurred_ms], |row| {
                    row.get::<_, bool>(0)
                })?;
            if !existing {
                let when = (event.occurred_ms, candidate.sub_ms_ns);
                if !terminal {
                    self.stage_predecessor(source, session, batch, &candidate)?;
                    if batch.continuation.is_none() {
                        continue;
                    }
                }
                // Materialize only once for all pending copies of this
                // session. There is one watermark per source, not per event.
                let states = match counters.as_mut() {
                    Some(states) => states,
                    None => {
                        let mut states = self.counters(session, terminal.then_some(source))?;
                        if terminal {
                            consider(&mut states, batch.checkpoint.normalization);
                            include_batch(&mut states, session, batch);
                        }
                        counters.insert(states)
                    }
                };
                self.gap_predecessors(states, session, when.0, when.0)?;
                let before = states
                    .range(..when)
                    .next_back()
                    .and_then(|(_, prior)| prior.as_ref());
                if !before.is_some_and(|state| candidate.follows(state)) {
                    continue;
                }
            }
            let mut confirmed = candidate.event;
            if let Some(missing) = candidate.without_last {
                let last = confirmed.usage;
                changed += self.match_richer(&mut confirmed, missing, last)?;
                existing = self
                    .tx
                    .prepare_cached("SELECT EXISTS(SELECT 1 FROM events WHERE id=?1)")?
                    .query_row([&confirmed.id], |r| r.get(0))?;
            }
            let event = &confirmed;
            let origin = self.origin(&owner)?;
            let saved = self.event_for(event, Platform::Mac, Some(origin))?;
            if saved || existing {
                self.progress_only +=
                    self.tx
                        .prepare_cached(super::origins::LINK_EVENT)?
                        .execute(params![event.id, origin])? as u64;
                let (total, overflow) = candidate.required_previous.sum_with_overflow(event.usage);
                if !overflow {
                    consider(
                        resolved,
                        NormalizationState {
                            high_water: Some(total),
                            last_observed_ms: Some(event.occurred_ms),
                            last_sub_ms_ns: candidate.sub_ms_ns,
                            ..Default::default()
                        },
                    );
                }
                changed += u64::from(saved);
                self.resolve_evidence(owner, event, UNRESOLVED_BASELINE)?;
            }
        }
        if terminal {
            self.progress_only += self
                .tx
                .prepare_cached("DELETE FROM codex_anchors WHERE pending_source=?1")?
                .execute([source])? as u64;
        }
        Ok(changed)
    }

    pub(super) fn counters(&self, session: &str, completing: Option<&str>) -> Result<Counters> {
        // The latest earlier *complete* source wins. If copies disagree at
        // the same instant, keep the uncertainty visible.
        let mut states = Counters::new();
        let mut statement = self.tx.prepare_cached(
            "SELECT state,'' FROM legacy_counters WHERE session_id=?1
             UNION ALL
             SELECT state,'' FROM codex_anchors WHERE session_id=?1
               AND (pending_source='' OR pending_source=?2)
             UNION ALL
             SELECT json_extract(state,'$.normalization'),stamp FROM checkpoints
             WHERE json_extract(state,'$.session_id')=?1
             AND coalesce(json_extract(state,'$.skipping_oversized'),0)=0",
        )?;
        let mut rows = statement.query(params![session, completing])?;
        while let Some(row) = rows.next()? {
            let stamp: String = row.get(1)?;
            if stamp.starts_with(IN_PROGRESS) || stamp.starts_with(INCOMPLETE_EOF) {
                continue;
            }
            if let Some(state) = row.get::<_, Option<String>>(0)? {
                consider(&mut states, serde_json::from_str(&state)?);
            }
        }
        Ok(states)
    }
}
