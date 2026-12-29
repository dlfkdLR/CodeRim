//! A prerelease can identify only a preview MSI. Every declared asset has
//! its own canonical repository URL. The signed document binds the MSI and
//! its installed file inventory.
use super::{
    Architecture, Error, MAX_INSTALLER, MAX_METADATA, PAGES, PER_PAGE, REPOSITORY, Release, Result,
};
use crate::{
    preview::{Authorization, Build},
    valid_lower_hex,
};
use std::collections::BTreeSet;

#[derive(Debug)]
pub struct PreviewCandidate {
    pub build: Build,
    pub download: String,
    arch: Architecture,
    size: u64,
    sha256: String,
}

impl PreviewCandidate {
    pub fn authenticate(&self, raw: &[u8], signature: &[u8]) -> Result<Authorization> {
        let auth = Authorization::verify(raw, signature, self.arch, Build::current()?)?;
        if auth.identity().build != self.build
            || auth.size() != self.size
            || auth.sha256() != self.sha256
        {
            return Err(Error::Integrity);
        }
        Ok(auth)
    }
}

#[derive(Default)]
pub struct PreviewSearch {
    page: usize,
    total: usize,
    builds: BTreeSet<Build>,
    newest: Option<PreviewCandidate>,
    done: bool,
}

impl PreviewSearch {
    pub fn remaining(&self) -> usize {
        MAX_METADATA.saturating_sub(self.total)
    }

    pub fn push(&mut self, bytes: &[u8], arch: Architecture) -> Result<bool> {
        if self.done || self.page >= PAGES || bytes.len() > self.remaining() {
            return Err(Error::Size);
        }
        let page: Vec<Release> = serde_json::from_slice(bytes).map_err(|_| Error::Metadata)?;
        if page.len() > PER_PAGE {
            return Err(Error::Size);
        }
        self.page += 1;
        self.total += bytes.len();
        self.done = page.len() < PER_PAGE;
        for release in page {
            if release.draft || !release.prerelease {
                continue;
            }
            let suffix = format!("-{}-preview-Setup.msi", arch.name());
            if !release.assets.iter().any(|item| {
                item.name.starts_with("CodeRim-Rust-Windows-") && item.name.ends_with(&suffix)
            }) {
                continue;
            }
            let build = release
                .tag_name
                .as_deref()
                .and_then(|s| s.strip_prefix('v'))
                .ok_or(Error::Version)?
                .parse::<Build>()?;
            if !self.builds.insert(build) || release.id.is_none() {
                return Err(Error::Metadata);
            }
            let file = build.filename(arch);
            let download = format!("{REPOSITORY}/releases/download/v{build}/{file}");
            let require = |suffix: &str, limit: u64| {
                let name = format!("{file}{suffix}");
                let mut matches = release.assets.iter().filter(|a| a.name == name);
                let entry = matches.next().ok_or(Error::Metadata)?;
                let expected = format!("{download}{suffix}");
                let size = entry.size.ok_or(Error::Size)?.get();
                if matches.next().is_some()
                    || entry.id.is_none()
                    || entry.state.as_deref() != Some("uploaded")
                    || entry.browser_download_url.as_deref() != Some(&expected)
                    || size > limit
                {
                    return Err(Error::Metadata);
                }
                Ok((entry, size))
            };
            let (entry, size) = require("", MAX_INSTALLER)?;
            require(".manifest.json", 4096)?;
            require(".manifest.sig", 128)?;
            let sha256 = entry
                .digest
                .as_deref()
                .and_then(|s| s.strip_prefix("sha256:"))
                .filter(|s| valid_lower_hex(s, 64))
                .ok_or(Error::Metadata)?
                .to_owned();
            if self.newest.as_ref().is_none_or(|old| old.build < build) {
                self.newest = Some(PreviewCandidate {
                    build,
                    download,
                    arch,
                    size,
                    sha256,
                });
            }
        }
        Ok(self.done)
    }

    pub fn finish(self) -> Result<Option<PreviewCandidate>> {
        if self.done {
            Ok(self.newest)
        } else {
            Err(Error::Size)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn release(revision: u8, arch: Architecture) -> Value {
        let build = format!("2.1.42-rust.{revision}").parse::<Build>().unwrap();
        let file = build.filename(arch);
        let items = ["", ".manifest.json", ".manifest.sig"]
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                json!({"name":format!("{file}{s}"),"id":i+1,"state":"uploaded","size":7,
                "browser_download_url":format!("{REPOSITORY}/releases/download/v{build}/{file}{s}"),
                "digest":format!("sha256:{}","a".repeat(64))})
            })
            .collect::<Vec<_>>();
        json!({"id":1,"draft":false,"prerelease":true,"tag_name":format!("v{build}"),"assets":items})
    }

    fn lookup(value: Value) -> Result<Option<PreviewCandidate>> {
        let mut search = PreviewSearch::default();
        search.push(&serde_json::to_vec(&value).unwrap(), Architecture::X64)?;
        search.finish()
    }

    #[test]
    fn discovery_keeps_architecture_and_channel_separate() {
        let mut stable = release(5, Architecture::X64);
        stable["prerelease"] = false.into();
        let arm = release(6, Architecture::Arm64);
        assert!(lookup(json!([stable, arm])).unwrap().is_none());
        let candidate = lookup(json!([
            release(3, Architecture::X64),
            arm,
            stable,
            release(1, Architecture::X64)
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(candidate.build.to_string(), "2.1.42-rust.3");
        assert!(candidate.authenticate(b"{}", b"not-signed").is_err());
    }

    #[test]
    fn incomplete_or_ambiguous_new_preview_is_not_downgraded() {
        let item = release(4, Architecture::X64);
        for field in ["browser_download_url", "state", "digest"] {
            let mut changed = item.clone();
            changed["assets"][0][field] = "unknown".into();
            assert!(lookup(json!([changed, release(3, Architecture::X64)])).is_err());
        }
        for i in 0..3 {
            let mut broken = item.clone();
            broken["assets"].as_array_mut().unwrap().remove(i);
            if i == 0 {
                assert!(lookup(json!([broken])).unwrap().is_none());
            } else {
                assert!(lookup(json!([broken])).is_err());
            }
        }
        assert!(lookup(json!([item, item])).is_err());
        let mut search = PreviewSearch::default();
        let data = serde_json::to_vec(&vec![release(2, Architecture::Arm64); PER_PAGE]).unwrap();
        for _ in 0..PAGES {
            assert!(!search.push(&data, Architecture::X64).unwrap());
        }
        assert!(search.finish().is_err());
    }
}
