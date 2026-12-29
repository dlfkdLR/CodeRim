//! Reconcile *discard criteria* only, never usage from two histories. Applied
//! only to a private staged copy. Reject a candidate that would expose an
//! already deleted row, including images and conversation-only events.
use super::{Error, Result, Store, version};
use coderim_ingest::Platform;
use rusqlite::{TransactionBehavior, params};

impl Store {
    pub fn has_deletions(&self) -> Result<bool> {
        if self.version()?.cutoff_ms.is_some()
            || self
                .db
                .query_row("SELECT EXISTS(SELECT 1 FROM excluded)", [], |r| {
                    r.get::<_, bool>(0)
                })?
        {
            return Ok(true);
        }
        Ok(self.db.table_exists(None, "conversation_excluded")?
            && self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM conversation_excluded)",
                [],
                |r| r.get::<_, bool>(0),
            )?)
    }

    /// Never call this on an active or retained store. The caller compares
    /// the candidate's counts again and discards it on any conflict.
    pub fn inherit_deletions(&mut self, previous: &Store, platform: Platform) -> Result<()> {
        if self.provider != previous.provider {
            return Err(Error::Invalid);
        }
        previous.check_platform(platform)?;
        self.check_platform(platform)?;
        let prior = previous.version()?;
        let prior_ns = previous.cutoff_sub_ms_ns()?;
        let current_ns = self.cutoff_sub_ms_ns()?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = version(&tx)?;
        let mut changed = false;
        if let Some(ms) = prior.cutoff_ms
            && Some((ms, prior_ns)) > current.cutoff_ms.map(|t| (t, current_ns))
        {
            let ambiguous = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM events WHERE (at,sub_ms_ns)<=(?1,?2))
                 OR EXISTS(SELECT 1 FROM images WHERE (at,sub_ms_ns)<=(?1,?2))
                 OR EXISTS(SELECT 1 FROM evidence WHERE (at,sub_ms_ns)<=(?1,?2))
                 OR EXISTS(SELECT 1 FROM sessions WHERE started_ms<=?1
                    OR (started_ms IS NULL AND (legacy_image_count>0 OR NOT EXISTS(
                        SELECT 1 FROM events WHERE session_id=sessions.id))))
                 OR EXISTS(SELECT 1 FROM conversation_events WHERE (at,ns)<=(?1,?2))
                 OR EXISTS(SELECT 1 FROM conversation_turns WHERE (at,ns)<=(?1,?2))",
                params![ms, prior_ns],
                |r| r.get::<_, bool>(0),
            )?;
            if ambiguous {
                return Err(Error::Conflict);
            }
            tx.execute(
                "UPDATE metadata SET cutoff_ms=?1,cutoff_sub_ms_ns=?2",
                params![ms, prior_ns],
            )?;
            if self.provider == coderim_ingest::Source::Codex {
                // A predecessor proof belongs to this store's old boundary.
                // Never use it to authorize a later cumulative delta.
                tx.execute("DELETE FROM codex_cutoff_proofs", [])?;
            }
            changed = true;
        }
        // Stream the prior exclusions. Loading a large cleared history's
        // entire ID set into memory would make switching needlessly expensive.
        for (table, column, conflicts) in [
            (
                "excluded",
                "id",
                "SELECT EXISTS(SELECT 1 FROM events WHERE id=?1)
                OR EXISTS(SELECT 1 FROM images WHERE id=?1)
                OR EXISTS(SELECT 1 FROM conversation_owners WHERE owner=?1)",
            ),
            (
                "conversation_excluded",
                "event",
                "SELECT EXISTS(SELECT 1 FROM conversation_events WHERE event=?1)
                OR EXISTS(SELECT 1 FROM conversation_turns WHERE event=?1)",
            ),
        ] {
            if !previous.db.table_exists(None, table)? {
                continue;
            }
            let mut query = previous
                .db
                .prepare(&format!("SELECT {column} FROM {table}"))?;
            let mut insert = tx.prepare(&format!("INSERT OR IGNORE INTO {table} VALUES(?1)"))?;
            let mut collision = tx.prepare(conflicts)?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let key = row.get::<_, String>(0)?;
                if collision.query_row([&key], |r| r.get::<_, bool>(0))? {
                    return Err(Error::Conflict);
                }
                changed |= insert.execute([key])? > 0;
            }
        }
        if previous.version()? != prior {
            return Err(Error::Conflict);
        }
        if changed {
            tx.execute(
                "UPDATE metadata SET identity_platform=?1,epoch=epoch+1,
                revision=revision+1,history_revision=revision+1",
                [platform.name()],
            )?;
        }
        tx.commit()?;
        self.cached.get_mut().take();
        Ok(())
    }
}
