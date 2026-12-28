//! Windows distribution contracts. Payload inventories detect changes; only a
//! publisher-authenticated MSI manifest can produce an installer authorization.
#![deny(unsafe_code)]

// Native handles are confined to this adapter. Contracts and transaction
// tests compile without unsafe operations on every host.
#[cfg(windows)]
#[allow(unsafe_code)]
pub mod windows;

mod image;
mod installer;
mod payload;
pub mod preview;
pub mod releases;
pub mod transaction;

pub use installer::{
    Authorization, Consent, InstallOutcome, InstallerManifest, MAX_INSTALLER, PUBLIC_KEY, classify,
    consent, parent_consent, valid_operation,
};
pub use payload::{Entry, Inventory, MAX_FILE, MAX_INVENTORY, validate_path};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::Path,
    str::FromStr,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("package metadata does not match the supported CodeRim format")]
    Metadata,
    #[error("unexpected package path, file type or duplicate name")]
    Path,
    #[error("package size or file count is outside the allowed bounds")]
    Size,
    #[error("package contents differ from their declared inventory")]
    Integrity,
    #[error("the publisher signature could not be verified")]
    Publisher,
    #[error("the installer does not match this architecture or is not newer")]
    Version,
    #[error("the installation cannot be verified; preserve the recovery files")]
    Recovery,
    #[error("could not open or validate the package")]
    Io(#[from] io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Architecture {
    X64,
    Arm64,
}

impl Architecture {
    pub fn current() -> Result<Self> {
        std::env::consts::ARCH.parse()
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::Arm64 => "arm64",
        }
    }
}

impl FromStr for Architecture {
    type Err = Error;
    fn from_str(name: &str) -> Result<Self> {
        match name {
            "x64" | "x86_64" => Ok(Self::X64),
            "arm64" | "aarch64" => Ok(Self::Arm64),
            _ => Err(Error::Version),
        }
    }
}

/// Windows Installer versions have 8, 8 and 16-bit numeric fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u8, pub u8, pub u16);

impl Version {
    pub fn current() -> Self {
        concat!(
            env!("CARGO_PKG_VERSION_MAJOR"),
            ".",
            env!("CARGO_PKG_VERSION_MINOR"),
            ".",
            env!("CARGO_PKG_VERSION_PATCH")
        )
        .parse()
        .expect("workspace version must fit a Windows MSI")
    }
}

impl FromStr for Version {
    type Err = Error;
    fn from_str(version: &str) -> Result<Self> {
        let mut parts = version.split('.');
        let mut next = || parts.next().ok_or(Error::Version);
        let parsed = Self(
            next()?.parse().map_err(|_| Error::Version)?,
            next()?.parse().map_err(|_| Error::Version)?,
            next()?.parse().map_err(|_| Error::Version)?,
        );
        if parsed.to_string() == version {
            Ok(parsed)
        } else {
            Err(Error::Version)
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

pub fn valid_lower_hex(value: &str, size: usize) -> bool {
    value.len() == size
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Reject links and special files at every enumerated payload entry.
pub fn plain(path: &Path, directory: bool) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(Error::Path);
        }
    }
    if meta.is_symlink()
        || if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        }
    {
        return Err(Error::Path);
    }
    Ok(meta)
}

pub fn open_regular(path: &Path, max: u64) -> Result<File> {
    let meta = plain(path, false)?;
    if meta.len() > max {
        return Err(Error::Size);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        // A reader must hold this handle until the authenticated installer starts.
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() || opened.len() != meta.len() {
        return Err(Error::Integrity);
    }
    Ok(file)
}

pub fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = open_regular(path, limit)?;
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(Error::Size);
    }
    Ok(bytes)
}

pub fn digest(mut input: impl Read, size: u64) -> Result<String> {
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 32 * 1024];
    let mut remaining = size;
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        remaining = remaining
            .checked_sub(count as u64)
            .ok_or(Error::Integrity)?;
        hash.update(&buffer[..count]);
    }
    if remaining != 0 {
        return Err(Error::Integrity);
    }
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_version_is_required() {
        assert!("2.1.42".parse::<Version>().unwrap() > Version(2, 1, 41));
        assert_eq!(
            "255.255.65535".parse::<Version>().unwrap().to_string(),
            "255.255.65535"
        );
        for invalid in [
            "2",
            "02.3.1",
            "1.0.0.0",
            "2.1.41-beta",
            "2.256.1",
            " 2.0.0",
            "+1.2.3",
            "2.1.65536",
            "",
            "1.2.3\n",
        ] {
            assert!(invalid.parse::<Version>().is_err());
        }
    }

    #[test]
    fn digest_rejects_both_short_and_growing_inputs() {
        assert!(digest(&b"data"[..], 3).is_err());
        assert!(digest(&b"data"[..], 5).is_err());
        assert!(valid_lower_hex(&digest(&b"data"[..], 4).unwrap(), 64));
    }
}
