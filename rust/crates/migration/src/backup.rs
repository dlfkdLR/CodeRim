use super::{Error, Result, Stage};
use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) fn acquire(root: &Path) -> Result<coderim_storage::DirectoryLock> {
    coderim_storage::DirectoryLock::acquire(root).map_err(|e| match e.kind() {
        io::ErrorKind::WouldBlock => Error::Busy,
        io::ErrorKind::InvalidInput => Error::Invalid,
        _ => e.into(),
    })
}

pub(super) struct Guard {
    path: PathBuf,
    db: Connection,
    // Keep the short final writer reservation until after rename+sync. POSIX
    // closes can release a process's locks, so retain the raw checksum file
    // descriptors until the reserving connection has rolled back on drop.
    reservation: std::cell::OnceCell<(Connection, Vec<File>)>,
    version: i64,
    pub digest: String,
    pub project_digest: Option<String>,
    project_path: PathBuf,
}

fn checksum(path: &Path) -> Result<String> {
    Ok(checksum_open(path)?.0)
}

fn checksum_open(path: &Path) -> Result<(String, Vec<File>)> {
    let mut descriptors = Vec::new();
    let mut sha = Sha256::new();
    let mut scratch = vec![0; 256 * 1024];
    for suffix in ["", "-wal"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let mut file = match File::open(&name) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && suffix == "-wal" => continue,
            result => result?,
        };
        if !fs::symlink_metadata(&name)?.is_file() {
            return Err(Error::Invalid);
        }
        let length = file.metadata()?.len();
        sha.update(length.to_le_bytes());
        let mut bytes = (&mut file).take(length);
        while bytes.limit() != 0 {
            let n = bytes.read(&mut scratch)?;
            if n == 0 {
                return Err(Error::Changed);
            }
            sha.update(&scratch[..n]);
        }
        if file.metadata()?.len() != length {
            return Err(Error::Changed);
        }
        descriptors.push(file);
    }
    Ok((format!("{:x}", sha.finalize()), descriptors))
}

fn project_key(path: &Path) -> Result<Option<[u8; 32]>> {
    match coderim_contracts::read_bounded(path, 32) {
        Err(coderim_contracts::Error::Missing) => Ok(None),
        Ok(bytes) => Ok(Some(bytes.try_into().map_err(|_| Error::Invalid)?)),
        Err(_) => Err(Error::Invalid),
    }
}
fn project_digest(value: Option<[u8; 32]>) -> Option<String> {
    value.map(|v| format!("{:x}", Sha256::digest(v)))
}

/// Hold the existing SQLite writer slot without creating data or
/// checkpointing a WAL. A live external writer always wins the race.
pub(super) fn reserve(path: &Path) -> Result<Connection> {
    let reserve = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    if reserve.is_readonly("main")? {
        return Err(Error::Busy);
    }
    reserve.busy_timeout(Duration::ZERO)?;
    reserve.set_db_config(
        rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
        true,
    )?;
    reserve
        .execute_batch("PRAGMA trusted_schema=OFF; BEGIN IMMEDIATE; PRAGMA query_only=ON;")
        .map_err(|err| match err.sqlite_error_code() {
            Some(
                rusqlite::ErrorCode::DatabaseBusy
                | rusqlite::ErrorCode::DatabaseLocked
                | rusqlite::ErrorCode::ReadOnly,
            ) => Error::Busy,
            _ => Error::Sql(err),
        })?;
    Ok(reserve)
}

impl Guard {
    /// Both Windows providers used a single per-installation key. Copy its
    /// value once into each independent store and recheck even its absence.
    pub fn preserve_projects(&mut self, input: &super::Input, staging: &Path) -> Result<()> {
        let key = project_key(&self.project_path)?;
        if let Some(value) = key {
            for source in input.sources() {
                let dest = staging.join(format!("{}.project-key", source.as_str()));
                if !coderim_contracts::write_once(&dest, &value).map_err(|_| Error::Invalid)? {
                    return Err(Error::Invalid);
                }
            }
        }
        self.project_digest = Some(project_digest(key).unwrap_or_default());
        Ok(())
    }

    pub fn verify(&self) -> Result<()> {
        self.recheck().map(|_| ())
    }

    /// A read-only backup sees only committed WAL frames. A writer can still
    /// have an open transaction after the last comparison. In the *activation*
    /// phase reserve SQLite's writer slot without issuing any data change.
    /// No CREATE, no commit, no checkpoint on close. If SQLite cannot reserve
    /// the slot, leave the source untouched and decline activation.
    pub(super) fn freeze(&self) -> Result<()> {
        let reserve = reserve(&self.path)?;
        let descriptors = self.recheck()?;
        self.reservation
            .set((reserve, descriptors))
            .map_err(|_| Error::Busy)
    }

    fn recheck(&self) -> Result<Vec<File>> {
        let (digest, descriptors) = checksum_open(&self.path)?;
        let v: i64 = self
            .db
            .query_row("PRAGMA data_version", [], |row| row.get(0))?;
        if v != self.version
            || digest != self.digest
            || (self.project_digest.is_some()
                && Some(project_digest(project_key(&self.project_path)?).unwrap_or_default())
                    != self.project_digest)
        {
            return Err(Error::Changed);
        }
        Ok(descriptors)
    }
}

pub(super) fn copy(
    source: &Path,
    dest: &Path,
    expected: i64,
    budget: &mut u64,
    signal: &mut impl FnMut(Stage) -> Result<()>,
) -> Result<(Guard, Connection)> {
    if !fs::symlink_metadata(source)?.is_file() {
        return Err(Error::Invalid);
    }
    let path = source.canonicalize()?;
    let db = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_millis(500))?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    let version = db.query_row("PRAGMA data_version", [], |r| r.get(0))?;
    let v: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if v != expected {
        return Err(Error::Schema(v));
    }
    let size: u64 = db.query_row(
        "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
        [],
        |r| r.get(0),
    )?;
    *budget = budget
        .checked_sub(size.saturating_mul(3))
        .ok_or(Error::Space)?;
    signal(Stage::Copy)?;
    let digest = checksum(&path)?;
    let guard = Guard {
        reservation: std::cell::OnceCell::new(),
        project_digest: None,
        project_path: if expected == 2 {
            path.with_file_name("project-key.bin")
        } else {
            let mut sidecar = path.as_os_str().to_owned();
            sidecar.push(".fingerprint-key");
            sidecar.into()
        },
        db,
        version,
        path,
        digest,
    };
    let mut target = Connection::open(dest)?;
    {
        let backup = Backup::new(&guard.db, &mut target)?;
        loop {
            signal(Stage::Copy)?;
            match backup.step(256)? {
                StepResult::Done => break,
                StepResult::More => continue,
                StepResult::Busy | StepResult::Locked => return Err(Error::Busy),
                _ => return Err(Error::Invalid),
            }
        }
    }
    guard.verify()?;
    target.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    let result: String = target.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if result != "ok" {
        return Err(Error::Invalid);
    }
    Ok((guard, target))
}

const MARKER: &str = "coderim-preview-v1";

pub(super) fn mark(workspace: &Path) -> Result<()> {
    fs::write(workspace.join(".owner"), MARKER)?;
    Ok(())
}

/// Only the holder of .history.lock may collect incomplete copies. Never
/// follow links or remove unknown files, even in a marked temporary folder.
pub(super) fn discard_incomplete(root: &Path) -> Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(".history-preview-")
            || !entry.file_type()?.is_dir()
        {
            continue;
        }
        let dir = entry.path();
        let marker = dir.join(".owner");
        if !fs::symlink_metadata(&marker)
            .is_ok_and(|m| m.is_file() && m.len() == MARKER.len() as u64)
            || fs::read(&marker)? != MARKER.as_bytes()
        {
            continue;
        }
        let records = dir.join(super::ACTIVE);
        let mut removable = Vec::new();
        let mut known = true;
        for folder in [&dir, &records] {
            if !fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            for file in fs::read_dir(folder)? {
                let file = file?;
                if (file.path() == records && file.file_type()?.is_dir()) || file.path() == marker {
                    continue;
                }
                let name = file.file_name();
                let name = name.to_string_lossy();
                let prefix = name
                    .strip_suffix("-shm")
                    .or_else(|| name.strip_suffix("-wal"))
                    .or_else(|| name.strip_suffix("-journal"))
                    .unwrap_or(&name);
                if !file.file_type()?.is_file()
                    || !matches!(
                        prefix,
                        "copy0.sqlite"
                            | "copy1.sqlite"
                            | "codex.sqlite"
                            | "claude.sqlite"
                            | "codex.project-key"
                            | "claude.project-key"
                            | "migration.json"
                            | "pending-settings.json"
                            | "previous-settings.json"
                    )
                {
                    known = false;
                    break;
                }
                removable.push(file.path());
            }
        }
        if known {
            for file in removable {
                fs::remove_file(file)?
            }
            if records.try_exists()? {
                fs::remove_dir(&records)?;
            }
            fs::remove_file(marker)?;
            fs::remove_dir(dir)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod reservation_tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn reservation_survives_checksums_against_an_independent_writer() {
        const PROBE: &str = "CODERIM_TEST_LOCK_DIR";
        if let Some(folder) = std::env::var_os(PROBE) {
            let path = PathBuf::from(folder).join("usage.sqlite");
            let other = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )
            .unwrap();
            other.busy_timeout(Duration::ZERO).unwrap();
            let attempt = other.execute_batch("BEGIN IMMEDIATE;");
            if std::env::var("CODERIM_TEST_SHOULD_BLOCK").unwrap() == "yes" {
                assert_eq!(
                    attempt.unwrap_err().sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseBusy)
                );
            } else {
                attempt.unwrap();
                other.execute_batch("ROLLBACK;").unwrap();
            }
            return;
        }
        for mode in ["DELETE", "WAL"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("usage.sqlite");
            let origin = Connection::open(&path).unwrap();
            origin.pragma_update(None, "journal_mode", mode).unwrap();
            origin
                .execute_batch(include_str!("../../../compat/baseline/windows/usage.sql"))
                .unwrap();
            let mut budget = u64::MAX;
            let (guard, _copy) = copy(
                &path,
                &dir.path().join("copied.sqlite"),
                2,
                &mut budget,
                &mut |_| Ok(()),
            )
            .unwrap();
            let probe = |expected: &str| {
                let result = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "backup::reservation_tests::reservation_survives_checksums_against_an_independent_writer", "--nocapture"])
                    .env(PROBE, dir.path().canonicalize().unwrap())
                    .env("CODERIM_TEST_SHOULD_BLOCK", expected)
                    .output().unwrap();
                assert!(
                    result.status.success()
                        && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
                    "{mode} {expected} {result:?}"
                );
            };
            guard.freeze().unwrap();
            probe("yes");
            drop(guard);
            probe("no");
        }
    }
}
