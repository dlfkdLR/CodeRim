//! Inspect ZIP and MSIX members in memory. Reconstruct the Apple file trees and
//! compare the Windows inventories, relay adapters and static web inputs.
use super::{
    ARCHES, Checksums, JSON_LIMIT, MAC_RECORD, Snapshot, clean, hash_stream, load, open,
    read_small, sha, source, strict, sums, windows_stem,
};
use crate::{CATALOG, Result};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek, SeekFrom},
    path::Path,
};
use zip::ZipArchive;

#[derive(Default)]
struct Members {
    tree: BTreeMap<String, Value>,
    small: BTreeMap<String, Vec<u8>>,
}

impl Members {
    fn read(dir: &Path, name: &str, prefix: &str, capture: &[&str]) -> Result<Self> {
        let mut zip = ZipArchive::new(open(dir, name)?.0).map_err(|_| "invalid ZIP or MSIX")?;
        ensure!(
            !zip.is_empty()
                && zip.len() <= 16_384
                && !zip.has_duplicate_names()
                && !zip
                    .has_overlapping_entries()
                    .map_err(|_| "invalid archive offsets")?,
            "ambiguous ZIP layout"
        );
        let mut members = Self::default();
        let mut seen = BTreeSet::new();
        let mut dirs = BTreeSet::new();
        let mut parents = BTreeSet::new();
        let mut total = 0;
        for index in 0..zip.len() {
            let file = zip.by_index(index).map_err(|_| "unreadable ZIP member")?;
            let full = file.name().map_err(|_| "invalid ZIP name")?.into_owned();
            let key = full.strip_suffix('/').unwrap_or(&full);
            clean(key)?;
            ensure!(
                seen.insert(key.to_lowercase()) && !file.encrypted(),
                "ambiguous or encrypted ZIP member"
            );
            let size = file.size();
            if file.is_dir() {
                ensure!(!file.is_symlink() && size == 0, "invalid ZIP directory");
                dirs.insert(key.to_owned());
                continue;
            }
            ensure!(
                size <= 512 << 20 && total + size <= 2 << 30,
                "archive expansion limit"
            );
            total += size;
            for (at, _) in key.match_indices('/') {
                parents.insert(key[..at].to_owned());
            }
            let key = key.strip_prefix(prefix).ok_or("unexpected archive root")?;
            let mode = file.unix_mode().unwrap_or_default();
            let linked = file.is_symlink();
            ensure!(
                if linked {
                    prefix == "CodeRim Preview.app/"
                        && key.starts_with("Contents/Frameworks/Sparkle.framework/")
                } else {
                    matches!(mode & 0o170000, 0 | 0o100000)
                },
                "unexpected ZIP entry type"
            );
            let digest = if capture.contains(&key) {
                ensure!(size <= JSON_LIMIT, "oversize archive metadata");
                let mut bytes = Vec::with_capacity(size as usize);
                file.take(size + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| "invalid archive metadata")?;
                ensure!(bytes.len() as u64 == size, "wrong ZIP entry length");
                let digest = sha(&bytes);
                members.small.insert(key.into(), bytes);
                digest
            } else {
                hash_stream(file, size)?.sha256
            };
            let mut record = json!({"size":size, "sha256":digest});
            if linked {
                record["link"] = json!(true);
            } else {
                record["executable"] = json!(mode & 0o111 != 0);
            }
            members.tree.insert(key.into(), record);
        }
        ensure!(
            dirs.is_subset(&parents) && members.small.len() == capture.len(),
            "missing file or extra directory in archive"
        );
        Ok(members)
    }

    fn checksum(&self, name: &str) -> Result<&str> {
        self.tree
            .get(name)
            .and_then(|v| v["sha256"].as_str())
            .ok_or_else(|| "missing required archive member".into())
    }

    fn apple(&self, product: &Value, executable: &str) -> Result<()> {
        ensure!(
            product["appTreeDigest"] == sha(strict::canonical(&json!(self.tree)).as_bytes())
                && self
                    .tree
                    .get(executable)
                    .is_some_and(|v| v["executable"] == true),
            "Apple app tree or executable permission differs"
        );
        Ok(())
    }

    fn wasm(&self, product: &Value, file: &str) -> Result<()> {
        let wasm = self.small.get(file).ok_or("missing WebAssembly module")?;
        ensure!(
            wasm.starts_with(b"\0asm\x01\0\0\0")
                && wasm.len() > 8
                && product["wasmSHA256"] == self.checksum(file)?,
            "WebAssembly header or checksum mismatch"
        );
        Ok(())
    }
}

#[test]
fn apple_requires_executable_mode_even_with_a_matching_tree_digest() {
    use std::{fs::File, io::Write};
    use zip::{System, ZipWriter, write::SimpleFileOptions};

    let dir = tempfile::tempdir().unwrap();
    for (system, mode, executable) in [
        (System::Unix, 0o755, true),
        (System::Unix, 0o644, false),
        (System::Dos, 0o755, false),
    ] {
        let mut zip = ZipWriter::new(File::create(dir.path().join("app.zip")).unwrap());
        let options = SimpleFileOptions::default()
            .system(system)
            .unix_permissions(mode);
        zip.start_file("CodeRimPhone.app/CodeRimPhone", options)
            .unwrap();
        zip.write_all(b"app").unwrap();
        zip.finish().unwrap();

        let app = Members::read(dir.path(), "app.zip", "CodeRimPhone.app/", &[]).unwrap();
        assert_eq!(app.tree["CodeRimPhone"]["executable"], executable);
        let digest = sha(strict::canonical(&json!(app.tree)).as_bytes());
        let product = json!({"appTreeDigest":digest});
        assert_eq!(app.apple(&product, "CodeRimPhone").is_ok(), executable);
    }
}

fn apple_build(version: &str) -> Result<String> {
    let (base, revision) = version
        .split_once("-rust.")
        .ok_or("expected Apple preview version")?;
    let mut components = base.split('.');
    let mut number = 0u64;
    for _ in 0..3 {
        let part: u32 = components
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or("invalid Apple version")?;
        number = number * 100 + u64::from(part);
    }
    ensure!(
        components.next().is_none()
            && !revision.is_empty()
            && revision.bytes().all(|c| c.is_ascii_digit()),
        "invalid Apple version or preview revision"
    );
    Ok(format!("{number}.{revision}"))
}

#[test]
fn apple_build_tracks_the_workspace_preview_revision() {
    for revision in ["1", "2", "113"] {
        let version = format!("2.1.41-rust.{revision}");
        assert_eq!(apple_build(&version).unwrap(), format!("20141.{revision}"));
    }
    for bad in [
        "2.1.41",
        "2.1.41-rust.",
        "2.1.41-rust.v2",
        "2.1.41-preview.2",
    ] {
        assert!(apple_build(bad).is_err());
    }
}

fn apple(dir: &Path, manifest: &Value, current: &Snapshot, stem: &str) -> Result<()> {
    let mac = &manifest["products"]["macOS"];
    let ios = &manifest["products"]["iOS"];
    let build = apple_build(&current.version)?;
    let info = load(dir, MAC_RECORD)?;
    let inputs = info["inputs"]
        .as_object()
        .ok_or("missing Mac build inputs")?;
    let mut pairs = Vec::new();
    for (key, value) in inputs {
        ensure!(
            current
                .inputs
                .get(key)
                .is_some_and(|digest| digest == value),
            "stale Mac build input"
        );
        pairs.push(format!(
            "{}: {}",
            strict::canonical(&json!(key)),
            strict::canonical(value)
        ));
    }
    let input_digest = sha(format!("{{{}}}", pairs.join(", ")).as_bytes());
    ensure!(
        [
            "rust/Cargo.toml",
            "rust/Cargo.lock",
            CATALOG,
            "rust/apps/desktop/src/main.rs"
        ]
        .iter()
        .all(|path| inputs.contains_key(*path))
            && info["inputDigest"] == input_digest
            && mac["inputDigest"] == input_digest
            && mac["inputCount"] == inputs.len()
            && info["baseCommit"] == current.head
            && info["version"] == current.version
            && mac["buildRecord"] == MAC_RECORD
            && info["build"] == build
            && mac["build"] == build
            && ios["build"] == build
            && mac["architectures"] == json!(["aarch64-apple-darwin", "x86_64-apple-darwin"])
            && info["architectures"] == mac["architectures"]
            && ios["target"] == "aarch64-apple-ios",
        "Mac or iOS build metadata differs"
    );
    let zip = format!("{stem}-macOS-universal.zip");
    let dmg = format!("{stem}-macOS-universal.dmg");
    for file in [&zip, &dmg] {
        ensure!(
            mac["inputChecksums"][file] == manifest["files"][format!("macOS/{file}")]["sha256"],
            "Mac archive differs from candidate"
        );
    }
    let app = Members::read(dir, &format!("macOS/{zip}"), "CodeRim Preview.app/", &[])?;
    app.apple(mac, "Contents/MacOS/coderim-desktop")?;
    app.checksum("Contents/Info.plist")?;
    app.checksum("Contents/Helpers/coderim-preview")?;
    ensure!(
        app.checksum("Contents/Resources/providers.json")? == current.inputs[CATALOG],
        "Mac provider catalog"
    );
    let (mut image, len) = open(dir, &format!("macOS/{dmg}"))?;
    let mut signature = [0; 4];
    ensure!(
        len >= 512
            && image.seek(SeekFrom::End(-512)).is_ok()
            && image.read_exact(&mut signature).is_ok()
            && &signature == b"koly",
        "missing UDIF footer"
    );
    let cask = String::from_utf8(read_small(dir, "macOS/coderim-preview.rb", 65536)?)
        .map_err(|_| "invalid local Cask")?;
    let checksum = mac["inputChecksums"][&dmg].as_str().ok_or("DMG checksum")?;
    ensure!(
        cask.lines()
            .any(|s| s.trim() == format!("version \"{}\"", current.version))
            && cask
                .lines()
                .any(|s| s.trim() == format!("sha256 \"{checksum}\"")),
        "Cask version or checksum"
    );
    let app = Members::read(
        dir,
        &format!("iOS/{stem}-iOS-arm64-unsigned.zip"),
        "CodeRimPhone.app/",
        &[],
    )?;
    app.apple(ios, "CodeRimPhone")?;
    app.checksum("Info.plist")?;
    app.checksum("PlugIns/CodeRimLive.appex/CodeRimLive")?;
    Ok(())
}

fn windows(dir: &Path, product: &Value, version: &str) -> Result<()> {
    let numeric = version.split('-').next().ok_or("missing Windows version")?;
    ensure!(
        product["architectures"]
            .as_object()
            .is_some_and(|map| map.len() == 2),
        "Windows architectures"
    );
    for arch in ARCHES {
        let stem = windows_stem(version, arch);
        let record = &product["architectures"][arch];
        ensure!(
            record["architecture"] == arch
                && record["build"] == version
                && record["version"] == numeric,
            "Windows architecture or version mismatch"
        );
        for (kind, ext) in [("portable", "zip"), ("msix", "msix")] {
            let evidence = load(
                dir,
                &format!("evidence/windows/{arch}/{kind}.inventory.json"),
            )?;
            let rows = evidence["files"].as_array().ok_or("Windows files")?;
            ensure!(
                evidence["schema"] == 1
                    && evidence["product"] == "CodeRim"
                    && evidence["architecture"] == arch
                    && evidence["version"] == numeric
                    && rows.len() > 1
                    && record[format!("{kind}Files")] == rows.len(),
                "Windows inventory header mismatch"
            );
            let mut members = Members::read(dir, &format!("windows/{arch}/{stem}.{ext}"), "", &[])?;
            for name in ["CodeRim.exe", "CodeRimCLI.exe", "coderim-claude-bridge.exe"] {
                ensure!(
                    record["binarySHA256"][name] == members.checksum(name)?,
                    "Windows binary checksum mismatch"
                );
            }
            if kind == "msix" {
                members.checksum("AppxManifest.xml")?;
                for name in ["AppxBlockMap.xml", "[Content_Types].xml"] {
                    ensure!(members.tree.remove(name).is_some(), "missing MSIX metadata");
                }
            } else {
                ensure!(
                    record["binarySHA256"]["CodeRim.UpdateWorker.exe"]
                        == members.checksum("CodeRim.UpdateWorker.exe")?,
                    "Windows update worker checksum mismatch"
                );
            }
            for row in rows {
                let key = row["path"].as_str().ok_or("Windows inventory name")?;
                let entry = members
                    .tree
                    .remove(key)
                    .ok_or("missing or duplicate Windows member")?;
                ensure!(
                    row["sha256"] == entry["sha256"] && row["size"] == entry["size"],
                    "Windows inventory content mismatch"
                );
            }
            ensure!(members.tree.is_empty(), "unlisted Windows archive member");
        }
    }
    Ok(())
}

fn relay(dir: &Path, product: &Value, current: &Snapshot, stem: &str) -> Result<()> {
    let members = Members::read(
        dir,
        &format!("relay/{stem}-relay-wasm.zip"),
        "",
        &["SHA256SUMS", "src/relay.wasm"],
    )?;
    let mut expected = Checksums::new();
    for module in [
        "alarms", "apns", "bridge", "http", "module", "relay", "sql", "store", "worker",
    ] {
        let input = current
            .inputs
            .get(&format!("rust/apps/relay/worker/{module}.mjs"))
            .ok_or("missing relay source")?;
        expected.insert(format!("src/{module}.mjs"), input.clone());
    }
    expected.insert(
        "wrangler.toml".into(),
        current
            .inputs
            .get("rust/apps/relay/wrangler.toml")
            .ok_or("missing relay config")?
            .clone(),
    );
    for name in ["THIRD-PARTY-NOTICES.txt", "src/relay.wasm"] {
        expected.insert(name.into(), members.checksum(name)?.into());
    }
    ensure!(
        product["checksumsVerified"] == expected.len()
            && members.tree.len() == expected.len() + 1
            && sums(&members.small["SHA256SUMS"])? == expected,
        "relay checksum inventory differs"
    );
    for (key, digest) in expected {
        ensure!(
            members.checksum(&key)? == digest,
            "relay member differs from checkout"
        );
    }
    members.wasm(product, "src/relay.wasm")
}

fn website(dir: &Path, product: &Value, current: &Snapshot, stem: &str) -> Result<()> {
    let members = Members::read(
        dir,
        &format!("website/{stem}-website.zip"),
        "",
        &[
            "preview-search.wasm",
            "preview.html",
            "preview-en.html",
            "preview-providers.json",
        ],
    )?;
    members.wasm(product, "preview-search.wasm")?;
    let catalog = strict::parse(&members.small["preview-providers.json"])?;
    let providers = catalog["providers"]
        .as_array()
        .ok_or("missing website catalog")?;
    let mut ids = BTreeSet::new();
    let mut paid = 0;
    for row in providers {
        let id = row["id"].as_str().ok_or("missing site service ID")?;
        ensure!(
            !id.is_empty() && ids.insert(id),
            "duplicate website service ID"
        );
        paid += usize::from(row["paid"].as_bool().ok_or("missing site consent flag")?);
    }
    ensure!(
        catalog["version"] == current.version
            && providers.len() == 70
            && product["providers"] == 70
            && paid == 3
            && product["paid"] == paid,
        "website version or catalog mismatch"
    );
    let mut count = 0;
    for (path, checksum) in &current.inputs {
        let Some(key) = path.strip_prefix("website/") else {
            continue;
        };
        if !key.starts_with("assets/") && !source::SITE.contains(&key) {
            continue;
        }
        count += 1;
        if matches!(key, "preview.html" | "preview-en.html") {
            let page =
                std::str::from_utf8(&members.small[key]).map_err(|_| "invalid website page")?;
            let hook = r#"<body class="preview" data-matcher="preview-search.wasm">"#;
            ensure!(
                page.matches(hook).count() == 1
                    && &sha(page.replace(hook, r#"<body class="preview">"#).as_bytes()) == checksum,
                "website page drift"
            );
        } else {
            ensure!(members.checksum(key)? == checksum, "website asset drift");
        }
    }
    ensure!(
        members.tree.len() == count + 1
            && product["files"] == count + 1
            && product["checksumsVerified"] == count,
        "website file count mismatch"
    );
    Ok(())
}

pub(super) fn verify(dir: &Path, manifest: &Value, current: &Snapshot) -> Result<()> {
    let products = &manifest["products"];
    let stem = format!("CodeRim-Preview-{}", current.version);
    apple(dir, manifest, current, &stem)?;
    windows(dir, &products["Windows"], &current.version)?;
    relay(dir, &products["relay"], current, &stem)?;
    website(dir, &products["website"], current, &stem)
}
