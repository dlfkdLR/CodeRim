//! A retained history has no expiry. It is distinct from an automatically
//! pruned revert copy. Only the owner marker and recognized data files may
//! move, be cleared or be discarded.
use super::*;
use crate::recovery::{allowed, digest_open};
use coderim_domain::periods::WeekStart;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const PREFIX: &str = ".kept-history-";
const MARKER: &str = ".coderim-kept-v1.json";

#[derive(Clone, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub ordered: Vec<String>,
    pub muted: Vec<String>,
    pub week: WeekStart,
    pub limits_disabled: Vec<String>,
    pub collection_disabled: Vec<String>,
}

impl Selection {
    pub(super) fn validate(&self) -> Result<()> {
        for ids in [
            &self.ordered,
            &self.muted,
            &self.limits_disabled,
            &self.collection_disabled,
        ] {
            if ids
                .iter()
                .any(|id| coderim_contracts::provider(id).is_none())
                || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
            {
                return Err(Error::Invalid);
            }
        }
        if [&self.limits_disabled, &self.collection_disabled]
            .iter()
            .any(|ids| {
                ids.iter()
                    .any(|id| !matches!(id.as_str(), "codex" | "claude"))
            })
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[derive(Clone, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Inventory {
    pub(super) files: BTreeMap<String, (u64, [u8; 32])>,
}

// POSIX locks are process-wide. Closing a second descriptor for the
// checksums can release a live SQLite reservation, so keep it until the
// reservation has been released. Only a handful of names are permitted.
pub(super) struct Reservation {
    _writers: Vec<rusqlite::Connection>,
    _files: Vec<fs::File>,
}

impl Inventory {
    pub(super) fn reserve(&self, path: &Path) -> Result<Reservation> {
        if !fs::symlink_metadata(path)?.is_dir() {
            return Err(Error::Invalid);
        }
        let mut held = Reservation {
            _writers: Vec::new(),
            _files: Vec::new(),
        };
        for source in SERVICES {
            let name = filename(source);
            if self.files.contains_key(&name) {
                held._writers.push(backup::reserve(&path.join(name))?);
            }
        }
        if Self::read_held(path, &mut held._files)? != *self {
            return Err(Error::Changed);
        }
        Ok(held)
    }

    pub(super) fn read(path: &Path) -> Result<Self> {
        Self::read_held(path, &mut Vec::new())
    }
    fn read_held(path: &Path, held: &mut Vec<fs::File>) -> Result<Self> {
        if !fs::symlink_metadata(path)?.is_dir() {
            return Err(Error::Invalid);
        }
        let mut files = BTreeMap::new();
        for file in fs::read_dir(path)? {
            let file = file?;
            let name = file.file_name().into_string().map_err(|_| Error::Invalid)?;
            if !file.file_type()?.is_file() || !allowed(&name) || name == "pending-settings.json" {
                return Err(Error::Invalid);
            }
            let bytes = file.metadata()?.len();
            // SQLite can rebuild its shared index when a read-only report is
            // opened. The database and every committed WAL byte are checked.
            if name.ends_with("-shm") || (name.ends_with("-wal") && bytes == 0) {
                continue;
            }
            let (digest, handle) = digest_open(&file.path())?;
            held.push(handle);
            files.insert(name, (bytes, digest));
        }
        Ok(Self { files })
    }
    pub(super) fn bytes(&self) -> u64 {
        self.files.values().fold(0u64, |n, v| n.saturating_add(v.0))
    }
    pub(super) fn validate(&self) -> Result<()> {
        if self
            .files
            .keys()
            .any(|name| !allowed(name) || name.ends_with("-shm") || name == "pending-settings.json")
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Clearing {
    source: Source,
    through_ms: i64,
    store: [u8; 16],
    epoch: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Kept {
    pub id: String,
    pub created_at: i64,
    pub selection: Selection,
    pub(super) inventory: Inventory,
    clearing: Option<Clearing>,
    #[serde(default)]
    cleared: Vec<(Source, i64)>,
    #[serde(default)]
    pub blocked: bool,
}

impl Kept {
    pub fn bytes(&self) -> u64 {
        self.inventory.bytes()
    }
    pub fn imported(&self) -> bool {
        self.inventory.files.contains_key("migration.json")
    }
    pub(super) fn create(dir: &Path, selection: Selection, inventory: Inventory) -> Result<Self> {
        let entry = Self {
            id: leaf(dir, PREFIX)?,
            created_at: jiff::Timestamp::now().as_second(),
            selection,
            inventory,
            clearing: None,
            cleared: Vec::new(),
            blocked: false,
        };
        entry.save(dir)?;
        Ok(entry)
    }
    fn save(&self, dir: &Path) -> Result<()> {
        coderim_contracts::write_atomic(&dir.join(MARKER), &serde_json::to_vec(self)?)
            .map_err(|_| Error::Invalid)?;
        sync(dir)
    }
    fn read(dir: &Path) -> Result<Self> {
        if !fs::symlink_metadata(dir)?.is_dir() {
            return Err(Error::Invalid);
        }
        let data = coderim_contracts::read_bounded(&dir.join(MARKER), 128 * 1024)
            .map_err(|_| Error::Invalid)?;
        let item: Self = serde_json::from_slice(&data)?;
        if leaf(dir, PREFIX)? != item.id {
            return Err(Error::Invalid);
        }
        item.inventory.validate()?;
        item.selection.validate()?;
        Ok(item)
    }
    pub(super) fn owned(&self, lock: &DirectoryLock) -> Result<PathBuf> {
        check_name(&self.id, PREFIX)?;
        let dir = lock.root().join(&self.id);
        if Self::read(&dir)? != *self {
            return Err(Error::Changed);
        }
        Ok(dir)
    }
    pub(super) fn verified(&self, lock: &DirectoryLock) -> Result<PathBuf> {
        let records = self.owned(lock)?.join(ACTIVE);
        if self.blocked {
            return Err(Error::Deletions);
        }
        if self.clearing.is_some() || Inventory::read(&records)? != self.inventory {
            return Err(Error::Changed);
        }
        Ok(records)
    }
    /// A user may explicitly discard a kept history. Restoring it consumes
    /// just the verified inactive copy after a new publication succeeded.
    pub fn discard(&self, lock: &DirectoryLock) -> Result<()> {
        if pending(lock)? {
            return Err(Error::Busy);
        }
        self.remove_verified(lock)
    }
    pub(super) fn remove_verified(&self, lock: &DirectoryLock) -> Result<()> {
        let dir = self.owned(lock)?;
        let records = dir.join(ACTIVE);
        if present(&records)? {
            let current = Inventory::read(&records)?;
            for (name, value) in current.files {
                if self.inventory.files.get(&name) != Some(&value) {
                    return Err(Error::Changed);
                }
            }
            for entry in fs::read_dir(&records)? {
                let entry = entry?;
                if !entry.file_type()?.is_file() || !allowed(&entry.file_name().to_string_lossy()) {
                    return Err(Error::Changed);
                }
                fs::remove_file(entry.path())?;
            }
            fs::remove_dir(records)?;
        }
        fs::remove_file(dir.join(MARKER))?;
        if fs::read_dir(&dir)?.next().is_none() {
            fs::remove_dir(&dir)?;
        }
        sync(lock.root())
    }

    // A damaged archive is never an alternative source of deleted data.
    // Persist the block in its owner marker before the active clear commits.
    // For explicit disposal, track only names already owned by this copy.
    fn block(&mut self, lock: &DirectoryLock) -> Result<()> {
        let folder = self.owned(lock)?;
        if let Ok(current) = Inventory::read(&folder.join(ACTIVE))
            && current
                .files
                .keys()
                .all(|key| self.inventory.files.contains_key(key))
        {
            self.inventory = current;
        }
        self.clearing = None;
        self.blocked = true;
        self.save(&folder)
    }
    fn clear(&mut self, lock: &DirectoryLock, source: Source, through_ms: i64) -> Result<()> {
        if self.blocked {
            return Ok(());
        }
        let folder = self.owned(lock)?;
        let records = folder.join(ACTIVE);
        let name = filename(source);
        if self.clearing.is_none() {
            self.verified(lock)?;
            if !self.inventory.files.contains_key(&name) {
                return Ok(());
            }
            if self.cleared.contains(&(source, through_ms)) {
                return Ok(());
            }
            let db = Store::read_only(&records.join(&name), source)?;
            self.clearing = Some(Clearing {
                source,
                through_ms,
                store: db.instance_id()?.ok_or(Error::Changed)?,
                epoch: db.version()?.epoch,
            });
            self.save(&folder)?;
        }
        let item = self.clearing.as_ref().ok_or(Error::Invalid)?;
        if item.source != source
            || item.through_ms != through_ms
            || !fs::symlink_metadata(&records)?.is_dir()
        {
            return Err(Error::Changed);
        }
        let file = records.join(&name);
        let db = Store::read_only(&file, source)?;
        let version = db.version()?;
        if db.instance_id()? != Some(item.store) {
            return Err(Error::Changed);
        }
        drop(db);
        if version.epoch == item.epoch {
            if Inventory::read(&records)? != self.inventory {
                return Err(Error::Changed);
            }
            Store::open(&file, source)?.clear(through_ms)?;
        } else if item.epoch.checked_add(1) != Some(version.epoch)
            || version.cutoff_ms.is_none_or(|t| t < through_ms)
        {
            return Err(Error::Changed);
        }
        let next = Inventory::read(&records)?;
        let unrelated = |data: &Inventory| {
            let mut files = data.files.clone();
            files.retain(|k, _| !k.starts_with(&name));
            files
        };
        if unrelated(&next) != unrelated(&self.inventory) {
            return Err(Error::Changed);
        }
        self.inventory = next;
        self.clearing = None;
        self.cleared.retain(|(id, _)| *id != source);
        self.cleared.push((source, through_ms));
        self.save(&folder)
    }
}

pub fn kept(lock: &DirectoryLock) -> Result<Vec<Kept>> {
    let mut copies = Vec::new();
    for entry in fs::read_dir(lock.root())? {
        let entry = entry?;
        if !entry.file_name().to_string_lossy().starts_with(PREFIX) {
            continue;
        }
        if !entry.file_type()?.is_dir() {
            return Err(Error::Invalid);
        }
        let path = entry.path();
        if present(&path.join(ACTIVE))? {
            copies.push(Kept::read(&path)?);
        }
    }
    copies.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(a.id.cmp(&b.id)));
    Ok(copies)
}

/// Run while the main clear receipt is pending. Each retained database has
/// its own repeatable epoch check for an interruption between commits.
pub fn clear_kept(lock: &DirectoryLock, source: Source, through_ms: i64) -> Result<()> {
    if pending(lock)? {
        return Err(Error::Busy);
    }
    for mut item in kept(lock)? {
        match item.clear(lock, source, through_ms) {
            Ok(()) => (),
            Err(Error::Changed | Error::Invalid | Error::Store(_)) => item.block(lock)?,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
