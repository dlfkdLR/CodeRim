//! An inactive migration has a private, same-volume directory. Only files
//! recorded at the move may be removed. User additions and links survive.
use super::{ACTIVE, DirectoryLock, Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

const MARKER: &str = ".coderim-reversion-v1.json";
const PREVIOUS: &str = "previous-settings.json";
const KEEP_SECONDS: i64 = 7 * 86_400;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Recovery {
    pub id: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub bytes: u64,
    pub pending: bool,
    #[serde(skip)]
    files: BTreeMap<String, [u8; 32]>,
}

#[derive(Serialize, Deserialize)]
struct Owner {
    entry: Recovery,
    files: BTreeMap<String, [u8; 32]>,
}

fn database_file(name: &str) -> bool {
    let base = name
        .strip_suffix("-wal")
        .or_else(|| name.strip_suffix("-shm"))
        .or_else(|| name.strip_suffix("-journal"))
        .unwrap_or(name);
    matches!(base, "codex.sqlite" | "claude.sqlite")
}

pub(super) fn allowed(name: &str) -> bool {
    database_file(name)
        || matches!(
            name,
            "codex.project-key"
                | "claude.project-key"
                | "migration.json"
                | "pending-settings.json"
                | "previous-settings.json"
        )
}

pub(super) fn digest(path: &Path) -> Result<[u8; 32]> {
    Ok(digest_open(path)?.0)
}

pub(super) fn digest_open(path: &Path) -> Result<([u8; 32], fs::File)> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(Error::Invalid);
    }
    let mut f = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut block = vec![0; 128 * 1024];
    loop {
        let n = f.read(&mut block)?;
        if n == 0 {
            break;
        }
        hash.update(&block[..n]);
    }
    Ok((hash.finalize().into(), f))
}

pub(super) fn sync(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

impl Recovery {
    fn save(&self, dir: &Path) -> Result<()> {
        let data = serde_json::to_vec(&Owner {
            entry: self.clone(),
            files: self.files.clone(),
        })?;
        coderim_contracts::write_atomic(&dir.join(MARKER), &data).map_err(|_| Error::Invalid)?;
        sync(dir)
    }

    fn load(dir: &Path) -> Result<Option<Self>> {
        let path = dir.join(MARKER);
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            return Ok(None);
        }
        let data = coderim_contracts::read_bounded(&path, 64 * 1024).map_err(|_| Error::Invalid)?;
        let Owner { mut entry, files } = serde_json::from_slice(&data)?;
        if dir.file_name() != Some(std::ffi::OsStr::new(&entry.id))
            || !entry.id.starts_with(".reverted-")
            || entry.created_at.checked_add(KEEP_SECONDS) != Some(entry.expires_at)
            || !files.contains_key("migration.json")
            || !files.keys().all(|v| allowed(v))
        {
            return Err(Error::Invalid);
        }
        entry.files = files;
        Ok(Some(entry))
    }

    fn owned(&self, lock: &DirectoryLock) -> Result<PathBuf> {
        let dir = lock.root().join(&self.id);
        if dir.parent() != Some(lock.root())
            || !fs::symlink_metadata(&dir)?.is_dir()
            || Self::load(&dir)?.as_ref() != Some(self)
            || !fs::symlink_metadata(dir.join(ACTIVE))?.is_dir()
        {
            return Err(Error::Changed);
        }
        // A later WAL or rollback journal can supersede an unchanged main
        // file. Never expose or prune just the older part of this database.
        // Unrelated files still belong to the user and are left alone.
        for file in fs::read_dir(dir.join(ACTIVE))? {
            let name = file?.file_name();
            if let Some(name) = name.to_str()
                && database_file(name)
                && !self.files.contains_key(name)
            {
                return Err(Error::Changed);
            }
        }
        Ok(dir)
    }

    /// An interrupted rollback is the only inactive history an offline
    /// command may inspect. A later deletion must never reveal old copies.
    fn interrupted(&self, lock: &DirectoryLock) -> Result<PathBuf> {
        let active = lock.root().join(ACTIVE);
        if !self.pending || active.try_exists()? || active.is_symlink() {
            return Err(Error::Changed);
        }
        let dir = self.owned(lock)?;
        for (name, expected) in &self.files {
            if name != PREVIOUS && digest(&dir.join(ACTIVE).join(name))? != *expected {
                return Err(Error::Changed);
            }
        }
        Ok(dir)
    }

    /// Never let SQLite recreate shared memory, or a WAL, in the retained
    /// directory. Rebuild the index from the copied DB and WAL in private.
    pub fn pending_copy(&self, lock: &DirectoryLock) -> Result<tempfile::TempDir> {
        // An unfinished move still needs explicit acknowledgement after
        // expiry. It does not grant indefinite offline access to the data.
        if self.expires_at <= jiff::Timestamp::now().as_second() {
            return Err(Error::Changed);
        }
        let dir = self.interrupted(lock)?;
        let copy = tempfile::Builder::new()
            .prefix(".history-preview-")
            .tempdir_in(lock.root())?;
        super::backup::mark(copy.path())?;
        let data = copy.path().join(ACTIVE);
        fs::create_dir(&data)?;
        for (name, expected) in &self.files {
            if !(name.ends_with(".sqlite")
                || name.ends_with(".sqlite-wal")
                || name.ends_with(".sqlite-journal"))
            {
                continue;
            }
            let dest = data.join(name);
            fs::copy(dir.join(ACTIVE).join(name), &dest)?;
            if digest(&dest)? != *expected {
                return Err(Error::Changed);
            }
        }
        Ok(copy)
    }

    /// Only the operator with the exact pending id may bypass an unreadable
    /// settings delta. A modified sidecar becomes user-owned and must survive
    /// cleanup. No data files are restored into the active directory.
    pub fn finish_preserving_settings(
        &mut self,
        lock: &DirectoryLock,
        before: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let dir = self.interrupted(lock)?;
        let mut next = self.clone();
        if next.files.get(PREVIOUS).is_some_and(|expected| {
            digest(&dir.join(ACTIVE).join(PREVIOUS)).ok().as_ref() != Some(expected)
        }) {
            next.files.remove(PREVIOUS);
            next.bytes = 0;
            for name in next.files.keys() {
                next.bytes = next
                    .bytes
                    .checked_add(fs::symlink_metadata(dir.join(ACTIVE).join(name))?.len())
                    .ok_or(Error::Invalid)?;
            }
        }
        before()?;
        self.interrupted(lock)?;
        next.pending = false;
        next.save(&dir)?;
        *self = next;
        Ok(())
    }

    /// Caller clears the old public snapshot and closes the monitors before
    /// acknowledging. Replaying these steps after a crash is intentional.
    pub fn complete(&mut self, lock: &DirectoryLock) -> Result<()> {
        let (dir, _) = self.verified_pending(lock)?;
        let mut next = self.clone();
        next.pending = false;
        next.save(&dir)?;
        *self = next;
        Ok(())
    }

    /// Location of a verified settings delta in the inactive folder.
    pub fn previous_settings(&self, lock: &DirectoryLock) -> Result<Option<PathBuf>> {
        self.verified_pending(lock).map(|(_, settings)| settings)
    }

    // Validate the pending move before touching the public snapshot, then
    // once more before acknowledging it. The explicit operator-confirmed
    // path above is the only one allowed to bypass a damaged settings delta.
    fn verified_pending(&self, lock: &DirectoryLock) -> Result<(PathBuf, Option<PathBuf>)> {
        let dir = self.interrupted(lock)?;
        let name = PREVIOUS;
        let Some(expected) = self.files.get(name) else {
            return Ok((dir, None));
        };
        let path = dir.join(ACTIVE).join(name);
        if digest(&path)? != *expected {
            return Err(Error::Changed);
        }
        Ok((dir, Some(path)))
    }

    pub fn discard(&self, lock: &DirectoryLock) -> Result<()> {
        let dir = self.owned(lock)?;
        if self.pending {
            return Err(Error::Busy);
        }
        let data = dir.join(ACTIVE);
        let mut matches = Vec::new();
        // Validate every recorded file before removing any. Missing files are
        // allowed after an interrupted discard, replacements are never removed.
        for (name, hash) in &self.files {
            let path = data.join(name);
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Ok(m) if m.is_file() && digest(&path)? == *hash => matches.push(path),
                _ => return Err(Error::Changed),
            }
        }
        for path in matches {
            fs::remove_file(path)?;
        }
        fs::remove_file(dir.join(MARKER))?;
        for path in [&data, &dir] {
            if fs::read_dir(path)?.next().is_none() {
                fs::remove_dir(path)?;
            }
        }
        sync(lock.root())
    }
}

/// Inspection may run while the writer is still preparing a revert. Never
/// retire a marker here. Only the serialized maintenance pass may do that.
pub fn recoveries(lock: &DirectoryLock) -> Result<Vec<Recovery>> {
    scan(lock, false)
}

fn scan(lock: &DirectoryLock, remove_abandoned: bool) -> Result<Vec<Recovery>> {
    let mut items = Vec::new();
    for entry in fs::read_dir(lock.root())? {
        let entry = entry?;
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(".reverted-")
            || !entry.file_type()?.is_dir()
        {
            continue;
        }
        let dir = entry.path();
        if let Some(item) = Recovery::load(&dir)? {
            if fs::symlink_metadata(dir.join(ACTIVE)).is_ok_and(|m| m.is_dir()) {
                items.push(item);
            } else if !dir.join(ACTIVE).try_exists()? && !dir.join(ACTIVE).is_symlink() {
                if !remove_abandoned {
                    continue;
                }
                // The app stopped between creating its marker and moving the data.
                fs::remove_file(dir.join(MARKER))?;
                if fs::read_dir(&dir)?.next().is_none() {
                    fs::remove_dir(dir)?;
                }
            } else {
                return Err(Error::Changed);
            }
        }
    }
    items.sort_by_key(|i| i.created_at);
    Ok(items)
}

pub fn prune(lock: &DirectoryLock, now: i64, all: bool) -> Result<usize> {
    let mut removed = 0;
    for item in scan(lock, true)? {
        if !item.pending && (all || item.expires_at <= now) {
            item.discard(lock)?;
            removed += 1;
        }
    }
    Ok(removed)
}

pub(super) fn retire(
    lock: &DirectoryLock,
    pending: bool,
    before: impl FnOnce() -> Result<()>,
) -> Result<PathBuf> {
    let root = lock.root();
    let active = root.join(ACTIVE);
    if !fs::symlink_metadata(&active)?.is_dir() || recoveries(lock)?.iter().any(|r| r.pending) {
        return Err(Error::Busy);
    }
    let dir = tempfile::Builder::new()
        .prefix(".reverted-")
        .tempdir_in(root)?;
    let created_at = jiff::Timestamp::now().as_second();
    let mut item = Recovery {
        id: dir
            .path()
            .file_name()
            .ok_or(Error::Invalid)?
            .to_string_lossy()
            .into_owned(),
        created_at,
        expires_at: created_at + KEEP_SECONDS,
        bytes: 0,
        pending,
        files: BTreeMap::new(),
    };
    for file in fs::read_dir(&active)? {
        let file = file?;
        let name = file.file_name().to_string_lossy().into_owned();
        if !file.file_type()?.is_file() || !allowed(&name) {
            return Err(Error::Invalid);
        }
        item.bytes = item
            .bytes
            .checked_add(file.metadata()?.len())
            .ok_or(Error::Invalid)?;
        item.files.insert(name, digest(&file.path())?);
    }
    item.save(dir.path())?;
    before()?;
    // The owner marker may not describe any changed or added file.
    if fs::read_dir(&active)?.count() != item.files.len() {
        return Err(Error::Changed);
    }
    for (name, expected) in &item.files {
        if digest(&active.join(name))? != *expected {
            return Err(Error::Changed);
        }
    }
    // No RAII cleanup is permitted once the folder owns the database.
    let retained = dir.keep();
    fs::rename(active, retained.join(ACTIVE))?;
    sync(&retained)?;
    sync(root)?;
    Ok(retained)
}
