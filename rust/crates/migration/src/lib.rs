//! Convert copies of 2.1.41 histories into a private preview. Activation is
//! one same-volume directory rename, gated on a second source comparison.
#![forbid(unsafe_code)]
mod apple;
mod backup;
pub mod exchange;
mod recovery;
pub use recovery::{Recovery, prune, recoveries};
mod verify;
mod windows;
use backup::{Guard, acquire, copy};
use coderim_domain::{
    Usage,
    periods::{Bounds, Summary},
};
use coderim_ingest::Source;
use coderim_storage::DirectoryLock;
use coderim_storage::{Store, Writer};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

pub use verify::{Breakdown, Comparison};
pub const ACTIVE: &str = "records";

/// At startup, before any review or writer can run, discard incomplete
/// temporary copies bearing our ownership marker. Never touch the source.
pub fn discard_incomplete(lock: &DirectoryLock) -> Result<()> {
    if exchange::pending(lock)? {
        return Err(Error::Busy);
    }
    backup::discard_incomplete(lock.root())
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("file operation failed: {0}")]
    Io(#[from] io::Error),
    #[error("legacy SQLite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("conversion: {0}")]
    Store(#[from] coderim_storage::Error),
    #[error("manifest: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid or unsupported history data")]
    Invalid,
    #[error("unsupported legacy schema {0}")]
    Schema(i64),
    #[error("another writer is active")]
    Busy,
    #[error("insufficient space to keep a complete source copy and destination")]
    Space,
    #[error("cancelled before activation")]
    Cancelled,
    #[error("source changed since the preview, repeat the comparison")]
    Changed,
    #[error("destination already has a history")]
    Occupied,
    #[error("the converted history does not match the original")]
    Mismatch,
    #[error("the history switch was committed, reopen CodeRim Preview to resume: {0}")]
    SwitchCommitted(Box<Error>),
    #[error("the candidate cannot safely preserve prior deletions")]
    Deletions,
    #[error("the active history has changed, use read-only recovery")]
    RecoveryRequired,
    #[error(
        "History deletion pending. Check snapshot write access and reopen CodeRim Preview to finish."
    )]
    PendingClear,
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone)]
pub enum Input {
    Mac { source: Source, path: PathBuf },
    Windows(PathBuf),
}
impl Input {
    fn path(&self) -> &Path {
        match self {
            Self::Mac { path, .. } | Self::Windows(path) => path,
        }
    }
    pub fn from_directory(dir: &Path) -> Result<Vec<Self>> {
        let win = dir.join("usage.sqlite");
        let mut inputs = Vec::new();
        for (source, name) in [
            (Source::Codex, "CodexMeter.sqlite"),
            (Source::Claude, "Claude.sqlite"),
        ] {
            let path = dir.join(name);
            if path.try_exists()? {
                inputs.push(Self::Mac { source, path })
            }
        }
        if win.try_exists()? {
            if !inputs.is_empty() {
                return Err(Error::Invalid);
            }
            inputs.push(Self::Windows(win))
        }
        if inputs.is_empty() {
            return Err(Error::Invalid);
        }
        Ok(inputs)
    }
    fn sources(&self) -> Vec<Source> {
        match self {
            Self::Mac { source, .. } => vec![*source],
            Self::Windows(_) => vec![Source::Codex, Source::Claude],
        }
    }
    fn version(&self) -> i64 {
        match self {
            Self::Mac { .. } => 18,
            Self::Windows(_) => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Copy,
    Convert,
    Compare,
    Activate,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Report {
    pub format: u32,
    pub as_of_ms: i64,
    pub comparisons: Vec<Comparison>,
    /// No secrets are transferred by the database converter.
    pub reconnect_accounts: bool,
    pub unsupported: Vec<String>,
}

// No historical totals in the activation record: a later clear must not
// leave a readable copy of the data outside the database.
#[derive(Serialize, Deserialize)]
struct Receipt {
    format: u32,
    revisions: Vec<(Source, i64)>,
    #[serde(default)]
    anchors: Vec<(Source, i64, String)>,
}

pub struct Preview {
    workspace: TempDir,
    sources: Vec<Guard>,
    root: PathBuf,
    report: Report,
    anchors: Vec<(Source, i64, String)>,
    _lock: Arc<DirectoryLock>,
}

impl Preview {
    /// Re-checkable identity of the exact sources inspected by an earlier CLI
    /// preview. Time-zone changes cannot make an unrelated source eligible.
    pub fn confirmation(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        for guard in &self.sources {
            hash.update(guard.digest.as_bytes());
            if let Some(key) = &guard.project_digest {
                hash.update(key.as_bytes());
            }
        }
        for c in &self.report.comparisons {
            hash.update(c.source.as_str().as_bytes());
        }
        format!("{:x}", hash.finalize())
    }
    pub fn report(&self) -> &Report {
        &self.report
    }
    pub fn open(&self, source: Source) -> Result<Store> {
        Ok(Store::read_only(
            &self.workspace.path().join(ACTIVE).join(filename(source)),
            source,
        )?)
    }
    /// Hand off allowlisted preferences with the same directory rename.
    pub fn stage_settings(&self, bytes: &[u8]) -> Result<()> {
        let path = self
            .workspace
            .path()
            .join(ACTIVE)
            .join("pending-settings.json");
        if bytes.len() > 512 * 1024
            || !coderim_contracts::write_once(&path, bytes).map_err(|_| Error::Invalid)?
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    pub fn cancel(self) -> Result<()> {
        self.workspace.close()?;
        Ok(())
    }

    fn write_receipt(&self, dir: &Path) -> Result<()> {
        let report = serde_json::to_vec_pretty(&Receipt {
            format: 2,
            anchors: self.anchors.clone(),
            revisions: self
                .report
                .comparisons
                .iter()
                .map(|r| (r.source, r.revision))
                .collect(),
        })?;
        let manifest = dir.join("migration.json");
        {
            use std::io::Write;
            let mut record = fs::File::create_new(&manifest)?;
            record.write_all(&report)?;
            record.sync_all()?;
        }
        Ok(())
    }

    pub fn activate(self) -> Result<Report> {
        self.activate_with(|_| Ok(()))
    }
    pub fn activate_with(self, mut check: impl FnMut(Stage) -> Result<()>) -> Result<Report> {
        let active = self.root.join(ACTIVE);
        if active.try_exists()? {
            return Err(Error::Occupied);
        }
        let dir = self.workspace.path().join(ACTIVE);
        if !self.report.unsupported.is_empty() {
            return Err(Error::Invalid);
        }
        self.write_receipt(&dir)?;
        check(Stage::Activate)?;
        for guard in &self.sources {
            guard.freeze()?
        }
        for comparison in &self.report.comparisons {
            let store = self.open(comparison.source)?;
            store.integrity_check()?;
            if store.version()?.revision != comparison.revision
                || !matches_activation(&store, comparison.source, &self.anchors)?
            {
                return Err(Error::Mismatch);
            }
        }
        fs::rename(dir, active)?;
        #[cfg(unix)]
        fs::File::open(&self.root)?.sync_all()?;
        Ok(self.report)
    }
}

pub fn filename(source: Source) -> String {
    format!("{}.sqlite", source.as_str())
}

fn project_label(name: Option<String>) -> Option<String> {
    let name = name?;
    let leaf = name.rsplit(['/', '\\']).next()?.trim();
    (!leaf.is_empty() && leaf.len() <= 256 && !leaf.chars().any(char::is_control))
        .then(|| leaf.into())
}

pub fn prepare(inputs: &[Input], root: &Path, bounds: Bounds) -> Result<Preview> {
    prepare_with(inputs, root, bounds, u64::MAX, |_| Ok(()))
}

/// The optional byte budget lets a caller reserve space for an unrelated
/// operation. The actual free space on the destination volume still applies.
pub fn prepare_with(
    inputs: &[Input],
    root: &Path,
    bounds: Bounds,
    limit: u64,
    signal: impl FnMut(Stage) -> Result<()>,
) -> Result<Preview> {
    if inputs.is_empty() || inputs.len() > 2 || root.is_symlink() {
        return Err(Error::Invalid);
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(root)?;
    let root = root.canonicalize()?;
    prepare_locked(inputs, Arc::new(acquire(&root)?), bounds, limit, signal)
}
/// The app's single writer and the converter keep the same lock throughout
/// review and activation. No unlock/reacquire interval is necessary.
pub fn prepare_locked(
    inputs: &[Input],
    lock: Arc<DirectoryLock>,
    bounds: Bounds,
    limit: u64,
    signal: impl FnMut(Stage) -> Result<()>,
) -> Result<Preview> {
    if inputs.is_empty() || inputs.len() > 2 {
        return Err(Error::Invalid);
    }
    let root = lock.root().to_path_buf();
    discard_incomplete(&lock)?;
    if root.join(ACTIVE).try_exists()? {
        return Err(Error::Occupied);
    }
    prepare_workspace(inputs, lock, bounds, limit, signal)
}

// Always builds in a newly created, private, same-volume directory. The
// occupied destination check stays in both public single-history gates.
fn prepare_workspace(
    inputs: &[Input],
    lock: Arc<DirectoryLock>,
    bounds: Bounds,
    limit: u64,
    mut signal: impl FnMut(Stage) -> Result<()>,
) -> Result<Preview> {
    if inputs.is_empty() || inputs.len() > 2 {
        return Err(Error::Invalid);
    }
    let root = lock.root().to_owned();
    let mut budget = fs2::available_space(&root)?.min(limit);
    let workspace = tempfile::Builder::new()
        .prefix(".history-preview-")
        .tempdir_in(&root)?;
    backup::mark(workspace.path())?;
    let staging = workspace.path().join(ACTIVE);
    fs::create_dir(&staging)?;
    let mut report = Report {
        format: 1,
        as_of_ms: bounds.now_ms,
        comparisons: Vec::new(),
        reconnect_accounts: true,
        unsupported: Vec::new(),
    };
    let mut sources = Vec::new();
    let mut anchors = Vec::new();
    for (index, input) in inputs.iter().enumerate() {
        let path = input.path();
        let db_path = workspace.path().join(format!("copy{index}.sqlite"));
        let (mut guard, db) = copy(path, &db_path, input.version(), &mut budget, &mut signal)?;
        guard.preserve_projects(input, &staging)?;
        if matches!(input, Input::Windows(_)) {
            let mut stmt = db.prepare(
                "SELECT DISTINCT provider FROM events WHERE provider NOT IN ('codex','claude')",
            )?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for name in rows {
                let id = name?;
                if id.is_empty()
                    || id.len() > 80
                    || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                {
                    return Err(Error::Invalid);
                }
                report.unsupported.push(id);
            }
        }
        for source in input.sources() {
            signal(Stage::Convert)?;
            let dest = staging.join(filename(source));
            if dest.try_exists()? {
                return Err(Error::Invalid);
            }
            let mut store = Store::open(&dest, source)?;
            let initial = store.version()?;
            let mut transfer = verify::Transfer::new(store.begin(initial)?, source, bounds);
            match input {
                Input::Mac { .. } => apple::read(&db, &mut transfer, &guard.digest, &mut signal)?,
                Input::Windows(_) => windows::read(&db, &mut transfer, &guard.digest, &mut signal)?,
            }
            let mut comparison = transfer.finish(input.version())?;
            signal(Stage::Compare)?;
            comparison.verify(&store, bounds)?;
            anchors.push((
                source,
                store.version()?.epoch,
                store.activation_id()?.ok_or(Error::Mismatch)?,
            ));
            report.comparisons.push(comparison);
        }
        drop(db);
        fs::remove_file(db_path)?;
        sources.push(guard);
    }
    Ok(Preview {
        workspace,
        sources,
        root,
        report,
        anchors,
        _lock: lock,
    })
}

fn matches_activation(
    store: &Store,
    source: Source,
    anchors: &[(Source, i64, String)],
) -> Result<bool> {
    let epoch = store.version()?.epoch;
    let id = store.activation_id()?;
    Ok(anchors.iter().any(|(provider, saved_epoch, saved_id)| {
        *provider == source && *saved_epoch == epoch && id.as_ref() == Some(saved_id)
    }))
}

/// Revert activation only if neither epoch nor local history changed.
/// Retain an isolated copy until the user decides to discard it.
pub fn rollback(root: &Path) -> Result<PathBuf> {
    rollback_locked(&acquire(root)?)
}
pub fn rollback_locked(lock: &DirectoryLock) -> Result<PathBuf> {
    rollback_with(lock, false, || Ok(()))
}

pub fn rollback_with(
    lock: &DirectoryLock,
    pending: bool,
    before: impl FnOnce() -> Result<()>,
) -> Result<PathBuf> {
    let root = lock.root();
    if exchange::pending(lock)? || !exchange::kept(lock)?.is_empty() {
        return Err(Error::RecoveryRequired);
    }
    let active = root.join(ACTIVE);
    let file = active.join("migration.json");
    if active.is_symlink() || file.is_symlink() || fs::metadata(&file)?.len() > 128 * 1024 {
        return Err(Error::Invalid);
    }
    let report: Receipt = serde_json::from_slice(&fs::read(&file)?)?;
    if !matches!(report.format, 1 | 2)
        || report.revisions.is_empty()
        || (report.format == 2 && report.anchors.len() != report.revisions.len())
    {
        return Err(Error::Invalid);
    }
    for source in [Source::Codex, Source::Claude] {
        let path = active.join(filename(source));
        let Some((_, revision)) = report.revisions.iter().find(|c| c.0 == source) else {
            if path.try_exists()? {
                return Err(Error::RecoveryRequired);
            }
            continue;
        };
        let reader = Store::read_only(&path, source)?;
        // v1 receipts lack an activation marker. They keep the original
        // conservative check. Only a verified v2 activation may ignore
        // cursor-only commits; a second import can have the same revision.
        let unchanged = if report.format == 1 {
            reader.activation_id()?.is_none() && reader.version()?.revision == *revision
        } else {
            matches_activation(&reader, source, &report.anchors)?
                && reader.history_revision()? == *revision
        };
        if !unchanged {
            return Err(Error::RecoveryRequired);
        }
    }
    recovery::retire(lock, pending, before)
}
