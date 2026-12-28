//! Stable Windows release discovery. Metadata can lead to an official release
//! page, but only the original signed manifest can authorize an MSI.
use crate::{
    Architecture, Authorization, Error, InstallerManifest, MAX_INSTALLER, Result, Version,
};
use serde::Deserialize;
use std::{collections::BTreeSet, num::NonZeroU64};

pub const MAX_METADATA: usize = 1024 * 1024;
pub const REPOSITORY: &str = "https://github.com/dlfkdLR/CodeRim";
pub const PER_PAGE: usize = 30;
pub const PAGES: usize = 3;

#[derive(Deserialize)]
struct Release {
    draft: bool,
    prerelease: bool,
    id: Option<NonZeroU64>,
    tag_name: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: Option<String>,
    state: Option<String>,
    size: Option<NonZeroU64>,
    id: Option<NonZeroU64>,
    digest: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Candidate {
    pub version: Version,
    pub download: String,
    pub installer: bool,
    expected: Option<InstallerManifest>,
}

impl Candidate {
    pub fn signed_metadata_available(&self) -> bool {
        self.expected.is_some()
    }

    pub fn authenticate(
        &self,
        manifest: &[u8],
        signature: &[u8],
        current: Version,
    ) -> Result<Authorization> {
        let expected = self.expected.as_ref().ok_or(Error::Metadata)?;
        let authorized =
            Authorization::verify(manifest, signature, expected.architecture, current)?;
        let observed: InstallerManifest =
            serde_json::from_slice(manifest).map_err(|_| Error::Metadata)?;
        if expected != &observed {
            return Err(Error::Integrity);
        }
        Ok(authorized)
    }
}

#[derive(Default)]
pub struct Search {
    page: usize,
    total: usize,
    versions: BTreeSet<Version>,
    newest: Option<Candidate>,
    done: bool,
}

impl Search {
    pub fn remaining(&self) -> usize {
        MAX_METADATA.saturating_sub(self.total)
    }

    pub fn push(&mut self, bytes: &[u8], arch: Architecture) -> Result<bool> {
        if self.page >= PAGES || self.done || bytes.len() > self.remaining() {
            return Err(Error::Size);
        }
        let releases: Vec<Release> = serde_json::from_slice(bytes).map_err(|_| Error::Metadata)?;
        if releases.len() > PER_PAGE {
            return Err(Error::Size);
        }
        self.total += bytes.len();
        self.page += 1;
        let done = releases.len() < PER_PAGE;
        for release in releases {
            let Some(candidate) = parse(release, arch)? else {
                continue;
            };
            if !self.versions.insert(candidate.version) {
                return Err(Error::Metadata);
            }
            if self
                .newest
                .as_ref()
                .is_none_or(|last| last.version < candidate.version)
            {
                self.newest = Some(candidate);
            }
        }
        self.done = done;
        Ok(done)
    }

    pub fn finish(self) -> Result<Candidate> {
        if !self.done {
            return Err(Error::Size);
        }
        self.newest.ok_or(Error::Metadata)
    }
}

fn parse(release: Release, arch: Architecture) -> Result<Option<Candidate>> {
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let suffix = format!("-{}-Setup.msi", arch.name());
    let zip = format!("-{}.zip", arch.name());
    let relevant = |name: &str| {
        name.starts_with("CodeRim-Windows-") && (name.ends_with(&suffix) || name.ends_with(&zip))
    };
    if !release.assets.iter().any(|a| relevant(&a.name)) {
        return Ok(None);
    }
    let version = release
        .tag_name
        .as_deref()
        .and_then(|tag| tag.strip_prefix('v'))
        .ok_or(Error::Version)?
        .parse::<Version>()?;
    let msi = InstallerManifest::filename(version, arch);
    let installer = release.assets.iter().any(|a| a.name == msi);
    let file = if installer {
        msi
    } else {
        format!("CodeRim-Windows-{version}{zip}")
    };
    let mut matching = release.assets.into_iter().filter(|a| a.name == file);
    let asset = matching.next().ok_or(Error::Metadata)?;
    let download = format!("{REPOSITORY}/releases/download/v{version}/{file}");
    if matching.next().is_some()
        || asset.browser_download_url.as_deref() != Some(&download)
        || asset.state.is_some_and(|s| s != "uploaded")
        || asset.size.is_some_and(|s| s.get() > MAX_INSTALLER)
    {
        return Err(Error::Metadata);
    }
    let digest = asset
        .digest
        .map(|raw| {
            raw.strip_prefix("sha256:")
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_ascii_lowercase)
                .ok_or(Error::Metadata)
        })
        .transpose()?;
    let expected = match (installer, release.id, asset.id, asset.size, digest) {
        (true, Some(_), Some(_), Some(size), Some(sha256)) => Some(InstallerManifest {
            schema: 1,
            product: "CodeRim.Windows".into(),
            version: version.to_string(),
            architecture: arch,
            file,
            size: size.get(),
            sha256,
        }),
        _ => None,
    };
    Ok(Some(Candidate {
        version,
        download,
        installer,
        expected,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn release(patch: u16, msi: bool) -> Value {
        let version = Version(2, 1, patch);
        let name = if msi {
            InstallerManifest::filename(version, Architecture::X64)
        } else {
            format!("CodeRim-Windows-{version}-x64.zip")
        };
        json!({"draft":false,"prerelease":false,"id":1,"tag_name":format!("v{version}"),
            "assets":[{"id":2,"name":name,"browser_download_url":format!("{REPOSITORY}/releases/download/v{version}/{name}"),
                "state":"uploaded","size":13,"digest":format!("sha256:{}","5".repeat(64))}]})
    }

    fn lookup(data: Value) -> Result<Candidate> {
        let mut search = Search::default();
        search.push(&serde_json::to_vec(&data).unwrap(), Architecture::X64)?;
        search.finish()
    }

    #[test]
    fn stable_windows_release_requires_an_independent_signature() {
        let mut preview = release(43, true);
        preview["prerelease"] = true.into();
        let candidate = lookup(json!([release(42, true), preview, release(41, false)])).unwrap();
        assert_eq!(candidate.version, Version(2, 1, 42));
        assert!(candidate.signed_metadata_available());
        assert!(
            candidate
                .authenticate(b"{}", b"none", Version::current())
                .is_err()
        );
        let legacy = lookup(json!([release(43, false), release(42, true)])).unwrap();
        assert!(!legacy.installer && !legacy.signed_metadata_available());
        let mut no_digest = release(43, true);
        no_digest["assets"][0]["digest"] = Value::Null;
        assert!(
            !lookup(json!([no_digest]))
                .unwrap()
                .signed_metadata_available()
        );
    }

    #[test]
    fn no_fallback_when_newer_metadata_is_invalid_or_ambiguous() {
        for (field, value) in [
            ("browser_download_url", json!("https://example.invalid")),
            ("digest", json!("invalid")),
            ("state", json!("incomplete")),
            ("size", json!(0)),
            ("size", json!(MAX_INSTALLER + 1)),
        ] {
            let mut newer = release(42, true);
            newer["assets"][0][field] = value;
            assert!(lookup(json!([newer, release(41, true)])).is_err());
        }
        assert!(lookup(json!([release(42, true), release(42, true)])).is_err());
        let mut duplicate = release(42, true);
        let asset = duplicate["assets"][0].clone();
        duplicate["assets"].as_array_mut().unwrap().push(asset);
        assert!(lookup(json!([duplicate])).is_err());
    }

    #[test]
    fn bounded_search_requires_a_terminal_page() {
        let all: Vec<_> = (0..30).map(|v| release(v, true)).collect();
        let page = serde_json::to_vec(&all).unwrap();
        let mut search = Search::default();
        assert!(!search.push(&page, Architecture::X64).unwrap());
        assert_eq!(search.remaining(), MAX_METADATA - page.len());
        assert!(search.finish().is_err());
        let mut search = Search::default();
        assert!(!search.push(&page, Architecture::X64).unwrap());
        assert!(search.push(b"[]", Architecture::X64).unwrap());
        assert_eq!(search.finish().unwrap().version, Version(2, 1, 29));
    }
}

mod previews;
pub use previews::{PreviewCandidate, PreviewSearch};
