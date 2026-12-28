//! An occupied preview is compared with a private candidate. Only a verified
//! switch archives the active directory. The journal survives both renames
//! until the caller confirms preferences and shared publication.
use super::{
    ACTIVE, Comparison, DirectoryLock, Error, Input, Preview, Report, Result, Source, Stage, Store,
    backup, filename, prepare_workspace, recovery::sync,
};
use coderim_domain::periods::Bounds;
use coderim_ingest::Platform;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

mod kept;
use kept::{Inventory, PREFIX};
pub use kept::{Kept, Selection, clear_kept, kept};

const JOURNAL: &str = ".history-switch-v1.json";
const STAGED: &str = ".history-preview-";
const SERVICES: [Source; 2] = [Source::Codex, Source::Claude];

fn check_name(name: &str, prefix: &str) -> Result<()> {
    if !name.strip_prefix(prefix).is_some_and(|s| {
        (6..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
    }) {
        return Err(Error::Invalid);
    }
    Ok(())
}
fn leaf(path: &Path, prefix: &str) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Error::Invalid)?;
    check_name(name, prefix)?;
    Ok(name.to_owned())
}
fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(Error::Invalid),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
    }
}
pub fn pending(lock: &DirectoryLock) -> Result<bool> {
    match fs::symlink_metadata(lock.root().join(JOURNAL)) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(Error::Invalid),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
    }
}
fn available(lock: &DirectoryLock) -> Result<()> {
    if pending(lock)? || super::recoveries(lock)?.iter().any(|entry| entry.pending) {
        return Err(Error::Busy);
    }
    for source in SERVICES {
        let marker = lock.root().join(format!(".clear-{}.json", source.as_str()));
        if marker.try_exists()? || marker.is_symlink() {
            return Err(Error::PendingClear);
        }
    }
    Ok(())
}

fn inspect(dir: &Path, bounds: Bounds) -> Result<Vec<Comparison>> {
    let mut comparisons = Vec::new();
    if !present(dir)? {
        return Ok(comparisons);
    }
    for source in SERVICES {
        let path = dir.join(filename(source));
        if path.try_exists()? {
            let db = Store::read_only(&path, source)?;
            comparisons.push(db.read_consistently(|db| Comparison::inspect(db, bounds))?);
        }
    }
    Ok(comparisons)
}

pub struct Review {
    preview: Preview,
    current: Option<Inventory>,
    staged: Inventory,
    pub active: Vec<Comparison>,
    pub restored: Option<Kept>,
    pub blocked: bool,
}

pub fn prepare(
    inputs: &[Input],
    lock: Arc<DirectoryLock>,
    bounds: Bounds,
    limit: u64,
    signal: impl FnMut(Stage) -> Result<()>,
) -> Result<Review> {
    available(&lock)?;
    let preview = prepare_workspace(inputs, lock, bounds, limit, signal)?;
    preview.write_receipt(&preview.workspace.path().join(ACTIVE))?;
    Review::new(preview, None, bounds)
}

fn copy_kept(
    lock: &DirectoryLock,
    item: &Kept,
    limit: u64,
    mut signal: impl FnMut(Stage) -> Result<()>,
) -> Result<tempfile::TempDir> {
    if fs2::available_space(lock.root())?.min(limit) < item.bytes().saturating_add(1024 * 1024) {
        return Err(Error::Space);
    }
    signal(Stage::Copy)?;
    let dir = item.verified(lock)?;
    let workspace = tempfile::Builder::new()
        .prefix(STAGED)
        .tempdir_in(lock.root())?;
    backup::mark(workspace.path())?;
    let staging = workspace.path().join(ACTIVE);
    fs::create_dir(&staging)?;
    let mut buffer = vec![0u8; 256 * 1024];
    for (name, (bytes, expected)) in &item.inventory.files {
        let mut handle = coderim_storage::open_input(&dir.join(name))?;
        let mut target = fs::File::create_new(staging.join(name))?;
        let mut hash = Sha256::new();
        let mut count = 0u64;
        loop {
            signal(Stage::Copy)?;
            let n = handle.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            count = count.checked_add(n as u64).ok_or(Error::Changed)?;
            if count > *bytes {
                return Err(Error::Changed);
            }
            hash.update(&buffer[..n]);
            target.write_all(&buffer[..n])?;
        }
        if count != *bytes || hash.finalize()[..] != *expected {
            return Err(Error::Changed);
        }
    }
    Ok(workspace)
}

/// During the interval between the two renames, recovery can inspect the
/// previous side on a private copy without advancing the switch journal.
pub fn pending_copy(lock: &DirectoryLock) -> Result<tempfile::TempDir> {
    let journal = load(lock)?;
    if present(&lock.root().join(ACTIVE))? {
        return Err(Error::Changed);
    }
    copy_kept(lock, &journal.previous, u64::MAX, |_| Ok(()))
}

pub fn restore(
    lock: Arc<DirectoryLock>,
    item: &Kept,
    bounds: Bounds,
    limit: u64,
    mut signal: impl FnMut(Stage) -> Result<()>,
) -> Result<Review> {
    available(&lock)?;
    let workspace = copy_kept(&lock, item, limit, &mut signal)?;
    let staging = workspace.path().join(ACTIVE);
    signal(Stage::Compare)?;
    let report = Report {
        format: 1,
        as_of_ms: bounds.now_ms,
        comparisons: inspect(&staging, bounds)?,
        reconnect_accounts: true,
        unsupported: Vec::new(),
    };
    let preview = Preview {
        workspace,
        sources: Vec::new(),
        root: lock.root().to_owned(),
        report,
        anchors: Vec::new(),
        _lock: lock,
    };
    Review::new(preview, Some(item.clone()), bounds)
}

impl Review {
    fn new(preview: Preview, restored: Option<Kept>, bounds: Bounds) -> Result<Self> {
        let active_dir = preview.root.join(ACTIVE);
        let current = present(&active_dir)?
            .then(|| Inventory::read(&active_dir))
            .transpose()?;
        let active = inspect(&active_dir, bounds)?;
        let staging = preview.workspace.path().join(ACTIVE);
        let mut blocked = false;
        for data in &active {
            let source = data.source;
            let original = Store::read_only(&active_dir.join(filename(source)), source)?;
            original.check_platform(Platform::Mac)?;
            if !original.has_deletions()? {
                continue;
            }
            let mut target = Store::open(&staging.join(filename(source)), source)?;
            match target.inherit_deletions(&original, Platform::Mac) {
                Ok(()) => (),
                Err(coderim_storage::Error::Conflict) => blocked = true,
                Err(e) => return Err(e.into()),
            }
        }
        for candidate in inspect(&staging, bounds)? {
            let source = candidate.source;
            Store::read_only(&staging.join(filename(source)), source)?
                .check_platform(Platform::Mac)?;
            if let Some(old) = preview
                .report
                .comparisons
                .iter()
                .find(|v| v.source == source)
                && (candidate.after != old.after || candidate.images != old.images)
            {
                return Err(Error::Mismatch);
            }
        }
        let staged = Inventory::read(&staging)?;
        Ok(Self {
            preview,
            current,
            staged,
            active,
            restored,
            blocked,
        })
    }

    pub fn report(&self) -> &Report {
        self.preview.report()
    }
    pub fn retained_bytes(&self) -> u64 {
        self.current.as_ref().map_or(0, Inventory::bytes)
    }
    pub fn confirmation(&self) -> Result<String> {
        let mut digest = Sha256::new();
        digest.update(self.preview.confirmation());
        digest.update(serde_json::to_vec(&(&self.current, &self.restored))?);
        Ok(format!("{:x}", digest.finalize()))
    }
    pub fn cancel(self) -> Result<()> {
        self.preview.cancel()
    }

    /// The destination owner has stopped new work and drained outstanding
    /// database readers before this call. The original remains guarded up to
    /// the durable decision to switch. No candidate data enters the archive.
    pub fn commit(
        self,
        selection: Selection,
        handoff: &[u8],
        check: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        if self.blocked {
            return Err(Error::Deletions);
        }
        let preview = self.preview;
        let lock = &preview._lock;
        available(lock)?;
        if !preview.report.unsupported.is_empty() || handoff.len() > 512 * 1024 {
            return Err(Error::Invalid);
        }
        selection.validate()?;
        let active = lock.root().join(ACTIVE);
        let staging = preview.workspace.path().join(ACTIVE);
        for guard in &preview.sources {
            guard.freeze()?;
        }
        if let Some(archive) = &self.restored {
            archive.verified(lock)?;
        }
        if present(&active)? != self.current.is_some() || Inventory::read(&staging)? != self.staged
        {
            return Err(Error::Changed);
        }
        for name in self.staged.files.keys() {
            // Windows requires write access to flush a file. Never create or
            // truncate a file after verifying the staged inventory.
            fs::File::options()
                .read(true)
                .write(cfg!(windows))
                .open(staging.join(name))?
                .sync_all()?;
        }
        sync(&staging)?;
        sync(preview.workspace.path())?;
        let destination = tempfile::Builder::new()
            .prefix(PREFIX)
            .tempdir_in(lock.root())?;
        let previous = Kept::create(
            destination.path(),
            selection,
            self.current.clone().unwrap_or_default(),
        )?;
        let journal = Journal {
            next: Next::Archive,
            previous,
            had_directory: self.current.is_some(),
            restored: self.restored,
            candidate: leaf(preview.workspace.path(), STAGED)?,
            staged: self.staged,
            handoff: serde_json::from_slice(handoff)?,
        };
        let _held = self
            .current
            .as_ref()
            .map(|v| v.reserve(&active))
            .transpose()?;
        check()?;
        if !coderim_contracts::write_once(
            &lock.root().join(JOURNAL),
            &serde_json::to_vec(&journal)?,
        )
        .map_err(|_| Error::Invalid)?
        {
            return Err(Error::Busy);
        }
        let _ = destination.keep();
        let _ = preview.workspace.keep();
        sync(lock.root())?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    #[serde(default)]
    next: Next,
    previous: Kept,
    had_directory: bool,
    restored: Option<Kept>,
    candidate: String,
    staged: Inventory,
    handoff: serde_json::Value,
}

// This is a durable progress report, not authorization to skip verification.
// A crash can always occur after a filesystem change but before advancing it.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "camelCase")]
enum Next {
    #[default]
    Archive,
    Install,
    ApplySettings,
    VerifyTotals,
    Publish,
    Cleanup,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Archived,
    Installed,
}

fn load(lock: &DirectoryLock) -> Result<Journal> {
    let data = coderim_contracts::read_bounded(&lock.root().join(JOURNAL), 1024 * 1024)
        .map_err(|_| Error::Invalid)?;
    let journal: Journal = serde_json::from_slice(&data)?;
    check_name(&journal.candidate, STAGED)?;
    check_name(&journal.previous.id, PREFIX)?;
    journal.staged.validate()?;
    if let Some(restored) = &journal.restored {
        check_name(&restored.id, PREFIX)?;
        if restored.id == journal.previous.id {
            return Err(Error::Invalid);
        }
    }
    Ok(journal)
}

/// Before any worker opens a database, infer each completed rename from
/// the two verified inventories. Never replace an unexpected destination.
pub fn resume(
    lock: &DirectoryLock,
    mut progress: impl FnMut(Step) -> Result<()>,
) -> Result<Journal> {
    let mut journal = load(lock)?;
    let root = lock.root();
    let old = journal.previous.owned(lock)?;
    let retained = old.join(ACTIVE);
    let incoming = root.join(&journal.candidate);
    let staged = incoming.join(ACTIVE);
    let active = root.join(ACTIVE);
    if !present(&incoming)? {
        return Err(Error::Changed);
    }
    if !present(&retained)? {
        if !present(&staged)?
            || Inventory::read(&staged)? != journal.staged
            || present(&active)? != journal.had_directory
        {
            return Err(Error::Changed);
        }
        if journal.had_directory {
            let _held = journal.previous.inventory.reserve(&active)?;
            // Windows refuses a directory rename while any child is open.
            // Close our own handles at the last possible point. DirectoryLock
            // stays held and the moved inventory is rechecked before install.
            #[cfg(windows)]
            drop(_held);
            fs::rename(&active, &retained)?;
        } else {
            fs::create_dir(&retained)?;
        }
        sync(&old)?;
        sync(root)?;
        progress(Step::Archived)?;
    }
    if Inventory::read(&retained)? != journal.previous.inventory {
        return Err(Error::Changed);
    }
    journal.advance(lock, Next::Install)?;
    if present(&staged)? {
        if present(&active)? || Inventory::read(&staged)? != journal.staged {
            return Err(Error::Changed);
        }
        fs::rename(&staged, &active)?;
        sync(&incoming)?;
        sync(root)?;
        progress(Step::Installed)?;
    }
    if Inventory::read(&active)? != journal.staged {
        return Err(Error::Changed);
    }
    journal.advance(lock, Next::ApplySettings)?;
    Ok(journal)
}

impl Journal {
    fn advance(&mut self, lock: &DirectoryLock, next: Next) -> Result<()> {
        if load(lock)? != *self {
            return Err(Error::Changed);
        }
        if self.next < next {
            self.next = next;
            coderim_contracts::write_atomic(&lock.root().join(JOURNAL), &serde_json::to_vec(self)?)
                .map_err(|_| Error::Invalid)?;
            sync(lock.root())?;
        }
        Ok(())
    }
    pub fn settings_applied(&mut self, lock: &DirectoryLock) -> Result<()> {
        self.advance(lock, Next::VerifyTotals)
    }
    pub fn totals_verified(&mut self, lock: &DirectoryLock) -> Result<()> {
        self.advance(lock, Next::Publish)
    }
    pub fn handoff(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&self.handoff)?)
    }

    /// Only acknowledge once settings, the reprojected totals and the new
    /// public snapshot have been written. Retrying that work is safe.
    pub fn complete(mut self, lock: &DirectoryLock) -> Result<()> {
        if Inventory::read(&lock.root().join(ACTIVE))? != self.staged {
            return Err(Error::Changed);
        }
        self.previous.verified(lock)?;
        self.advance(lock, Next::Cleanup)?;
        if let Some(item) = &self.restored {
            let dir = lock.root().join(&item.id);
            if present(&dir)? && fs::read_dir(&dir)?.next().is_some() {
                item.remove_verified(lock)?;
            }
        }
        fs::remove_file(lock.root().join(JOURNAL))?;
        sync(lock.root())?;
        backup::discard_incomplete(lock.root())
    }
}
