//! Include third-party notices and licenses from the resolved Cargo packages
//! for the target triple. Never publish absolute paths from cargo metadata.
use super::{BuildResult, Path};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    process::Command,
};

#[derive(Deserialize)]
struct Graph {
    packages: Vec<Package>,
    resolve: Resolution,
}
#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    version: String,
    manifest_path: String,
    source: Option<String>,
    license: Option<String>,
    repository: Option<String>,
}
#[derive(Deserialize)]
struct Resolution {
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
struct Node {
    id: String,
    deps: Vec<Dependency>,
}
#[derive(Deserialize)]
struct Dependency {
    pkg: String,
    dep_kinds: Vec<Kind>,
}
#[derive(Deserialize)]
struct Kind {
    kind: Option<String>,
}

fn append_texts(output: &mut String, package: &Package) -> BuildResult<bool> {
    let root = Path::new(&package.manifest_path)
        .parent()
        .ok_or("Package has no directory")?;
    let mut paths = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let license = ["license", "licence", "unlicense", "copying"]
            .iter()
            .any(|prefix| name.starts_with(prefix));
        if license || name.starts_with("notice") || name.starts_with("copyright") {
            paths.push((entry.path(), license));
        }
    }
    paths.sort();
    let mut included = false;
    for (path, license) in paths {
        let bytes = coderim_update_worker::bounded(&path, 2 * 1024 * 1024)?;
        let text = String::from_utf8(bytes)?;
        included |= license && !text.trim().is_empty();
        output.push('\n');
        output.push_str(&text);
        output.push('\n');
    }
    Ok(included)
}

fn append_licenses(output: &mut String, p: &Package, packages: &[Package]) -> BuildResult<()> {
    if append_texts(output, p)? {
        return Ok(());
    }
    // winapi publishes each GNU import archive without the license files.
    // Only reuse the locked parent crate from the same upstream project.
    if matches!(
        p.name.as_str(),
        "winapi-x86_64-pc-windows-gnu" | "winapi-i686-pc-windows-gnu"
    ) && p.repository.as_deref() == Some("https://github.com/retep998/winapi-rs")
        && let Some(parent) = packages.iter().find(|candidate| {
            candidate.name == "winapi"
                && candidate.repository == p.repository
                && candidate.license == p.license
                && candidate.source == p.source
        })
        && append_texts(output, parent)?
    {
        return Ok(());
    }
    Err(format!("Missing license text for {} {}", p.name, p.version).into())
}

pub(super) fn collect(workspace: &Path, target: &str) -> BuildResult<String> {
    let result = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(workspace)
        .args([
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            target,
        ])
        .output()?;
    if !result.status.success() {
        return Err("Cannot resolve target licenses. Fetch the locked target dependencies before packaging.".into());
    }
    let graph: Graph = serde_json::from_slice(&result.stdout)?;
    let edges = graph
        .resolve
        .nodes
        .into_iter()
        .map(|n| (n.id, n.deps))
        .collect::<BTreeMap<_, _>>();
    let mut pending: Vec<_> = graph
        .packages
        .iter()
        .filter(|p| {
            matches!(
                p.name.as_str(),
                "coderim-desktop"
                    | "coderim-cli"
                    | "coderim-claude-bridge"
                    | "coderim-update-worker"
            )
        })
        .map(|p| p.id.as_str())
        .collect();
    if pending.len() != 4 {
        return Err("Windows executable dependency graph is incomplete".into());
    }
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        for dependency in edges.get(id).ok_or("Missing dependency graph node")? {
            if dependency.dep_kinds.iter().any(|k| k.kind.is_none()) {
                pending.push(&dependency.pkg);
            }
        }
    }
    let mut packages = graph
        .packages
        .iter()
        .filter(|p| p.source.is_some() && visited.contains(p.id.as_str()))
        .collect::<Vec<_>>();
    packages.sort_by_key(|p| (&p.name, &p.version));
    let mut output = format!("CodeRim Rust · Windows · {target}\n\n");
    for p in packages {
        let license = p
            .license
            .as_deref()
            .ok_or("Cargo package has no declared license")?;
        output.push_str(&format!(
            "\n{} {} · {}\nhttps://crates.io/crates/{}/{}\n",
            p.name, p.version, license, p.name, p.version
        ));
        append_licenses(&mut output, p, &graph.packages)?;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str, root: &Path) -> Package {
        Package {
            id: name.into(),
            name: name.into(),
            version: "0.4.0".into(),
            manifest_path: root.join("Cargo.toml").to_str().unwrap().into(),
            source: Some("registry+fixture".into()),
            license: Some("MIT/Apache-2.0".into()),
            repository: Some("https://github.com/retep998/winapi-rs".into()),
        }
    }

    #[test]
    fn winapi_import_archives_use_both_upstream_texts() {
        let root = tempfile::tempdir().unwrap();
        let archive = tempfile::tempdir().unwrap();
        fs::write(root.path().join("LICENSE-APACHE"), "Apache text").unwrap();
        fs::write(root.path().join("LICENSE-MIT"), "MIT text").unwrap();
        let packages = [package("winapi", root.path())];
        for arch in ["x86_64", "i686"] {
            let mut p = package(&format!("winapi-{arch}-pc-windows-gnu"), archive.path());
            let mut out = String::new();
            append_licenses(&mut out, &p, &packages).unwrap();
            assert_eq!(out, "\nApache text\n\nMIT text\n");
            p.license = Some("BSD-2-Clause".into());
            assert!(append_licenses(&mut out, &p, &packages).is_err());
        }
    }

    #[test]
    fn missing_or_empty_licenses_cannot_ship_even_with_a_notice() {
        let root = tempfile::tempdir().unwrap();
        let p = package("other", root.path());
        fs::write(root.path().join("NOTICE"), "fixture notice").unwrap();
        fs::write(root.path().join("LICENSE"), "  \n").unwrap();
        assert!(append_licenses(&mut String::new(), &p, &[]).is_err());
        fs::write(root.path().join("UNLICENSE"), "Unlicense text").unwrap();
        let mut output = String::new();
        append_licenses(&mut output, &p, &[]).unwrap();
        assert!(output.contains("fixture notice") && output.contains("Unlicense text"));
    }
}
