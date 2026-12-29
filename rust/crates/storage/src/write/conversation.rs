//! Commit auxiliary counts with the same cutoff, transaction and file cursor
//! as the accounting rows. Ignore keys from cleared, replayed tool blocks.
use super::{Batch, Result, Source, Writer};
use coderim_ingest::conversation::Kind;
use rusqlite::{OptionalExtension, params};

impl Writer<'_> {
    /// An obsolete chart can be dropped only inside its replacement
    /// transaction. Empty file markers and tier lookups are cursor state.
    pub(crate) fn retire_chart(&mut self, key: &str, stale_only: bool) -> Result<()> {
        let Some((id, history)) = self
            .tx
            .prepare_cached(
                "SELECT id,
                EXISTS (SELECT 1 FROM conversation_events WHERE source=s.id) OR
                EXISTS (SELECT 1 FROM conversation_turns WHERE source=s.id)
             FROM conversation_sources s WHERE source=?1 AND profile=?2
             AND (NOT ?3 OR EXISTS (SELECT 1 FROM conversation_stale WHERE source=s.id))",
            )?
            .query_row(params![key, self.conversation_profile, stale_only], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?))
            })
            .optional()?
        else {
            return Ok(());
        };
        let before = self.tx.total_changes();
        self.tx
            .prepare_cached("DELETE FROM conversation_sources WHERE id=?1")?
            .execute([id])?;
        if !history {
            self.progress_only += self.tx.total_changes() - before;
        }
        Ok(())
    }

    pub(super) fn exclude_answer(&self, id: &str) -> Result<()> {
        if self.provider == Source::Claude {
            self.tx
                .prepare_cached(
                    "DELETE FROM conversation_events WHERE (source,event) IN
                 (SELECT source,event FROM conversation_owners WHERE owner=?1)",
                )?
                .execute([id])?;
            self.tx
                .prepare_cached(
                    "DELETE FROM conversation_turns WHERE (source,event) IN
                 (SELECT source,event FROM conversation_owners WHERE owner=?1)",
                )?
                .execute([id])?;
            self.tx
                .prepare_cached("DELETE FROM conversation_owners WHERE owner=?1")?
                .execute([id])?;
        }
        Ok(())
    }

    pub(crate) fn conversation_batch(&mut self, key: &str, batch: &Batch) -> Result<()> {
        // Even files without messages can be marked complete. They must not
        // need repeated rescans when they contain only accounting rows.
        let source = if let Some(id) = self
            .tx
            .prepare_cached("SELECT id FROM conversation_sources WHERE source=?1 AND profile=?2")?
            .query_row([key, self.conversation_profile], |row| row.get::<_, i64>(0))
            .optional()?
        {
            id
        } else {
            self.tx
                .prepare_cached("INSERT INTO conversation_sources(source,profile) VALUES(?1,?2)")?
                .execute([key, self.conversation_profile])?;
            self.progress_only += 1;
            self.tx.last_insert_rowid()
        };
        for id in &batch.conversation_excluded {
            self.tx
                .prepare_cached("INSERT OR IGNORE INTO conversation_excluded VALUES(?1)")?
                .execute([id])?;
            self.tx
                .prepare_cached("DELETE FROM conversation_events WHERE event=?1")?
                .execute([id])?;
            self.tx
                .prepare_cached("DELETE FROM conversation_turns WHERE event=?1")?
                .execute([id])?;
        }
        if batch.conversation.is_empty() {
            return Ok(());
        }
        let mut insert = self.tx.prepare_cached(
            "INSERT OR IGNORE INTO conversation_events (source,event,kind,at,ns,label,agent,waiting)
             SELECT ?1,?2,?3,?4,?5, coalesce(CASE
               WHEN ?8 IS NULL THEN ?6
               WHEN ?8='' THEN (SELECT model FROM conversation_turns WHERE source=?1 ORDER BY at DESC,ns DESC LIMIT 1)
               ELSE (SELECT model FROM conversation_turns WHERE source=?1 AND session=?8 ORDER BY at DESC,ns DESC LIMIT 1)
             END, ?6),?7,?8
             WHERE NOT EXISTS(SELECT 1 FROM conversation_excluded WHERE event=?2)")?;
        let mut turn = self.tx.prepare_cached(
            "INSERT INTO conversation_turns (source,event,session,at,ns,agent,model,effort,speed)
             SELECT ?1,?2,?3,?4,?5,?6,?7,?8, coalesce(?9,
                (SELECT label FROM conversation_tiers WHERE source=?1 AND session=?3))
             WHERE NOT EXISTS(SELECT 1 FROM conversation_excluded WHERE event=?2)
             ON CONFLICT(source,event) DO UPDATE SET
                speed=coalesce(conversation_turns.speed,excluded.speed),
                effort=coalesce(conversation_turns.effort,excluded.effort)
             WHERE (conversation_turns.speed IS NULL AND excluded.speed IS NOT NULL)
                OR (conversation_turns.effort IS NULL AND excluded.effort IS NOT NULL)",
        )?;
        let pending = || {
            self.tx.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM conversation_events WHERE source=?1 AND waiting IS NOT NULL)")?
            .query_row([source], |r| r.get::<_,bool>(0))
        };
        let mut unresolved = self.provider == Source::Claude && pending()?;
        for item in &batch.conversation {
            if self.excluded(item.occurred_ms, item.sub_ms_ns) {
                continue;
            }
            if let Some(owner) = item.owner.as_deref() {
                if self
                    .replay_before
                    .is_some_and(|time| item.occurred_ms <= time)
                    || self
                        .tx
                        .prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM excluded WHERE id=?1)
                           OR EXISTS(SELECT 1 FROM conversation_excluded WHERE event=?2)",
                        )?
                        .query_row(params![owner, item.id], |r| r.get::<_, bool>(0))?
                {
                    continue;
                }
                self.progress_only += self
                    .tx
                    .prepare_cached("INSERT OR IGNORE INTO conversation_owners VALUES(?1,?2,?3)")?
                    .execute(params![source, item.id, owner])?
                    as u64;
            }
            let (kind, waiting) = match &item.kind {
                Kind::Message => (
                    0,
                    (self.provider == Source::Claude).then_some(&item.session),
                ),
                Kind::Tool => (1, None),
                Kind::Skill => (2, None),
                Kind::Tier => {
                    self.progress_only += self
                        .tx
                        .prepare_cached(
                            "INSERT INTO conversation_tiers VALUES(?1,?2,?3)
                         ON CONFLICT(source,session) DO UPDATE SET label=excluded.label
                         WHERE conversation_tiers.label<>excluded.label",
                        )?
                        .execute(params![source, item.session, item.label])?
                        as u64;
                    continue;
                }
                Kind::Turn { effort, speed } => {
                    let recorded = turn.execute(params![
                        source,
                        item.id,
                        item.session,
                        item.occurred_ms,
                        item.sub_ms_ns,
                        item.agent,
                        item.label,
                        effort,
                        speed
                    ])?;
                    if recorded != 0 && unresolved {
                        // Resolve messages in the same source on their send
                        // day. Claude can omit the session on the user row.
                        self.tx
                            .prepare_cached(
                                "UPDATE conversation_events SET label=?3,waiting=NULL,
                                resolved=CASE WHEN waiting='' THEN ?2 END
                             WHERE source=?1 AND waiting IN (?2,'')",
                            )?
                            .execute(params![source, item.session, item.label])?;
                        unresolved = pending()?;
                    }
                    continue;
                }
            };
            let inserted = insert.execute(params![
                source,
                item.id,
                kind,
                item.occurred_ms,
                item.sub_ms_ns,
                item.label,
                item.agent,
                waiting
            ])?;
            unresolved |= inserted != 0 && waiting.is_some();
        }
        Ok(())
    }
}
