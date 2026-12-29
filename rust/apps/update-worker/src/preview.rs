//! A signed preview uses the existing publisher key and a distinct product,
//! filename, upgrade code and per-user installation. Never interpret an
//! ordinary Windows release as permission to replace either installation.
use crate::{
    Architecture, Error, MAX_INSTALLER, Result, Version, bounded, digest, installer, open_regular,
    plain, valid_lower_hex,
};
use ed25519_dalek::VerifyingKey;
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    fs::File,
    io::{self, Read, Seek},
    path::Path,
    str::FromStr,
};

pub const PRODUCT: &str = "CodeRim.Windows.RustPreview";
pub const TITLE: &str = "CodeRim Rust Preview";
pub const FOLDER: &str = "CodeRim-Rust-Preview";
pub const UPGRADE_CODE: &str = "{DE2A69C7-B8F6-4B48-9D0E-0673ABF3875F}";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Build {
    pub version: Version,
    revision: u32,
}

impl Build {
    pub fn current() -> Result<Self> {
        env!("CARGO_PKG_VERSION").parse()
    }

    pub fn filename(self, architecture: Architecture) -> String {
        format!(
            "CodeRim-Rust-Windows-{self}-{}-preview-Setup.msi",
            architecture.name()
        )
    }

    /// The MSI product version omits the prerelease suffix. Use the same
    /// fixed-width string in the MSI launch check and installed registry.
    pub fn revision_order(self) -> String {
        format!("R{:010}", self.revision)
    }
}

impl fmt::Display for Build {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-rust.{}", self.version, self.revision)
    }
}

impl FromStr for Build {
    type Err = Error;
    fn from_str(value: &str) -> Result<Self> {
        let (version, revision) = value.split_once("-rust.").ok_or(Error::Version)?;
        let build = Self {
            version: version.parse()?,
            revision: revision.parse().map_err(|_| Error::Version)?,
        };
        if build.revision == 0 || value != build.to_string() {
            return Err(Error::Version);
        }
        Ok(build)
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Manifest {
    pub schema: u8,
    pub product: String,
    pub version: String,
    pub build: String,
    pub architecture: Architecture,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    pub product_code: String,
    pub inventory_sha256: String,
}

pub fn valid_product_code(value: &str) -> bool {
    value.len() == 38
        && value.bytes().enumerate().all(|(i, byte)| match i {
            0 => byte == b'{',
            9 | 14 | 19 | 24 => byte == b'-',
            37 => byte == b'}',
            _ => byte.is_ascii_hexdigit() && !byte.is_ascii_lowercase(),
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub build: Build,
    pub architecture: Architecture,
    pub product_code: String,
    pub inventory_sha256: String,
}

impl Manifest {
    pub fn identity(&self) -> Result<Identity> {
        let build = self.build.parse::<Build>()?;
        if self.schema != 2
            || self.product != PRODUCT
            || self.version != build.version.to_string()
            || self.file != build.filename(self.architecture)
            || !valid_product_code(&self.product_code)
            || !valid_lower_hex(&self.inventory_sha256, 64)
            || !valid_lower_hex(&self.sha256, 64)
        {
            return Err(Error::Metadata);
        }
        if !(1..=MAX_INSTALLER).contains(&self.size) {
            return Err(Error::Size);
        }
        Ok(Identity {
            build,
            architecture: self.architecture,
            product_code: self.product_code.clone(),
            inventory_sha256: self.inventory_sha256.clone(),
        })
    }
}

#[derive(Debug)]
pub struct Authorization {
    identity: Identity,
    manifest: Manifest,
    raw: Vec<u8>,
    signature: String,
}

impl Authorization {
    pub fn verify(
        raw: &[u8],
        signature: &[u8],
        arch: Architecture,
        current: Build,
    ) -> Result<Self> {
        Self::verify_signed(raw, signature, arch, current, installer::publisher()?)
    }

    fn verify_signed(
        raw: &[u8],
        signature: &[u8],
        arch: Architecture,
        current: Build,
        publisher: VerifyingKey,
    ) -> Result<Self> {
        installer::check_document(raw, signature, publisher)?;
        let manifest: Manifest = serde_json::from_slice(raw).map_err(|_| Error::Metadata)?;
        let identity = manifest.identity()?;
        if identity.architecture != arch || identity.build <= current {
            return Err(Error::Version);
        }
        Ok(Self {
            identity,
            manifest,
            raw: raw.to_vec(),
            signature: std::str::from_utf8(signature)
                .map_err(|_| Error::Publisher)?
                .to_owned(),
        })
    }

    pub fn from_local(msi: &Path) -> Result<Self> {
        if !msi.is_absolute() {
            return Err(Error::Path);
        }
        let raw = bounded(&msi.with_extension("msi.manifest.json"), 4096)?;
        let signature = bounded(&msi.with_extension("msi.manifest.sig"), 128)?;
        let auth = Self::verify(
            &raw,
            &signature,
            Architecture::current()?,
            Build::current()?,
        )?;
        if msi.file_name() != Some(auth.filename().as_ref()) {
            return Err(Error::Metadata);
        }
        Ok(auth)
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }
    pub fn filename(&self) -> &str {
        &self.manifest.file
    }
    pub fn size(&self) -> u64 {
        self.manifest.size
    }
    pub fn sha256(&self) -> &str {
        &self.manifest.sha256
    }
    pub fn document(&self) -> (&[u8], &str) {
        (&self.raw, &self.signature)
    }

    /// Both the sender and the worker verify the exact file. Keep the opened
    /// file alive until Windows Installer has finished reading it.
    pub fn open_installer(&self, directory: &Path) -> Result<File> {
        plain(directory, true)?;
        let mut file = open_regular(&directory.join(self.filename()), self.size())?;
        if file.metadata()?.len() != self.size() || digest(&mut file, self.size())? != self.sha256()
        {
            return Err(Error::Integrity);
        }
        file.rewind()?;
        Ok(file)
    }

    /// A private, fresh operation directory is the only writable destination.
    /// An interrupted download is never resumed or mistaken for an installer.
    pub fn stage(&self, input: impl Read, directory: &Path) -> Result<File> {
        plain(directory, true)?;
        let output = directory.join(self.filename());
        let mut file = File::create_new(&output)?;
        if io::copy(&mut input.take(self.size() + 1), &mut file)? != self.size() {
            return Err(Error::Size);
        }
        file.sync_all()?;
        drop(file);
        self.open_installer(directory)
    }
}

/// Independent properties from the Installer database, not the request.
#[derive(Debug)]
pub struct Database {
    pub identity: Identity,
    pub name: String,
    pub upgrade: String,
    pub version: String,
    pub revision_order: String,
    pub root: String,
    pub programs: String,
    pub parent: String,
}

impl Database {
    pub fn verify(&self, expected: &Identity) -> Result<()> {
        let long_name = |s: &str, name: &str| s.rsplit('|').next() == Some(name);
        if self.name != TITLE
            || self.upgrade != UPGRADE_CODE
            || &self.identity != expected
            || self.version != expected.build.version.to_string()
            || self.revision_order != expected.build.revision_order()
            || !valid_product_code(&expected.product_code)
            || !valid_lower_hex(&expected.inventory_sha256, 64)
            || !long_name(&self.root, FOLDER)
            || !long_name(&self.programs, "Programs")
            || self.parent != "LocalAppDataFolder"
        {
            return Err(Error::Metadata);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

mod installation;
pub use installation::verify_installation;
