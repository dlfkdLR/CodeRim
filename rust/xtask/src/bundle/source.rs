//! Independent input discovery. Cover uncommitted files as well as Git's HEAD.
//! Keep this selection aligned with the format-1 scope of compat/packages.py.
use super::{Checksums, fingerprint, read_small, sha, strict, walk};
use crate::{CATALOG, Result};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path, process::Command};

pub(super) const SITE: &[&str] = &[
    "preview.html",
    "preview-en.html",
    "preview-providers.json",
    "index.html",
    "app.js",
    "styles.css",
    "providers.js",
    "terminal-examples.js",
    "preview.js",
    "preview.css",
    "robots.txt",
    "sitemap.xml",
    "vercel.json",
];
pub(super) const STATIC: &[&str] = &[
    "Config/RustPreview.env",
    "rust/Cargo.toml",
    "rust/Cargo.lock",
    "rust/rust-toolchain.toml",
    "rust/dependencies.csv",
    "rust/apps/site/resources/page.html",
    "website/scripts/test-language.py",
    "rust/dependencies.py",
    "rust/crates/mobile/README.md",
    "rust/crates/providers/README.md",
    "Scripts/verify_rust.py",
    "Scripts/validate_docs.py",
    "Tests/Scripts/companion_cli_tests.py",
    "Tests/Scripts/rust_validation_tests.py",
    "Windows/tests/cli_regression_tests.py",
    "Windows/src/CodeRim.Core/Services/InstallerUpdates.cs",
    "Windows/src/CodeRim.Core/Services/UsageRepository.cs",
    "Sources/CodeRimShared/CompanionProviderID.swift",
    "website/scripts/sync-providers.py",
    "LICENSE",
    "NOTICE",
    "Assets/AppIcon.icns",
    "Sources/CodeRim/Resources/ThirdPartyLicenses/CodexBar.txt",
    "Windows/src/CodeRim.Windows/Assets/CodeRim.ico",
    "Windows/Scripts/coderim.cmd",
    "Windows/src/CodeRim.Core/Resources/pricing.json",
    "Windows/src/CodeRim.Core/Resources/providers.json",
    "Windows/Installer/Store/AppxManifest.template.xml",
    "Windows/Installer/Store/store-identity.json",
    "iOS/CodeRimMobile/PrivacyInfo.xcprivacy",
];
pub(super) const TREES: &[&str] = &[
    "rust/apps",
    "rust/crates",
    "rust/platform",
    "rust/apple",
    "rust/compat",
    "rust/xtask",
    "MobileRelay/test",
    "MobileRelay/src",
];
pub(super) const RESOURCES: &[&str] = &[
    "Assets/GlyphOutlines",
    "website/assets",
    "Tests/Fixtures",
    "Windows/src/CodeRim.Windows/Assets/ProviderLogos",
    "Windows/Installer/Store/Assets",
    "Sources/CodeRim/Resources/ProviderLogos",
    "iOS/CodeRimMobile/Assets.xcassets",
];

pub(super) fn head(root: &Path) -> Result<String> {
    let output = Command::new("git")
        .args(["rev-parse", "--verify", "HEAD"])
        .current_dir(root)
        .output()
        .map_err(|_| "could not start git")?;
    let head = std::str::from_utf8(&output.stdout)
        .map_err(|_| "invalid git HEAD")?
        .trim();
    ensure!(
        output.status.success() && matches!(head.len(), 40 | 64) && super::lower_hex(head),
        "missing git HEAD"
    );
    Ok(head.to_owned())
}

fn selected(tree: &str, key: &str) -> bool {
    let extension = Path::new(key)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if RESOURCES.contains(&tree) {
        matches!(
            extension,
            "png" | "svg" | "json" | "pdf" | "webp" | "avif" | "jpg" | "txt"
        )
    } else if matches!(extension, "json" | "jsonl") {
        key.split('/')
            .any(|part| matches!(part, "fixtures" | "resources" | "clients" | "test"))
            || (tree == "rust/compat"
                && (key.starts_with("rust/compat/baseline/macos/inputs/")
                    || matches!(
                        key.rsplit('/').next(),
                        Some("cli.json" | "snapshot.json" | "usage-today.json")
                    )))
    } else {
        matches!(
            extension,
            "rs" | "toml"
                | "py"
                | "swift"
                | "strings"
                | "command"
                | "modulemap"
                | "h"
                | "sh"
                | "ps1"
                | "manifest"
                | "wxs"
                | "cs"
                | "csproj"
                | "mjs"
                | "sql"
                | "xml"
        )
    }
}

fn paths(root: &Path) -> Result<BTreeSet<String>> {
    let mut paths: BTreeSet<_> = STATIC
        .iter()
        .map(|s| s.to_string())
        .chain(SITE.iter().map(|name| format!("website/{name}")))
        .collect();
    for tree in TREES.iter().chain(RESOURCES) {
        walk(root, tree, true, &mut |key| {
            if selected(tree, key) {
                paths.insert(key.to_owned());
            }
            Ok(())
        })?;
    }
    ensure!(
        paths.contains(CATALOG) && paths.contains("rust/apps/desktop/src/main.rs"),
        "missing catalog or desktop input"
    );
    Ok(paths)
}

pub(super) fn version(root: &Path) -> Result<String> {
    let text = String::from_utf8(read_small(root, "rust/Cargo.toml", 1 << 20)?)
        .map_err(|_| "workspace manifest")?;
    let versions: Vec<_> = text
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            if key.trim() != "version" {
                return None;
            }
            value.trim().strip_prefix('"')?.strip_suffix('"')
        })
        .collect();
    ensure!(versions.len() == 1, "workspace version count");
    let (base, suffix) = versions[0]
        .split_once("-rust.")
        .ok_or("expected preview version")?;
    ensure!(
        base.split('.').count() == 3
            && base.split('.').chain([suffix]).all(|n| !n.is_empty()
                && n.bytes().all(|c| c.is_ascii_digit())
                && n.parse::<u32>().is_ok()),
        "invalid workspace version"
    );
    Ok(versions[0].into())
}

#[derive(Debug, PartialEq)]
pub(super) struct Snapshot {
    pub version: String,
    pub head: String,
    pub digest: String,
    pub inputs: Checksums,
}

impl Snapshot {
    pub(super) fn capture(root: &Path, head: String) -> Result<Self> {
        let mut inputs = Checksums::new();
        for name in paths(root)? {
            let item = fingerprint(root, &name)?;
            inputs.insert(name, item.sha256);
        }
        let mut result = Self {
            version: version(root)?,
            head,
            inputs,
            digest: String::new(),
        };
        result.digest = sha(strict::canonical(&result.payload()).as_bytes());
        Ok(result)
    }

    fn payload(&self) -> Value {
        json!({"format":1, "gitHead":self.head, "version":self.version, "inputs":self.inputs})
    }

    pub(super) fn record(&self) -> Value {
        let mut value = self.payload();
        value["sourceDigest"] = json!(self.digest);
        value
    }
}

/// The independent archive verifier must agree with the producer about all
/// inputs, including validation code and shared fixtures. Compare both lists
/// before the expensive build. Bundle verification itself calls no Python.
pub(super) fn check_selection(root: &Path) -> Result<usize> {
    let output = Command::new(crate::PYTHON)
        .current_dir(root.join("rust/compat"))
        .args([
            "-B",
            "-c",
            "import json, packages as p; print(json.dumps(p.source_paths(p.ROOT)))",
        ])
        .output()
        .map_err(|_| "could not start the package input check")?;
    ensure!(output.status.success(), "could not list package inputs");
    let names: Vec<String> =
        serde_json::from_slice(&output.stdout).map_err(|_| "invalid package builder input list")?;
    let actual = paths(root)?;
    let planned: BTreeSet<_> = names.iter().cloned().collect();
    ensure!(
        planned.len() == names.len(),
        "duplicate package builder input"
    );
    ensure!(
        planned == actual,
        "package input mismatch (builder only {}, verifier only {})",
        planned.difference(&actual).count(),
        actual.difference(&planned).count()
    );
    Ok(actual.len())
}

#[test]
fn real_checkout_matches_the_package_builders_input_scope() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    check_selection(root).unwrap();
}

#[test]
fn inputs_include_reference_data_but_exclude_benchmark_results() {
    for (tree, path) in [
        (
            "rust/compat",
            "rust/compat/baseline/macos/inputs/codex/input.jsonl",
        ),
        ("Tests/Fixtures", "Tests/Fixtures/Expected.json"),
        ("MobileRelay/test", "MobileRelay/test/routes.test.mjs"),
    ] {
        assert!(TREES.contains(&tree) || RESOURCES.contains(&tree));
        assert!(selected(tree, path));
    }
    assert!(!selected(
        "rust/compat",
        "rust/compat/baseline/macos/panel-idle.json"
    ));
}
