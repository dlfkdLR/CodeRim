//! A post-clear difference between cumulative counters may span deleted
//! turns. Persist only an opaque tombstone for a known final counter on
//! clear. A later scan must supply the actual counter again to prove it.
use super::{
    Batch, Evidence, NormalizationState, Platform, Result, Session, Writer,
    continuation::{Counters, consider, include_batch},
    gaps::subtract,
    origins::LINK_EVENT,
};
use coderim_domain::pricing::HIGH_CONTEXT_THRESHOLD;
use coderim_ingest::{BoundaryCandidate, CounterStep, UNRESOLVED_BASELINE};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) const UNPROVEN: &str = "post-clear counter has no verified predecessor";

fn proof(session: &str, point: &NormalizationState) -> Option<String> {
    let n = point.high_water.filter(|n| n.is_valid())?;
    let at = point.last_observed_ms?;
    // Cache-write detail may be absent in an otherwise identical copy.
    let key = format!(
        "cutoff-v1|{session}|{at}|{}|{}|{}|{}",
        point.last_sub_ms_ns, n.input, n.cached, n.output
    );
    Some(format!("{:x}", Sha256::digest(key.as_bytes())))
}

pub(crate) fn remember_cutoff(db: &Connection, through: i64) -> Result<()> {
    db.execute_batch(
        "DELETE FROM codex_cutoff_proofs;
         INSERT OR IGNORE INTO excluded SELECT missing_id FROM codex_aliases;",
    )?;
    // An unfinished, conflicting or superseded point cannot authorize
    // counting anything later. The most recent actual event is a lower
    // bound on how far we must have read the original session.
    let mut sources = db.prepare_cached(
        "SELECT json_extract(state,'$.session_id'),json_extract(state,'$.normalization')
         FROM checkpoints WHERE stamp LIKE 'complete:%' AND json_extract(state,'$.session_id') IS NOT NULL
         UNION ALL SELECT session_id,state FROM codex_anchors WHERE pending_source=''
         UNION ALL SELECT session_id,state FROM legacy_counters"
    )?;
    let mut candidates = BTreeMap::<String, Counters>::new();
    let mut rows = sources.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(json) = row.get::<_, Option<String>>(1)?
            && let Ok(counts) = serde_json::from_str(&json)
        {
            consider(candidates.entry(row.get(0)?).or_default(), counts);
        }
    }
    let mut latest = db.prepare_cached(
        "SELECT at,sub_ms_ns FROM events WHERE session_id=?1
         ORDER BY at DESC,sub_ms_ns DESC LIMIT 1",
    )?;
    let mut remember = db.prepare_cached("INSERT OR IGNORE INTO codex_cutoff_proofs VALUES(?1)")?;
    for (session, states) in candidates {
        if let Some((time, Some(state))) = states.last_key_value()
            && !state.partial
            && time.0 <= through
            && let Some(end) = latest
                .query_row([&session], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?
            && end <= *time
            && let Some(token) = proof(&session, state)
        {
            remember.execute([token])?;
        }
    }
    Ok(())
}

impl Writer<'_> {
    fn verified_boundary(
        &self,
        session: &str,
        candidates: &Counters,
        target: (i64, u32),
    ) -> Result<Option<NormalizationState>> {
        let Some((&(at, ns), Some(point))) = candidates.range(..target).next_back() else {
            return Ok(None);
        };
        if !self.excluded(at, ns) {
            // An observed post-clear predecessor also proves that the
            // difference cannot include any deleted turn. A pending head
            // without an actual accepted row is insufficient.
            let present = self
                .tx
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM events
                 WHERE session_id=?1 AND at=?2 AND sub_ms_ns=?3)",
                )?
                .query_row(params![session, at, ns], |r| r.get::<_, bool>(0))?;
            return Ok((present && !point.partial).then_some(*point));
        }
        let Some(token) = proof(session, point) else {
            return Ok(None);
        };
        let valid = self
            .tx
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM codex_cutoff_proofs WHERE proof=?1)")?
            .query_row([token], |r| r.get::<_, bool>(0))?;
        Ok(valid.then_some(*point))
    }

    pub(super) fn reconcile_cutoff(
        &mut self,
        source: &str,
        batch: &Batch,
        platform: Platform,
        terminal: bool,
        resolved: &mut Counters,
    ) -> Result<u64> {
        let reason = if self.cutoff.is_some() {
            UNPROVEN
        } else {
            UNRESOLVED_BASELINE
        };
        if let Some(candidate) = &batch.boundary {
            let event = &candidate.event;
            self.native_evidence(
                source,
                &Evidence {
                    position: event.position,
                    occurred_ms: event.occurred_ms,
                    sub_ms_ns: event.sub_ms_ns,
                    reason: reason.into(),
                },
            )?;
            if let Some(session) = &event.session_id {
                let inserted = self
                    .tx
                    .prepare_cached(
                        "INSERT OR IGNORE INTO codex_after_clear
                     SELECT source,position,at,?4,?5 FROM evidence
                     WHERE source=?1 AND position=?2 AND at=?3 AND reason=?6",
                    )?
                    .execute(params![
                        source,
                        event.position,
                        event.occurred_ms,
                        session,
                        serde_json::to_string(candidate)?,
                        reason
                    ])?;
                self.staged_projection(source, event, inserted);
            }
        }
        let Some(session) = batch.checkpoint.session_id.as_deref() else {
            return Ok(0);
        };
        let mut after = 0_i64;
        let mut changed = 0;
        let mut points = None;
        loop {
            let next = self
                .tx
                .prepare_cached(
                    "SELECT rowid,source,projection FROM codex_after_clear
                 WHERE session_id=?1 AND rowid>?2 ORDER BY rowid LIMIT 1",
                )?
                .query_row(params![session, after], |r| {
                    Ok((r.get(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                })
                .optional()?;
            let Some((row, owner, json)) = next else {
                break;
            };
            after = row;
            let mut candidate: BoundaryCandidate = serde_json::from_str(&json)?;
            let event = &mut candidate.event;
            let mut step = CounterStep {
                index: 0,
                before: NormalizationState::default(),
                total: candidate.total,
                last: None,
                ordinal: candidate.ordinal,
            };
            let origin = self.origin(&owner)?;
            if let Some(rich) = self.rich_key(event, &step, platform)? {
                self.alias(&event.id, &rich)?;
                event.id = rich;
            } else if !self
                .tx
                .prepare_cached("SELECT EXISTS(SELECT 1 FROM events WHERE id=?1)")?
                .query_row([&event.id], |r| r.get::<_, bool>(0))?
            {
                // Before any clear, an incomplete rotated head without a
                // reported last can only be repaired by a matching full key.
                if self.cutoff.is_none() {
                    continue;
                }
                let candidates = match points.as_ref() {
                    Some(prior) => prior,
                    None => {
                        let mut candidates = self.counters(session, None)?;
                        if terminal {
                            consider(&mut candidates, batch.checkpoint.normalization);
                        }
                        if let Some(pending) = &batch.boundary {
                            consider(&mut candidates, pending.before);
                        }
                        include_batch(&mut candidates, session, batch);
                        points.insert(candidates)
                    }
                };
                let previous = self.verified_boundary(session, candidates, event.instant())?;
                let Some(before) = previous else { continue };
                let Some(usage) = before
                    .high_water
                    .and_then(|n| subtract(candidate.total, n))
                    .filter(|u| u.total() > 0)
                else {
                    continue;
                };
                event.usage = usage;
                event.high_context = (usage.input <= HIGH_CONTEXT_THRESHOLD).then_some(false);
                if !self.event_for(event, platform, Some(origin))? {
                    continue;
                }
                self.tx
                    .prepare_cached("INSERT INTO codex_missing_last VALUES(?1)")?
                    .execute([&event.id])?;
                step.before = before;
                self.track_gap(&owner, event, &step)?;
                if terminal || owner != source {
                    self.tx.prepare_cached(
                        "UPDATE codex_gaps SET confirmed=1,pending_source=NULL WHERE event_id=?1"
                    )?.execute([&event.id])?;
                }
                self.native_session(&Session {
                    id: session.to_owned(),
                    parent_id: event.parent_id.clone(),
                    project_id: event.project_id.clone(),
                    project_name: event.project_name.clone(),
                    ..Default::default()
                })?;
                consider(
                    resolved,
                    NormalizationState {
                        high_water: Some(candidate.total),
                        last_observed_ms: Some(event.occurred_ms),
                        last_sub_ms_ns: event.sub_ms_ns,
                        ..Default::default()
                    },
                );
                changed += 1;
            }
            self.progress_only += self
                .tx
                .prepare_cached(LINK_EVENT)?
                .execute(params![event.id, origin])? as u64;
            self.resolve_evidence(owner, event, reason)?;
        }
        Ok(changed)
    }
}
