//! Optional counters are not distinct usage. Match a missing-last reading
//! to a richer copy by reconstructing its exact legacy key. Equal timestamps
//! alone do not suffice, particularly on Windows or with nested agents.
use super::{Batch, Platform, Result, Usage, UsageEvent, Writer};
use coderim_ingest::CounterStep;
use rusqlite::{OptionalExtension, params};

impl Writer<'_> {
    pub(super) fn rich_key(
        &self,
        event: &UsageEvent,
        step: &CounterStep,
        platform: Platform,
    ) -> Result<Option<String>> {
        let mut query = self.tx.prepare_cached(
            "SELECT e.id,e.input,e.cached,e.output,json_extract(g.projection,'$.last')
             FROM events e LEFT JOIN codex_gaps g ON e.id=g.event_id
             WHERE e.session_id IS ?1 AND e.at=?2 AND e.id<>?3 ORDER BY e.id",
        )?;
        let mut rows = query.query(params![event.session_id, event.occurred_ms, event.id])?;
        while let Some(row) = rows.next()? {
            let id = row.get::<_, String>(0)?;
            // A combined, not-yet-repartitioned interval can be larger
            // than its reported last turn.
            let last = match row.get::<_, Option<String>>(4)? {
                Some(json) => serde_json::from_str(&json)?,
                None => Usage {
                    input: row.get(1)?,
                    cached: row.get(2)?,
                    cache_write: None,
                    output: row.get(3)?,
                },
            };
            if step.key_with_last(event, Some(last), platform) == id {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    pub(super) fn alias(&mut self, missing: &str, rich: &str) -> Result<()> {
        self.progress_only += self
            .tx
            .prepare_cached(
                "INSERT OR IGNORE INTO codex_aliases(missing_id,event_id) VALUES(?1,?2)",
            )?
            .execute([missing, rich])? as u64;
        Ok(())
    }

    /// Native keys can be promoted to the more informative event-v2 ID.
    /// Carry over all source memberships and any unresolved earlier gap so
    /// a sparse copy arriving last can never enlarge the existing delta.
    fn promote(&mut self, missing: &str, next: &UsageEvent, last: Usage) -> Result<()> {
        let rich = next.id.as_str();
        let copied = self
            .tx
            .prepare_cached(
                "INSERT OR IGNORE INTO events SELECT ?2,at,session_id,parent_id,model,project_id,
              project_name,input,cached,written,output,high_context,position,sub_ms_ns,native_source
             FROM events WHERE id=?1",
            )?
            .execute([missing, rich])?;
        if copied != 0 {
            // A sparse copy can also omit turn_context. Prefer the fuller
            // source for the turn's classification when it spans no more
            // usage than the provisional interval.
            self.tx
                .prepare_cached(
                    "UPDATE events SET
                   model=coalesce(nullif(?2,'unknown'),model),
                   project_id=coalesce(?3,project_id),
                   project_name=CASE WHEN ?3 IS NULL THEN project_name ELSE ?4 END,
                   parent_id=coalesce(?5,parent_id), position=?6
                 WHERE id=?1 AND input>=?7 AND output>=?8",
                )?
                .execute(params![
                    rich,
                    next.model,
                    next.project_id,
                    next.project_name,
                    next.parent_id,
                    next.position,
                    next.usage.input,
                    next.usage.output
                ])?;
            self.tx
                .prepare_cached(
                    "UPDATE codex_gaps SET event_id=?2,
                 projection=json_set(projection,'$.last',json(?3)) WHERE event_id=?1",
                )?
                .execute(params![missing, rich, serde_json::to_string(&last)?])?;
            self.tx
                .prepare_cached(
                    "DELETE FROM codex_gaps WHERE event_id=?1 AND EXISTS(
                     SELECT 1 FROM events WHERE id=?1 AND input=?2 AND cached=?3 AND output=?4)",
                )?
                .execute(params![rich, last.input, last.cached, last.output])?;
        }
        for sql in [
            "UPDATE OR IGNORE native_events SET event=?2 WHERE event=?1",
            "UPDATE OR IGNORE codex_anchors SET event_id=?2 WHERE event_id=?1",
            "UPDATE OR IGNORE codex_anchors SET target=?2 WHERE target=?1",
        ] {
            self.tx.prepare_cached(sql)?.execute([missing, rich])?;
        }
        self.tx
            .prepare_cached("DELETE FROM events WHERE id=?1")?
            .execute([missing])?;
        self.alias(missing, rich)?;
        self.pending = None;
        Ok(())
    }

    pub(super) fn match_richer(
        &mut self,
        event: &mut UsageEvent,
        missing: String,
        last: Usage,
    ) -> Result<u64> {
        let (native, excluded) = self
            .tx
            .prepare_cached(
                "SELECT (SELECT native_source IS NOT NULL FROM events WHERE id=?1),
                 EXISTS(SELECT 1 FROM excluded WHERE id=?1)",
            )?
            .query_row([&missing], |r| {
                Ok((r.get::<_, Option<bool>>(0)?, r.get::<_, bool>(1)?))
            })?;
        if excluded || native == Some(false) {
            // Known tombstones and imported IDs outrank a richer rendition.
            event.id = missing;
            return Ok(0);
        }
        if native.is_none() {
            return Ok(0);
        }
        if self
            .tx
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM excluded WHERE id=?1)")?
            .query_row([&event.id], |r| r.get::<_, bool>(0))?
        {
            self.exclude(&missing)?;
        } else {
            self.promote(&missing, event, last)?;
        }
        Ok(1)
    }

    pub(super) fn match_counterparts(
        &mut self,
        batch: &mut Batch,
        platform: Platform,
    ) -> Result<u64> {
        if batch.events.is_empty() {
            return Ok(0);
        }
        let check_rich = self.tx.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM codex_missing_last)
             OR EXISTS(SELECT 1 FROM excluded) OR EXISTS(SELECT 1 FROM events WHERE native_source IS NULL)"
        )?.query_row([], |r|r.get::<_,bool>(0))?;
        let mut steps = batch.counters.iter().peekable();
        let mut changed = 0;
        for (index, event) in batch.events.iter_mut().enumerate() {
            let Some(step) = steps.next_if(|s| s.index == index) else {
                // Metadata enrichment can be emitted by an older checkpoint
                // after another source already supplied the missing last.
                if let Some(rich) = self
                    .tx
                    .prepare_cached("SELECT event_id FROM codex_aliases WHERE missing_id=?1")?
                    .query_row([&event.id], |r| r.get(0))
                    .optional()?
                {
                    event.id = rich;
                }
                continue;
            };
            let Some(last) = step.last else {
                if let Some(rich) = self.rich_key(event, step, platform)? {
                    self.alias(&event.id, &rich)?;
                    event.id = rich;
                }
                continue;
            };
            if !check_rich {
                continue;
            }
            let missing = step.key_with_last(event, None, platform);
            changed += self.match_richer(event, missing, last)?;
        }
        Ok(changed)
    }
}
