//! Collection recency is independent of token timestamps, summary caches and
//! history revisions. A successful unchanged pass must not invalidate a chart
//! or disable a safe rollback. This table is optional on older databases.
use super::{Error, Result, Store, Version, version};
use rusqlite::{TransactionBehavior, params};

impl Store {
    /// Take the legacy timestamp before the first scan can add any events.
    /// In particular a failed first pass cannot use a newly imported row as
    /// evidence that *all* of the sources were successfully inspected.
    pub fn initialize_source_checks(&mut self, through: i64) -> Result<()> {
        if self.db.table_exists(None, "source_checks")? {
            return Ok(());
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !tx.table_exists(None, "source_checks")? {
            tx.execute_batch(
                "CREATE TABLE source_checks(
                profile TEXT PRIMARY KEY, epoch INTEGER NOT NULL, checked_ms INTEGER NOT NULL
            ) STRICT, WITHOUT ROWID;",
            )?;
            tx.execute(
                "INSERT INTO source_checks SELECT ?1,epoch,latest FROM metadata,
                    (SELECT max(at) AS latest FROM events WHERE (at,sub_ms_ns)<=(?2,0))
                 WHERE latest IS NOT NULL",
                params![self.conversation_profile, through],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The public v1 timestamp used to contain the latest event. Preserve
    /// that value for read-only legacy reports until a scan can replace it.
    pub fn last_source_check(&self, legacy: Option<i64>) -> Result<Option<i64>> {
        if !self.db.table_exists(None, "source_checks")? {
            return Ok(legacy);
        }
        Ok(self.db.query_row(
            "SELECT max(checked_ms) FROM source_checks
             WHERE epoch=(SELECT epoch FROM metadata) AND (?1='' OR profile=?1)",
            [&self.conversation_profile],
            |r| r.get(0),
        )?)
    }

    /// Only the owner of an accepted scan may call this. Re-check the
    /// storage generation and cancellation inside the write transaction.
    pub fn record_source_check(
        &mut self,
        expected: Version,
        checked: i64,
        current: impl Fn() -> bool,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)? != expected {
            return Err(Error::Conflict);
        }
        tx.execute(
            "INSERT INTO source_checks VALUES(?1,?2,?3)
             ON CONFLICT(profile) DO UPDATE SET epoch=excluded.epoch, checked_ms=excluded.checked_ms
             WHERE epoch<>excluded.epoch OR checked_ms<>excluded.checked_ms",
            params![self.conversation_profile, expected.epoch, checked],
        )?;
        if !current() {
            return Err(Error::Cancelled);
        }
        tx.commit()?;
        Ok(())
    }
}
