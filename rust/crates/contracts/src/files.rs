//! Bounded reads and same-directory atomic publication. Neither reading nor
//! writing creates a shortcut into the existing product's live directories.

use crate::{Error, Profile, Snapshot};
use std::env;
use std::fs::{self, DirBuilder, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub fn default_snapshot_path(profile: Profile) -> Result<PathBuf, Error> {
    let dir = |name| {
        env::var_os(name)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    let data = if let Some(dir) = dir("CODERIM_PREVIEW_DATA_DIR") {
        dir
    } else {
        match profile {
            Profile::Mac => dir("HOME")
                .ok_or(Error::Unavailable)?
                .join("Library/Application Support/CodeRim Preview/Companion"),
            Profile::Windows => dir("LOCALAPPDATA")
                .or_else(|| dir("USERPROFILE").map(|home| home.join("AppData/Local")))
                .or_else(|| dir("HOME").map(|home| home.join("AppData/Local")))
                .ok_or(Error::Unavailable)?
                .join("CodeRim Preview"),
        }
    };
    Ok(data.join("snapshot.json"))
}

fn link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

fn classify(error: io::Error) -> Error {
    if error.kind() == io::ErrorKind::NotFound {
        Error::Missing
    } else {
        Error::Unavailable
    }
}

pub fn read_bounded(path: &Path, max_bytes: usize) -> Result<Vec<u8>, Error> {
    let meta = fs::symlink_metadata(path).map_err(classify)?;
    if link(&meta) || !meta.is_file() {
        return Err(Error::Invalid);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(classify)?;
    let meta = file.metadata().map_err(classify)?;
    if !meta.is_file() || link(&meta) || meta.len() > max_bytes as u64 {
        return Err(Error::Invalid);
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(classify)?;
    if bytes.len() > max_bytes {
        return Err(Error::Invalid);
    }
    Ok(bytes)
}

pub fn read_snapshot(path: &Path, profile: Profile) -> Result<Snapshot, Error> {
    Snapshot::decode(&read_bounded(path, profile.max_bytes())?, profile)
}

fn check_destination(path: &Path) -> Result<&Path, Error> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir).map_err(|_| Error::Write)?;
    if link(&fs::symlink_metadata(dir).map_err(|_| Error::Write)?) {
        return Err(Error::Write);
    }
    match fs::symlink_metadata(path) {
        Ok(info) if link(&info) || !info.is_file() => return Err(Error::Write),
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(Error::Write),
        _ => {}
    }
    Ok(dir)
}

/// Publish an already validated projection. Staging and replacement occur in
/// the same directory. Tempfile cleanup leaves the previous content untouched
/// if writing, syncing or the final rename fails.
pub fn write_atomic(path: &Path, content: &[u8]) -> Result<(), Error> {
    let dir = check_destination(path)?;
    let mut pending = tempfile::NamedTempFile::new_in(dir).map_err(|_| Error::Write)?;
    pending.write_all(content).map_err(|_| Error::Write)?;
    pending.as_file().sync_all().map_err(|_| Error::Write)?;
    for attempt in 0..=7 {
        match pending.persist(path) {
            Ok(_) => return Ok(()),
            Err(err)
                if cfg!(windows)
                    && attempt < 7
                    && matches!(err.error.raw_os_error(), Some(5 | 32 | 33)) =>
            {
                pending = err.file;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(_) => break,
        }
    }
    Err(Error::Write)
}

pub fn write_snapshot(path: &Path, snapshot: &Snapshot, profile: Profile) -> Result<(), Error> {
    write_atomic(path, &snapshot.encode(profile, false)?)
}

/// Publish only when the destination is absent. An existing file (including
/// another process's concurrently published winner) is left unchanged.
pub fn write_once(path: &Path, content: &[u8]) -> Result<bool, Error> {
    let dir = check_destination(path)?;
    let mut pending = tempfile::NamedTempFile::new_in(dir).map_err(|_| Error::Write)?;
    pending.write_all(content).map_err(|_| Error::Write)?;
    pending.as_file().sync_all().map_err(|_| Error::Write)?;
    match pending.persist_noclobber(path) {
        Ok(_) => Ok(true),
        Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(_) => Err(Error::Write),
    }
}
