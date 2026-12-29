//! A confirmed clear survives process termination, including the interval
//! before the serial history writer gets a turn. The receipt identifies a
//! single store and the epoch at confirmation, never a user or a log path.
use coderim_contracts::{self as contract, Profile};
use coderim_ingest::Source;
use coderim_migration::{self as migration, Error, Result};
use coderim_runtime::history;
use coderim_storage::{DirectoryLock, Store};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Clear {
    format: u8,
    source: Source,
    store: [u8; 16],
    epoch: i64,
    through_ms: i64,
}

fn marker(root: &Path, source: Source) -> PathBuf {
    root.join(format!(".clear-{}.json", source.as_str()))
}

fn database(root: &Path, source: Source) -> Result<PathBuf> {
    let records = root.join(migration::ACTIVE);
    if !fs::symlink_metadata(&records)?.is_dir() {
        return Err(Error::Invalid);
    }
    Ok(records.join(migration::filename(source)))
}

pub fn pending(root: &Path, source: Source) -> Result<bool> {
    match fs::symlink_metadata(marker(root, source)) {
        Ok(m) if m.is_file() => Ok(true),
        Ok(_) => Err(Error::Invalid),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn load(root: &Path, source: Source) -> Result<Clear> {
    let bytes = contract::read_bounded(&marker(root, source), 1024).map_err(|_| Error::Invalid)?;
    let item: Clear = serde_json::from_slice(&bytes)?;
    if item.format != 1
        || item.source != source
        || item.epoch < 0
        || Timestamp::from_millisecond(item.through_ms).is_err()
    {
        return Err(Error::Invalid);
    }
    Ok(item)
}

impl Clear {
    #[cfg(any(target_os = "macos", windows, test))]
    pub fn stage(lock: &DirectoryLock, source: Source, retry: bool) -> Result<Self> {
        let root = lock.root();
        if retry {
            let item = load(root, source)?;
            let db = Store::read_only(&database(root, source)?, source)?;
            item.committed(&db)?;
            return Ok(item);
        }
        history::private_directory(&root.join(migration::ACTIVE)).map_err(|_| Error::Invalid)?;
        let path = database(root, source)?;
        // WAL permits reading the instance and epoch during a long scan.
        // Only a brand new or older store needs initialization here.
        let db = if path.try_exists()? {
            let db = Store::read_only(&path, source)?;
            if db.instance_id()?.is_some() {
                db
            } else {
                drop(db);
                Store::open(&path, source)?
            }
        } else {
            Store::open(&path, source)?
        };
        let item = Self {
            format: 1,
            source,
            store: db.instance_id()?.ok_or(Error::Invalid)?,
            epoch: db.version()?.epoch,
            through_ms: Timestamp::now().as_millisecond(),
        };
        if !contract::write_once(&marker(root, source), &serde_json::to_vec(&item)?)
            .map_err(|_| Error::Invalid)?
        {
            return Err(Error::Changed);
        }
        Ok(item)
    }

    fn committed(&self, db: &Store) -> Result<bool> {
        if db.instance_id()? != Some(self.store) {
            return Err(Error::Changed);
        }
        let version = db.version()?;
        if version.epoch == self.epoch {
            return Ok(false);
        }
        if self.epoch.checked_add(1) == Some(version.epoch)
            && version.cutoff_ms.is_some_and(|at| at >= self.through_ms)
        {
            return Ok(true);
        }
        Err(Error::Changed)
    }

    /// A retry after the SQLite commit must not delete any newer events.
    /// Never clear a replaced file or prune backups based on a stale receipt.
    pub fn finish(self, lock: &DirectoryLock, publish: impl FnOnce() -> bool) -> Result<()> {
        let root = lock.root();
        if load(root, self.source)? != self {
            return Err(Error::Changed);
        }
        #[cfg(unix)]
        fs::File::open(root)?.sync_all()?;
        let path = database(root, self.source)?;
        let original = Store::read_only(&path, self.source)?;
        self.committed(&original)?;
        drop(original);
        // A CLI or widget only reads the public snapshot. Never retire
        // history while the last complete publication still advertises it.
        if !publish() {
            return Err(Error::PendingClear);
        }
        let mut db = Store::open(&path, self.source)?;
        if !self.committed(&db)? {
            migration::exchange::clear_kept(lock, self.source, self.through_ms)?;
            migration::prune(lock, self.through_ms.div_euclid(1000), true)?;
            db.clear(self.through_ms)?;
        }
        if load(root, self.source)? != self {
            return Err(Error::Changed);
        }
        fs::remove_file(marker(root, self.source))?;
        // If the directory entry reappears after a power failure, the
        // committed epoch allows safe cleanup without deleting twice.
        #[cfg(unix)]
        let _ = fs::File::open(root).and_then(|dir| dir.sync_all());
        Ok(())
    }
}

pub fn resume(lock: &DirectoryLock, snapshot: &Path, profile: Profile) -> Result<()> {
    for source in [Source::Codex, Source::Claude] {
        if !pending(lock.root(), source)? {
            continue;
        }
        let item = load(lock.root(), source)?;
        // Keep unrelated services and remote limits. A corrupt projection
        // can be regenerated after startup from the remaining stores.
        let mut rows = contract::read_snapshot(snapshot, profile)
            .map(|s| s.providers)
            .unwrap_or_default();
        for row in rows.iter_mut().filter(|row| row.id == source.as_str()) {
            row.local_usage = None;
            row.history = None;
        }
        item.finish(lock, || {
            history::publish(snapshot, profile, rows, Timestamp::now()).is_ok()
        })?;
    }
    Ok(())
}
