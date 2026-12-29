//! Keep source links only for data first created by native collection.
//! A replay can link another copy to a known row, but cannot silently take
//! ownership of imported or older records. A new link alone is cursor state.
use super::{Evidence, Result, Session, UsageEvent, Writer};
use rusqlite::{OptionalExtension, params};

pub(super) const LINK_EVENT: &str = "INSERT OR IGNORE INTO native_events(event,source)
     SELECT id,?2 FROM events WHERE id=?1 AND native_source<>?2";
pub(super) const LINK_IMAGE: &str = "INSERT OR IGNORE INTO native_images(image,source)
     SELECT ?1,?2 WHERE ?3 OR EXISTS(SELECT 1 FROM native_images WHERE image=?1)";

impl Writer<'_> {
    pub(super) fn origin(&mut self, source: &str) -> Result<i64> {
        if let Some(id) = self
            .tx
            .prepare_cached("SELECT id FROM native_sources WHERE source=?1")?
            .query_row([source], |r| r.get(0))
            .optional()?
        {
            return Ok(id);
        }
        self.tx
            .prepare_cached("INSERT INTO native_sources(source) VALUES(?1)")?
            .execute([source])?;
        self.progress_only += 1;
        Ok(self.tx.last_insert_rowid())
    }

    pub(super) fn native_session(&mut self, item: &Session) -> Result<()> {
        let known = self
            .tx
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1)")?
            .query_row([&item.id], |r| r.get::<_, bool>(0))?;
        self.session(item)?;
        if !known {
            self.tx
                .prepare_cached("INSERT INTO native_sessions VALUES(?1)")?
                .execute([&item.id])?;
        }
        Ok(())
    }

    pub(super) fn native_evidence(&mut self, source: &str, item: &Evidence) -> Result<()> {
        let before = self.tx.total_changes();
        self.evidence(source, item)?;
        if before != self.tx.total_changes() {
            self.tx
                .prepare_cached("INSERT INTO native_evidence VALUES(?1,?2,?3)")?
                .execute(params![source, item.position, item.occurred_ms])?;
            if matches!(
                item.reason.as_str(),
                coderim_ingest::UNRESOLVED_BASELINE | super::boundary::UNPROVEN
            ) {
                self.staged_evidence.insert(
                    (source.to_owned(), item.position, item.occurred_ms),
                    self.tx.total_changes() - before,
                );
            }
        }
        Ok(())
    }

    pub(super) fn staged_projection(&mut self, source: &str, event: &UsageEvent, inserted: usize) {
        if let Some(changes) =
            self.staged_evidence
                .get_mut(&(source.to_owned(), event.position, event.occurred_ms))
        {
            *changes += inserted as u64;
        }
    }

    /// A rotated copy may prove its own temporary uncertainty against an
    /// existing imported row in the same transaction. Ignore only the
    /// insertions and cascading removal of this exact never-published key.
    /// Earlier evidence, actual events and enrichment still change history.
    pub(super) fn resolve_evidence(
        &mut self,
        source: String,
        event: &UsageEvent,
        reason: &str,
    ) -> Result<()> {
        let before = self.tx.total_changes();
        let removed = self
            .tx
            .prepare_cached(
                "DELETE FROM evidence WHERE source=?1 AND position=?2 AND at=?3 AND reason=?4",
            )?
            .execute(params![source, event.position, event.occurred_ms, reason])?;
        if removed != 0
            && let Some(inserted) =
                self.staged_evidence
                    .remove(&(source, event.position, event.occurred_ms))
        {
            self.progress_only += inserted + (self.tx.total_changes() - before);
        }
        self.pending = None;
        Ok(())
    }
}
