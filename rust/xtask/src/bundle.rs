//! Verify an assembled collection from disk. No producer import, archive extraction,
//! native execution, signing, mounting or network access.
mod archive;
mod source;
mod strict;

use crate::Result;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use source::Snapshot;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

const RECORD: &str = "evidence/source.json";
const MAC_RECORD: &str = "evidence/macOS/macos-build.json";
const PRODUCTS: [&str; 5] = ["macOS", "Windows", "iOS", "relay", "website"];
const ARCHES: [&str; 2] = ["x64", "arm64"];
const JSON_LIMIT: u64 = 8 << 20;
type Checksums = BTreeMap<String, String>;

#[derive(Debug, Serialize)]
struct Fingerprint {
    size: u64,
    sha256: String,
}

fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn lower_hex(text: &str) -> bool {
    text.bytes()
        .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

fn clean(name: &str) -> Result<()> {
    ensure!(
        !name
            .chars()
            .any(|c| c.is_control() || c == '\\' || c == ':')
            && !name.split('/').any(|part| matches!(part, "" | "." | "..")),
        "non-relative or ambiguous file name"
    );
    Ok(())
}

// File names supplied by metadata are never used to discover files. Reject links
// at each component inside the selected directory, including intermediate folders.
fn checked_path(root: &Path, name: &str) -> Result<PathBuf> {
    clean(name)?;
    let mut path = root.to_owned();
    for part in name.split('/') {
        path.push(part);
        ensure!(!path.is_symlink(), "unexpected symbolic link");
    }
    Ok(path)
}

fn walk(
    root: &Path,
    relative: &str,
    source: bool,
    visit: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let path = if relative.is_empty() {
        root.to_owned()
    } else {
        checked_path(root, relative)?
    };
    ensure!(
        !path.is_symlink() && relative.split('/').count() <= 80,
        "invalid directory"
    );
    for entry in fs::read_dir(path).map_err(|_| "cannot read directory")? {
        let entry = entry.map_err(|_| "directory entry")?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "non UTF-8 path")?;
        let kind = entry.file_type().map_err(|_| "file type")?;
        if source
            && (name.starts_with('.')
                || (kind.is_dir()
                    && matches!(
                        name.as_str(),
                        "target" | "dist" | "__pycache__" | "node_modules" | "DerivedData" | "obj"
                    )))
        {
            continue;
        }
        clean(&name)?;
        let key = if relative.is_empty() {
            name
        } else {
            format!("{relative}/{name}")
        };
        if kind.is_dir() {
            walk(root, &key, source, visit)?;
        } else {
            ensure!(kind.is_file(), "unexpected link or non-regular entry");
            visit(&key)?;
        }
    }
    Ok(())
}

fn open(root: &Path, name: &str) -> Result<(File, u64)> {
    let path = checked_path(root, name)?;
    ensure!(path.is_file(), "missing or non-regular file");
    let file = File::open(path).map_err(|_| "could not open file")?;
    let len = file.metadata().map_err(|_| "file metadata")?.len();
    Ok((file, len))
}

fn read_small(root: &Path, name: &str, limit: u64) -> Result<Vec<u8>> {
    let (file, size) = open(root, name)?;
    ensure!(size <= limit, "metadata too large");
    let mut data = Vec::with_capacity(size as usize);
    file.take(size + 1)
        .read_to_end(&mut data)
        .map_err(|_| "cannot read metadata")?;
    ensure!(data.len() as u64 == size, "metadata changed while reading");
    Ok(data)
}

fn load(root: &Path, name: &str) -> Result<Value> {
    strict::parse(&read_small(root, name, JSON_LIMIT)?)
}

fn hash_stream(reader: impl Read, size: u64) -> Result<Fingerprint> {
    let mut state = Sha256::new();
    let count = io::copy(&mut reader.take(size.saturating_add(1)), &mut state)
        .map_err(|_| "content read or archive integrity failure")?;
    ensure!(count == size, "length changed while verifying content");
    Ok(Fingerprint {
        size,
        sha256: format!("{:x}", state.finalize()),
    })
}

fn fingerprint(root: &Path, name: &str) -> Result<Fingerprint> {
    let (file, size) = open(root, name)?;
    hash_stream(file, size)
}

fn sums(data: &[u8]) -> Result<Checksums> {
    let mut result = Checksums::new();
    for line in std::str::from_utf8(data)
        .map_err(|_| "invalid SHA256SUMS encoding")?
        .lines()
    {
        let (digest, name) = line.split_once("  ").ok_or("malformed SHA256SUMS")?;
        clean(name)?;
        ensure!(
            digest.len() == 64
                && lower_hex(digest)
                && result.insert(name.into(), digest.into()).is_none(),
            "invalid or duplicate checksum"
        );
    }
    Ok(result)
}

fn windows_stem(version: &str, arch: &str) -> String {
    format!("CodeRim-Rust-Windows-{version}-{arch}-preview")
}

fn paths(version: &str) -> BTreeSet<String> {
    let stem = format!("CodeRim-Preview-{version}");
    let mut names = BTreeSet::from([
        RECORD.into(),
        MAC_RECORD.into(),
        "macOS/coderim-preview.rb".into(),
        format!("macOS/{stem}-macOS-universal.zip"),
        format!("macOS/{stem}-macOS-universal.dmg"),
        format!("iOS/{stem}-iOS-arm64-unsigned.zip"),
        format!("relay/{stem}-relay-wasm.zip"),
        format!("website/{stem}-website.zip"),
    ]);
    for arch in ARCHES {
        let name = windows_stem(version, arch);
        for ext in ["zip", "msix"] {
            names.insert(format!("windows/{arch}/{name}.{ext}"));
        }
        for kind in ["portable", "msix"] {
            names.insert(format!("evidence/windows/{arch}/{kind}.inventory.json"));
        }
    }
    names
}

fn inventory(dir: &Path, manifest: &Value, version: &str) -> Result<usize> {
    let mut expected = paths(version);
    let files = manifest["files"].as_object().ok_or("manifest file table")?;
    ensure!(
        files.len() == expected.len() && files.keys().all(|key| expected.contains(key)),
        "required product archive or evidence missing, renamed or unexpected"
    );
    expected.insert("manifest.json".into());
    let checksums = sums(&read_small(dir, "SHA256SUMS", 65536)?)?;
    ensure!(
        checksums.keys().eq(expected.iter()),
        "checksum inventory differs from manifest"
    );
    let mut actual = BTreeSet::new();
    walk(dir, "", false, &mut |key| {
        actual.insert(key.to_owned());
        Ok(())
    })?;
    expected.insert("SHA256SUMS".into());
    ensure!(
        actual == expected,
        "directory has missing or extra bundle files"
    );
    for (key, checksum) in &checksums {
        let result = fingerprint(dir, key)?;
        ensure!(
            result.size > 0 && &result.sha256 == checksum,
            "SHA256SUMS content mismatch"
        );
        if key != "manifest.json" {
            ensure!(
                files[key] == json!(result),
                "manifest size or checksum mismatch"
            );
        }
    }
    Ok(checksums.len())
}

fn verify_at(root: &Path, dir: &Path, get_head: impl Fn() -> Result<String>) -> Result<()> {
    ensure!(
        !dir.is_symlink() && dir.is_dir(),
        "expected a bundle directory"
    );
    let manifest = load(dir, "manifest.json")?;
    let version = source::version(root)?;
    ensure!(
        manifest["format"] == 1
            && manifest["version"] == version
            && manifest["product"] == "CodeRim Rust Preview"
            && manifest["hash"] == "SHA-256",
        "invalid manifest header or workspace version"
    );
    let files = inventory(dir, &manifest, &version)?;
    let products = &manifest["products"];
    ensure!(
        products
            .as_object()
            .is_some_and(|map| map.len() == PRODUCTS.len())
            && PRODUCTS
                .iter()
                .all(|key| products[*key]["version"] == version),
        "expected five matching product versions"
    );

    let current = Snapshot::capture(root, get_head()?)?;
    let header = &manifest["source"];
    ensure!(
        current.version == version
            && header["record"] == RECORD
            && header["gitHead"] == current.head
            && header["sourceDigest"] == current.digest
            && header["inputCount"] == current.inputs.len(),
        "manifest source summary differs from checkout"
    );
    ensure!(
        load(dir, RECORD)? == current.record(),
        "source.json differs from checkout"
    );
    archive::verify(dir, &manifest, &current)?;
    ensure!(
        Snapshot::capture(root, get_head()?)? == current,
        "checkout changed during verification"
    );
    // A publisher can still be writing while archive members are streamed.
    // Reconcile against the original manifest, even if SHA256SUMS was replaced.
    ensure!(
        load(dir, "manifest.json")? == manifest,
        "manifest changed during verification"
    );
    inventory(dir, &manifest, &version)?;
    println!(
        "Verified {files} files including manifest.json · {} source inputs · five products at {version}",
        current.inputs.len()
    );
    println!("Local consistency only. Signing, installation and deployment are separate checks.");
    Ok(())
}

pub(super) fn check_inputs(root: &Path) -> Result<()> {
    let count = source::check_selection(root)?;
    println!("Builder and verifier agree on {count} package inputs");
    Ok(())
}

pub(super) fn verify(root: &Path, dir: &Path) -> Result<()> {
    verify_at(root, dir, || source::head(root))
}

#[cfg(test)]
mod tests;
