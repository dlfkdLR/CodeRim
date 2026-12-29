use crate::{
    Architecture, Error, Result, Version, bounded, digest, open_regular, plain, valid_lower_hex,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, path::Path};

pub const MAX_FILE: u64 = 512 * 1024 * 1024;
pub const MAX_INVENTORY: u64 = 1024 * 1024;
const MAX_TOTAL: u64 = 1024 * 1024 * 1024;
const MAX_FILES: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub schema: u8,
    pub product: String,
    pub version: String,
    pub architecture: Architecture,
    pub files: Vec<Entry>,
}

pub fn validate_path(path: &str) -> Result<()> {
    if path.encode_utf16().count() > 240 || path.split('/').count() > 16 {
        return Err(Error::Path);
    }
    for part in path.split('/') {
        let forbidden = part.is_empty()
            || part.encode_utf16().count() > 120
            || part.trim() != part
            || part.ends_with('.')
            || part.eq_ignore_ascii_case(".coderim-install.json")
            || part
                .chars()
                .any(|c| c.is_control() || r#"\:<>"|?*"#.contains(c));
        if forbidden {
            return Err(Error::Path);
        }
        let base = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_uppercase();
        if matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || base
            .strip_prefix("COM")
            .or_else(|| base.strip_prefix("LPT"))
            .is_some_and(|digit| digit.chars().count() == 1 && "0123456789¹²³".contains(digit))
        {
            return Err(Error::Path);
        }
    }
    Ok(())
}

impl Inventory {
    pub fn read(file: &Path) -> Result<Self> {
        Self::parse(&bounded(file, MAX_INVENTORY)?)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.is_empty() || bytes.len() as u64 > MAX_INVENTORY {
            return Err(Error::Size);
        }
        let mut result: Self = serde_json::from_slice(bytes).map_err(|_| Error::Metadata)?;
        result.files.sort_by(|a, b| a.path.cmp(&b.path));
        result.validate()?;
        Ok(result)
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema != 1 || self.product != "CodeRim" {
            return Err(Error::Metadata);
        }
        self.version.parse::<Version>()?;
        if self.files.is_empty() || self.files.len() > MAX_FILES {
            return Err(Error::Size);
        }
        let mut total = 0;
        let mut paths = BTreeSet::new();
        let mut directories = BTreeSet::new();
        for entry in &self.files {
            validate_path(&entry.path)?;
            let path = entry.path.to_uppercase();
            if !paths.insert(path.clone()) {
                return Err(Error::Path);
            }
            for (index, _) in path.match_indices('/') {
                directories.insert(path[..index].to_string());
            }
            if directories.len() > MAX_FILES || entry.size > MAX_FILE {
                return Err(Error::Size);
            }
            total += entry.size;
            if total > MAX_TOTAL {
                return Err(Error::Size);
            }
            if !valid_lower_hex(&entry.sha256, 64) {
                return Err(Error::Integrity);
            }
        }
        if !paths.is_disjoint(&directories) {
            return Err(Error::Path);
        }
        Ok(())
    }

    pub fn capture(root: &Path, version: Version, architecture: Architecture) -> Result<Self> {
        let mut files = Vec::new();
        let mut pending = vec![root.to_owned()];
        let mut total = 0;
        let mut directories = 0;
        while let Some(dir) = pending.pop() {
            plain(&dir, true)?;
            let mut empty = true;
            for item in fs::read_dir(dir)? {
                empty = false;
                let item = item?;
                let path = item.path();
                if item.file_name().to_string_lossy().contains(['/', '\\']) {
                    return Err(Error::Path);
                }
                let relative = path
                    .strip_prefix(root)
                    .map_err(|_| Error::Path)?
                    .to_str()
                    .ok_or(Error::Path)?
                    .replace('\\', "/");
                validate_path(&relative)?;
                if item.file_type()?.is_dir() {
                    directories += 1;
                    if directories > MAX_FILES {
                        return Err(Error::Size);
                    }
                    pending.push(path);
                } else {
                    if files.len() >= MAX_FILES {
                        return Err(Error::Size);
                    }
                    let file = open_regular(&path, MAX_FILE)?;
                    let size = file.metadata()?.len();
                    total += size;
                    if total > MAX_TOTAL {
                        return Err(Error::Size);
                    }
                    files.push(Entry {
                        path: relative,
                        size,
                        sha256: digest(file, size)?,
                    });
                }
            }
            if empty {
                return Err(Error::Path);
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let result = Self {
            schema: 1,
            product: "CodeRim".into(),
            version: version.to_string(),
            architecture,
            files,
        };
        result.validate()?;
        if serde_json::to_vec(&result)
            .map_err(|_| Error::Metadata)?
            .len() as u64
            > MAX_INVENTORY
        {
            return Err(Error::Size);
        }
        Ok(result)
    }

    pub fn verify(&self, root: &Path) -> Result<()> {
        self.validate()?;
        let observed = Self::capture(root, self.version.parse()?, self.architecture)?;
        if observed != *self {
            return Err(Error::Integrity);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_relative_and_avoid_windows_aliases() {
        for good in ["CodeRim.exe", "bin/coderim.cmd", "Assets/한도.svg"] {
            validate_path(good).unwrap();
        }
        for bad in [
            "",
            ".",
            "..",
            "/foo",
            "a/b/",
            "a//b",
            "a/../b",
            "x../b",
            "C:relative",
            "a\\b",
            "file:meta",
            "a /b",
            "CON.txt",
            "lpt²",
            "com1.log",
            "nul",
            ".coderim-install.json",
        ] {
            assert!(validate_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn verification_is_exact_and_read_only() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("bin")).unwrap();
        fs::write(root.join("bin/coderim.cmd"), b"CLI").unwrap();
        let app = root.join("CodeRim.exe");
        fs::write(&app, b"AAA").unwrap();
        let inventory = Inventory::capture(root, Version(2, 1, 41), Architecture::X64).unwrap();
        let inventory = Inventory::parse(&serde_json::to_vec(&inventory).unwrap()).unwrap();
        inventory.verify(root).unwrap();
        fs::write(&app, b"BBB").unwrap();
        assert!(inventory.verify(root).is_err());
        assert_eq!(fs::read(&app).unwrap(), b"BBB");
        fs::write(&app, b"AAA").unwrap();
        fs::write(root.join("unknown"), b"user file").unwrap();
        assert!(inventory.verify(root).is_err());
        assert_eq!(fs::read(root.join("unknown")).unwrap(), b"user file");
        fs::remove_file(root.join("unknown")).unwrap();
        fs::remove_file(&app).unwrap();
        assert!(inventory.verify(root).is_err());
    }

    #[test]
    fn ambiguous_paths_and_added_metadata_are_rejected() {
        let entry = |path: &str| Entry {
            path: path.into(),
            size: 1,
            sha256: "1".repeat(64),
        };
        let mut list = Inventory {
            schema: 1,
            product: "CodeRim".into(),
            architecture: Architecture::Arm64,
            version: "2.1.41".into(),
            files: vec![entry("A"), entry("a/b")],
        };
        assert!(list.validate().is_err());
        list.files[1] = entry("a");
        assert!(list.validate().is_err());
        list.files = vec![entry("ok")];
        let bytes = serde_json::to_string(&list).unwrap();
        assert!(Inventory::parse(bytes.replacen('{', r#"{"schema":1,"#, 1).as_bytes()).is_err());
        assert!(Inventory::parse(bytes.replacen('{', r#"{"other":1,"#, 1).as_bytes()).is_err());
        list.files[0].size = MAX_FILE + 1;
        assert!(list.validate().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_payloads() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("real"), "hello").unwrap();
        std::os::unix::fs::symlink("real", root.join("link")).unwrap();
        assert!(Inventory::capture(root, Version::current(), Architecture::X64).is_err());
    }
}
