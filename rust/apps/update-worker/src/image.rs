//! Validate the observed PE images as well as their inventory digests. The
//! architecture and release version cannot be inferred from a filename.
use crate::{Architecture, Error, Inventory, MAX_FILE, Result, Version, bounded, digest};
use std::path::Path;

fn word(data: &[u8], offset: usize) -> Result<u16> {
    let bytes = data.get(offset..offset + 2).ok_or(Error::Metadata)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn dword(data: &[u8], offset: usize) -> Result<u32> {
    let bytes = data.get(offset..offset + 4).ok_or(Error::Metadata)?;
    Ok(u32::from_le_bytes(
        bytes.try_into().map_err(|_| Error::Metadata)?,
    ))
}

fn version_resource(section: &[u8]) -> Result<Version> {
    // The VERSIONINFO key is followed by DWORD padding and a VS_FIXEDFILEINFO.
    // Only a complete header within the PE resource section is admissible.
    const KEY: &[u8] = b"V\0S\0_\0V\0E\0R\0S\0I\0O\0N\0_\0I\0N\0F\0O\0\0\0";
    let mut found = None;
    for start in (0..section.len().saturating_sub(91)).step_by(4) {
        let record = &section[start..];
        if &record[6..38] != KEY {
            continue;
        }
        let length = word(record, 0)? as usize;
        if !(92..=record.len()).contains(&length)
            || word(record, 2)? != 52
            || word(record, 4)? != 0
            || dword(record, 40)? != 0xFEEF04BD
            || word(record, 52)? != 0
            || found.is_some()
        {
            return Err(Error::Version);
        }
        let major = u8::try_from(word(record, 50)?).map_err(|_| Error::Version)?;
        let minor = u8::try_from(word(record, 48)?).map_err(|_| Error::Version)?;
        found = Some(Version(major, minor, word(record, 54)?));
    }
    found.ok_or(Error::Version)
}

pub fn verify_image(data: &[u8], arch: Architecture, expected: Option<Version>) -> Result<()> {
    if !data.starts_with(b"MZ") {
        return Err(Error::Metadata);
    }
    let header = data
        .get(dword(data, 60)? as usize..)
        .ok_or(Error::Metadata)?;
    let machine = match arch {
        Architecture::X64 => 0x8664,
        Architecture::Arm64 => 0xaa64,
    };
    if !header.starts_with(b"PE\0\0") || word(header, 4)? != machine || word(header, 24)? != 0x20b {
        return Err(Error::Version);
    }
    let Some(version) = expected else {
        return Ok(());
    };
    let sections = word(header, 6)? as usize;
    let table = 24 + word(header, 20)? as usize;
    if !(1..=96).contains(&sections) || table < 160 {
        return Err(Error::Metadata);
    }
    let resource = dword(header, 152)?;
    let length = dword(header, 156)? as usize;
    if resource == 0 || !(92..=16 * 1024 * 1024).contains(&length) {
        return Err(Error::Version);
    }
    for section in header
        .get(table..table + sections * 40)
        .ok_or(Error::Metadata)?
        .as_chunks::<40>()
        .0
    {
        let Some(relative) = resource.checked_sub(dword(section, 12)?) else {
            continue;
        };
        let offset = relative as usize;
        if offset + length > dword(section, 16)? as usize {
            continue;
        }
        let start = dword(section, 20)? as usize + offset;
        let contents = data.get(start..start + length).ok_or(Error::Metadata)?;
        if version_resource(contents)? != version {
            return Err(Error::Version);
        }
        return Ok(());
    }
    Err(Error::Version)
}

impl Inventory {
    /// Canonical bytes are exactly those written to msi.inventory.json.
    pub fn checksum(&self) -> Result<String> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| Error::Metadata)?;
        digest(bytes.as_slice(), bytes.len() as u64)
    }

    pub fn verify_windows(&self, root: &Path) -> Result<()> {
        self.verify(root)?;
        self.verify_images(root)
    }

    pub fn verify_images(&self, root: &Path) -> Result<()> {
        let version = self.version.parse::<Version>()?;
        let mut gui = false;
        for entry in self
            .files
            .iter()
            .filter(|f| f.path.to_ascii_lowercase().ends_with(".exe"))
        {
            let bytes = bounded(&root.join(&entry.path), MAX_FILE)?;
            let versioned = matches!(
                entry.path.as_str(),
                "CodeRim.exe" | "CodeRim.UpdateWorker.exe"
            );
            verify_image(&bytes, self.architecture, versioned.then_some(version))?;
            gui |= entry.path == "CodeRim.exe";
        }
        gui.then_some(()).ok_or(Error::Metadata)
    }
}
