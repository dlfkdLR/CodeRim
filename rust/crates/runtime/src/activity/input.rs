//! Shared, transient file identity and append witnesses for live activity.
//! Samples keep a digest only. Prompt and response bytes never enter the cache.
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    time::SystemTime,
};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct FileVersion {
    pub(super) len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    pub(super) identity: (u64, u64),
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(not(unix))]
    pub(super) identity: Option<SystemTime>,
}

impl FileVersion {
    pub(super) fn from(meta: Metadata) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        if !meta.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Self {
            len: meta.len(),
            modified: meta.modified()?,
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino()),
            #[cfg(unix)]
            changed: (meta.ctime(), meta.ctime_nsec()),
            #[cfg(not(unix))]
            identity: meta.created().ok(),
        })
    }
    pub(super) fn inspect(path: &Path) -> io::Result<Self> {
        Self::from(fs::symlink_metadata(path)?)
    }
}

pub(super) fn bytes(file: &mut File, offset: u64, count: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0; count];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

#[derive(Clone)]
pub(super) struct Sample {
    offset: u64,
    size: usize,
    digest: [u8; 32],
}
impl Sample {
    pub(super) fn of(offset: u64, data: &[u8]) -> Self {
        Self {
            offset,
            size: data.len(),
            digest: Sha256::digest(data).into(),
        }
    }
    pub(super) fn at_end(file: &mut File, end: u64) -> io::Result<Self> {
        let start = end.saturating_sub(256);
        Ok(Self::of(
            start,
            &bytes(file, start, (end - start) as usize)?,
        ))
    }
    pub(super) fn matches(&self, file: &mut File) -> io::Result<bool> {
        let data = bytes(file, self.offset, self.size)?;
        Ok(Sha256::digest(&data)[..] == self.digest)
    }
}
