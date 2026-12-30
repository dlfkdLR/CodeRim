//! A single writer commits a batch and its progress in the same transaction.
//! Independent services have independent databases and deletion epochs.
#![forbid(unsafe_code)]

#[cfg(test)]
mod accounting_tests;
mod collect;
pub mod conversation;
mod deletions;
mod query;
mod rebuild;
mod search;
mod source_checks;
mod write;
pub use collect::{
    Collector, Progress, Scan, discover, discover_available, discover_while, has_session_log,
    open as open_input, probe_session_log,
};
pub use query::{
    Analysis, Dimension, Group, PartialCause, Query, SessionLabels, SessionTotal, Statistics,
};
pub use search::DisplaySearch;
pub use write::{Cursor, Session, Writer};

use coderim_domain::Usage;
use coderim_domain::periods::{Bounds, Summary};
use coderim_ingest::{Platform, Source};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use std::{io, path::Path, time::Duration};

pub const SCHEMA: i64 = 3;
const APP_ID: i64 = 1129467213;
#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("storage: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("file operation: {0}")]
    Io(#[from] io::Error),
    #[error("invalid checkpoint: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unexpected database type or version")]
    Incompatible,
    #[error(
        "history uses a different or ambiguous operating-system identity format; read-only access only"
    )]
    PlatformMismatch,
    #[error("input changed during the read")]
    SourceChanged,
    #[error("a newer import or deletion has already committed")]
    Conflict,
    #[error("cancelled")]
    Cancelled,
    #[error("invalid accounting data")]
    Invalid,
    #[error("expected a regular file or directory without symbolic links")]
    UnsafePath,
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Version {
    pub epoch: i64,
    pub revision: i64,
    pub cutoff_ms: Option<i64>,
}

fn version(db: &Connection) -> Result<Version> {
    Ok(db
        .prepare_cached("SELECT epoch,revision,cutoff_ms FROM metadata WHERE singleton=1")?
        .query_row([], |row| {
            Ok(Version {
                epoch: row.get(0)?,
                revision: row.get(1)?,
                cutoff_ms: row.get(2)?,
            })
        })?)
}

#[derive(Clone)]
struct Cached {
    bounds: Bounds,
    version: Version,
    summary: Summary,
}

#[derive(Default)]
struct HistoryQuality {
    unreadable: bool,
    legacy_undated: bool,
    through: Option<i64>,
    backfill: bool,
}

impl HistoryQuality {
    fn undated(&self) -> bool {
        self.unreadable || self.legacy_undated
    }

    // The same boundaries apply to each chart bucket and its drill-down.
    // Summary periods retain their separate legacy backfill policy.
    fn interval_cause(&self, start: i64, cutoff: Option<i64>) -> Option<PartialCause> {
        if self.unreadable {
            Some(PartialCause::Unreadable)
        } else if cutoff.is_some_and(|t| start <= t) {
            Some(PartialCause::HistoryCleared)
        } else if self.legacy_undated || self.backfill || self.through.is_some_and(|t| start <= t) {
            Some(PartialCause::Legacy)
        } else {
            None
        }
    }
}

pub struct Store {
    conversation_profile: String,
    cached: std::cell::RefCell<Option<Cached>>,
    checked_platform: std::cell::Cell<Option<Platform>>,
    legacy_v1: bool,
    db: Connection,
    provider: Source,
}

impl Store {
    pub fn open(path: &Path, provider: Source) -> Result<Self> {
        Self::connect(path, provider, false)
    }
    pub fn read_only(path: &Path, provider: Source) -> Result<Self> {
        Self::connect(path, provider, true)
    }
    fn connect(path: &Path, provider: Source, read_only: bool) -> Result<Self> {
        let flags = if read_only {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
        };
        // Resolve the trusted container (on macOS /var is /private/var),
        // while leaving the database entry itself subject to NOFOLLOW.
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let path = parent
            .canonicalize()?
            .join(path.file_name().ok_or(Error::UnsafePath)?);
        let mut db = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch(
            "PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA cache_size=-12288;",
        )?;
        let app_id: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        let v: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if !read_only && v == 0 && app_id == 0 {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |r| {
                r.get::<_, bool>(0)
            })? {
                return Err(Error::Incompatible);
            }
            tx.execute_batch(include_str!("schema.sql"))?;
            tx.execute(
                "INSERT INTO metadata(singleton,provider) VALUES(1,?1)",
                [provider.as_str()],
            )?;
            tx.commit()?;
        } else if app_id != APP_ID || !(1..=SCHEMA).contains(&v) {
            return Err(Error::Incompatible);
        }
        let stored: String =
            db.query_row("SELECT provider FROM metadata WHERE singleton=1", [], |r| {
                r.get(0)
            })?;
        if stored != provider.as_str() {
            return Err(Error::Incompatible);
        }
        if !read_only {
            db.execute_batch(
                "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA secure_delete=ON;",
            )?;
            if v < SCHEMA {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                // Another process can have completed an upgrade before this
                // connection acquired the writer lock.
                let previous =
                    tx.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
                if !(1..=SCHEMA).contains(&previous) {
                    return Err(Error::Incompatible);
                }
                if previous == 1 {
                    tx.execute_batch(include_str!("history_v2.sql"))?;
                }
                if previous <= 2 {
                    tx.execute_batch(include_str!("origins.sql"))?;
                    tx.execute_batch(include_str!("history_v3.sql"))?;
                    if provider == Source::Codex {
                        tx.execute_batch(include_str!("continuations.sql"))?;
                        tx.execute_batch(
                            "INSERT OR IGNORE INTO codex_missing_last
                            SELECT event_id FROM codex_gaps
                            WHERE json_extract(projection,'$.last') IS NULL;",
                        )?;
                    }
                }
                tx.commit()?;
            }
            if provider == Source::Codex {
                db.execute_batch(include_str!("continuations.sql"))?;
            }
            conversation::initialize(&mut db)?;
            // A local deletion receipt must not be replayed on another store
            // at the same path, even for two never-migrated databases.
            if !db.table_exists(None, "store_identity")? {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                tx.execute_batch(
                    "CREATE TABLE IF NOT EXISTS store_identity (
                        singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                        token BLOB NOT NULL CHECK(length(token)=16)
                    ) STRICT;
                    INSERT OR IGNORE INTO store_identity VALUES(1,randomblob(16));",
                )?;
                tx.commit()?;
            }
        }
        db.set_prepared_statement_cache_capacity(40);
        Ok(Self {
            db,
            provider,
            conversation_profile: String::new(),
            legacy_v1: read_only && v == 1,
            checked_platform: Default::default(),
            cached: Default::default(),
        })
    }
    pub fn provider(&self) -> Source {
        self.provider
    }
    pub fn version(&self) -> Result<Version> {
        version(&self.db)
    }

    /// Project several views of one committed WAL snapshot. Nested queries
    /// share the caller's transaction, while another connection can keep
    /// collecting. The closure only receives a shared reference to the store.
    pub fn read_consistently<T, E: From<Error>>(
        &self,
        read: impl FnOnce(&Self) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        if !self.db.is_autocommit() {
            return read(self);
        }
        let tx = self.db.unchecked_transaction().map_err(Error::from)?;
        let result = read(self)?;
        tx.commit().map_err(Error::from)?;
        Ok(result)
    }
    /// Progress commits still advance Version::revision for optimistic
    /// concurrency. Only semantic changes must prevent a safe deactivation.
    pub fn history_revision(&self) -> Result<i64> {
        if self.legacy_v1 {
            return Ok(self.version()?.revision);
        }
        Ok(self
            .db
            .query_row("SELECT history_revision FROM metadata", [], |row| {
                row.get(0)
            })?)
    }
    /// Opaque per-conversion marker. No user data or history totals are
    /// needed in a rollback receipt to recognize a replaced database.
    pub fn activation_id(&self) -> Result<Option<String>> {
        if self.legacy_v1 {
            return Ok(None);
        }
        Ok(self
            .db
            .query_row("SELECT activation_id FROM metadata", [], |row| row.get(0))?)
    }
    /// Opaque local identifier, independent of accounts and migration receipts.
    /// A read-only open of an older file never creates the marker.
    pub fn instance_id(&self) -> Result<Option<[u8; 16]>> {
        if !self.db.table_exists(None, "store_identity")? {
            return Ok(None);
        }
        Ok(Some(self.db.query_row(
            "SELECT token FROM store_identity WHERE singleton=1",
            [],
            |r| r.get(0),
        )?))
    }
    pub fn cutoff_sub_ms_ns(&self) -> Result<u32> {
        if self.legacy_v1 {
            return Ok(999_999);
        }
        Ok(self
            .db
            .query_row("SELECT cutoff_sub_ms_ns FROM metadata", [], |row| {
                row.get(0)
            })?)
    }
    /// An identity format never changes once bound. Cache only a positive
    /// match. An unbound store is checked again under the first batch's lock.
    pub fn check_platform(&self, platform: Platform) -> Result<()> {
        if self.legacy_v1 {
            return Err(Error::PlatformMismatch);
        }
        if self.checked_platform.get() == Some(platform) {
            return Ok(());
        }
        let stored: Option<String> = self
            .db
            .prepare_cached("SELECT identity_platform FROM metadata")?
            .query_row([], |row| row.get(0))?;
        if let Some(name) = stored {
            if name != platform.name() {
                return Err(Error::PlatformMismatch);
            }
            self.checked_platform.set(Some(platform));
        }
        Ok(())
    }

    fn history_quality(&self) -> Result<HistoryQuality> {
        if self.legacy_v1 {
            return Ok(HistoryQuality::default());
        }
        let unreadable = self.inventory()?.is_some_and(|(_, failed)| failed > 0);
        Ok(self
            .db
            .prepare_cached(
                "SELECT legacy_undated,legacy_through,
            EXISTS(SELECT 1 FROM legacy_sources WHERE backfill=1) FROM metadata",
            )?
            .query_row([], |row| {
                Ok(HistoryQuality {
                    unreadable,
                    legacy_undated: row.get(0)?,
                    through: row.get(1)?,
                    backfill: row.get(2)?,
                })
            })?)
    }

    fn fraction(&self) -> &'static str {
        if self.legacy_v1 { "0" } else { "sub_ms_ns" }
    }
    /// Immediately after a migration, macOS contributes per-session counts,
    /// Windows contributes distinct attachment rows.
    pub fn import_counts(&self) -> Result<(i64, u64, u64)> {
        Ok(self.db.query_row("SELECT
            coalesce((SELECT sum(legacy_image_count) FROM sessions),0)+coalesce((SELECT sum(count) FROM images),0),
            (SELECT count(*) FROM excluded),(SELECT count(*) FROM checkpoints)",[],
            |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?)
    }
    pub fn event_count(&self) -> Result<u64> {
        Ok(self
            .db
            .query_row("SELECT count(*) FROM events", [], |r| r.get(0))?)
    }
    pub fn integrity_check(&self) -> Result<()> {
        let result: String = self
            .db
            .query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if result == "ok" {
            Ok(())
        } else {
            Err(Error::Invalid)
        }
    }
    pub fn summary(&self, bounds: Bounds) -> Result<Summary> {
        self.read_consistently(|view| view.summary_at(bounds))
    }

    fn summary_at(&self, bounds: Bounds) -> Result<Summary> {
        let tx = &self.db;
        let version = version(tx)?;
        // Cache only committed, version-matched results. A clock tick in the
        // same local interval needs just the previously future-dated rows.
        let cached = self.cached.borrow().clone().filter(|c| {
            c.version == version
                && c.bounds.now_ms <= bounds.now_ms
                && Bounds {
                    now_ms: bounds.now_ms,
                    ..c.bounds
                } == bounds
        });
        let (mut result, from, minimum_ns) = match cached {
            Some(c) if c.bounds.now_ms == bounds.now_ms => return Ok(c.summary),
            Some(c) => (c.summary, c.bounds.now_ms, 1),
            None => (Summary::empty(bounds), i64::MIN, 0),
        };
        result.periods_as_of_ms = bounds.now_ms;
        {
            let fraction = self.fraction();
            let mut stmt = tx.prepare_cached(&format!(
                "SELECT at,input,cached,written,output FROM events WHERE at BETWEEN ?1 AND ?2
                  AND (at<>?1 OR {fraction}>=?3) AND (at<>?2 OR {fraction}=0)",
            ))?;
            let mut rows = stmt.query([from, bounds.now_ms, minimum_ns])?;
            while let Some(row) = rows.next()? {
                result.observe(
                    bounds,
                    row.get(0)?,
                    Usage {
                        input: row.get(1)?,
                        cached: row.get(2)?,
                        cache_write: row.get(3)?,
                        output: row.get(4)?,
                    },
                );
            }
        }
        let last: Option<i64> = tx.query_row(
            &format!(
                "SELECT max(at) FROM evidence WHERE at<=?1 AND (at<>?1 OR {}=0)",
                self.fraction()
            ),
            [bounds.now_ms],
            |r| r.get(0),
        )?;
        if let Some(at) = last {
            result.repair(bounds, at)
        }
        let quality = self.history_quality()?;
        result.legacy_quality(bounds, quality.undated(), quality.through, quality.backfill);
        // With no events we must still mark the history incomplete. An
        // unreadable input is not evidence of a measured zero.
        result.has_evidence |= quality.undated();
        *self.cached.borrow_mut() = Some(Cached {
            version,
            bounds,
            summary: result.clone(),
        });
        Ok(result)
    }

    /// Preserve only tombstones and a monotonic cutoff. These also suppress
    /// copied responses whose final streaming block arrives after deletion.
    pub fn clear(&mut self, through_ms: i64) -> Result<Version> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.table_exists(None, "source_checks")? {
            tx.execute("DELETE FROM source_checks", [])?;
        }
        if self.provider == Source::Codex {
            write::remember_cutoff(&tx, through_ms)?;
        }
        tx.execute_batch(
            "
            INSERT OR IGNORE INTO excluded SELECT id FROM events;
            INSERT OR IGNORE INTO excluded SELECT id FROM images;
            INSERT OR IGNORE INTO excluded SELECT owner FROM conversation_owners;
            DELETE FROM events;
            DELETE FROM images;
            DELETE FROM sessions;
            DELETE FROM evidence;
            DELETE FROM checkpoints;
            DELETE FROM legacy_counters;
            DELETE FROM legacy_sources;
            DELETE FROM native_sources;
            INSERT OR IGNORE INTO conversation_excluded SELECT event FROM conversation_events;
            INSERT OR IGNORE INTO conversation_excluded SELECT event FROM conversation_turns;
            DELETE FROM conversation_sources;
        ",
        )?;
        tx.execute(
            "UPDATE metadata SET epoch=epoch+1, revision=revision+1,
            history_revision=revision+1,
            legacy_undated=0, legacy_through=NULL,
            cutoff_sub_ms_ns=CASE WHEN cutoff_ms>?1 THEN cutoff_sub_ms_ns ELSE 999999 END,
            cutoff_ms=max(coalesce(cutoff_ms,?1),?1)",
            params![through_ms],
        )?;
        let result = version(&tx)?;
        tx.commit()?;
        self.cached.get_mut().take();
        Ok(result)
    }

    /// Reparse available sources, keeping history whose input is no longer
    /// present. Sources are idempotent by semantic event key, never file name.
    pub fn invalidate_checkpoints(&mut self) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if self.provider == Source::Codex {
            write::retire_checkpoints(&tx, None)?;
            // Tier is a cursor value. A replay must read the first setting
            // before assigning a speed to an earlier turn.
            tx.execute("DELETE FROM conversation_tiers", [])?;
        }
        tx.execute_batch("DELETE FROM checkpoints; UPDATE metadata SET revision=revision+1;")?;
        tx.commit()?;
        Ok(())
    }
}

/// Exclusive ownership shared by live collectors, migrations and rollback.
/// Explicit unlock matters when another thread is launching a child: closing
/// the parent's descriptor alone can leave a short-lived duplicate until exec.
pub struct DirectoryLock {
    file: std::fs::File,
    root: std::path::PathBuf,
}

impl DirectoryLock {
    pub fn acquire(root: &Path) -> io::Result<Self> {
        if !std::fs::symlink_metadata(root)?.is_dir() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let root = root.canonicalize()?;
        let path = root.join(".history.lock");
        if path.is_symlink() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let file = std::fs::File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        file.try_lock().map_err(io::Error::from)?;
        Ok(Self { file, root })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
}
impl Drop for DirectoryLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}
