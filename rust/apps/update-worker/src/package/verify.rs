//! Verify bytes and installer sources again on the handoff to WiX/MakeAppx.
//! Passing this comparison never grants an installation authorization.
use super::{
    Architecture, BINARIES, BuildResult, Channel, Inventory, MAX_FILE, Path, Version, bounded,
    check_pe, fingerprint, fs, json, layout, plain, repository, target_architecture, verify_zip,
};
use coderim_update_worker::preview;
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Build {
    channel: String,
    target: String,
    architecture: Architecture,
    version: String,
    build: String,
    package_stem: String,
    product_code: String,
    gui_sha256: String,
    worker_sha256: String,
    publisher_verified: bool,
}

fn require(same: bool, message: &'static str) -> BuildResult<()> {
    if !same {
        return Err(message.into());
    }
    Ok(())
}

fn verify_set(root: &Path, build: &Build, name: &str) -> BuildResult<Inventory> {
    let files = Inventory::read(&root.join(format!("{name}.inventory.json")))?;
    require(
        files.version == build.version && files.architecture == build.architecture,
        "Cross-architecture or version mismatch",
    )?;
    files.verify_windows(&root.join(name))?;
    Ok(files)
}

fn same_as_repo(
    root: &Path,
    expected: &mut BTreeSet<String>,
    name: &str,
    source: &Path,
) -> BuildResult<()> {
    expected.insert(name.to_owned());
    require(
        fingerprint(&root.join(name))? == fingerprint(source)?,
        "Changed resource",
    )
}

fn names(files: &Inventory) -> BTreeSet<String> {
    files.files.iter().map(|entry| entry.path.clone()).collect()
}

pub(super) fn verify(root: &Path) -> BuildResult<()> {
    plain(root, true)?;
    let build: Build = serde_json::from_slice(&bounded(&root.join("build.json"), 4096)?)?;
    let arch = target_architecture(&build.target)?;
    let repo = repository();
    let windows = repo.join("Windows");
    let store = windows.join("Installer/Store");
    let (channel, alias, product, template) = match build.channel.as_str() {
        "preview" => (
            Channel::Preview,
            "bin/coderim-preview.cmd",
            "CodeRim.Windows.RustPreview",
            repo.join("rust/platform/windows/packaging/Preview.wxs"),
        ),
        "migration-lab" => (
            Channel::MigrationLab,
            "bin/coderim.cmd",
            "CodeRim.Windows",
            windows.join("Installer/Package.wxs"),
        ),
        _ => return Err("Unknown package channel".into()),
    };
    require(
        arch == build.architecture
            && build.version == Version::current().to_string()
            && build.build == env!("CARGO_PKG_VERSION")
            && !build.publisher_verified
            && build.product_code == layout::product_code(channel, arch)
            && build.package_stem
                == format!(
                    "CodeRim-Rust-Windows-{}-{}-{}",
                    build.build,
                    arch.name(),
                    channel.name()
                ),
        "Invalid package descriptor",
    )?;
    let portable = root.join("portable");
    let files = verify_set(root, &build, "portable")?;
    let msi = verify_set(root, &build, "msi")?;
    let msix = verify_set(root, &build, "msix")?;
    let mut expected = BTreeSet::new();
    for (_, name) in BINARIES {
        expected.insert(name.to_owned());
        let exe = bounded(&portable.join(name), MAX_FILE)?;
        check_pe(
            &exe,
            arch,
            name == "CodeRim.exe",
            matches!(name, "CodeRim.exe" | "CodeRim.UpdateWorker.exe"),
        )?;
    }
    let gui = fingerprint(&portable.join("CodeRim.exe"))?;
    let worker = fingerprint(&portable.join("CodeRim.UpdateWorker.exe"))?;
    let bootstrap = serde_json::to_vec(&json!({
        "version":build.version, "guiSha256":gui, "workerSha256":worker
    }))?;
    require(
        gui == build.gui_sha256
            && worker == build.worker_sha256
            && bounded(&portable.join("CodeRim.bootstrap.json"), 4096)? == bootstrap,
        "Bootstrap fingerprint mismatch",
    )?;
    expected.insert("CodeRim.bootstrap.json".into());
    expected.insert("THIRD-PARTY-NOTICES.txt".into());
    let notices = bounded(&portable.join("THIRD-PARTY-NOTICES.txt"), 64 * 1024 * 1024)?;
    require(
        notices.starts_with(format!("CodeRim Rust · Windows · {}\n", build.target).as_bytes())
            && notices.windows(17).any(|s| s == b"https://crates.io"),
        "Missing third-party notices",
    )?;
    same_as_repo(
        &portable,
        &mut expected,
        alias,
        &windows.join("Scripts/coderim.cmd"),
    )?;
    for file in ["LICENSE", "NOTICE"] {
        same_as_repo(&portable, &mut expected, file, &repo.join(file))?;
    }
    for item in ["Resources/pricing.json", "Resources/providers.json"] {
        same_as_repo(
            &portable,
            &mut expected,
            item,
            &windows.join("src/CodeRim.Core").join(item),
        )?;
    }
    let assets = windows.join("src/CodeRim.Windows/Assets");
    same_as_repo(
        &portable,
        &mut expected,
        "Assets/CodeRim.ico",
        &assets.join("CodeRim.ico"),
    )?;
    for entry in fs::read_dir(assets.join("ProviderLogos"))? {
        let path = entry?.path();
        if matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("svg" | "png")
        ) {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("Bad logo name")?;
            same_as_repo(
                &portable,
                &mut expected,
                &format!("Assets/ProviderLogos/{name}"),
                &path,
            )?;
        }
    }
    require(
        names(&files) == expected,
        "Unexpected file in portable package",
    )?;
    for entry in &files.files {
        require(msi.files.contains(entry), "Portable and MSI bytes differ")?;
        if entry.path != alias
            && !matches!(
                entry.path.as_str(),
                "CodeRim.UpdateWorker.exe" | "CodeRim.bootstrap.json"
            )
        {
            require(
                msix.files.contains(entry),
                "Portable and Store bytes differ",
            )?;
        }
    }
    let marker = serde_json::to_vec(&json!({
        "product":product, "version":build.version, "architecture":arch, "format":"msi"
    }))?;
    let mut msi_names = expected.clone();
    msi_names.insert("CodeRim.install.json".into());
    require(
        names(&msi) == msi_names
            && bounded(&root.join("msi/CodeRim.install.json"), 4096)? == marker
            && fingerprint(&template)? == fingerprint(&root.join("Package.wxs"))?
            && bounded(&root.join("Payload.wxs"), 8 * 1024 * 1024)?
                == layout::wix_payload(&msi, channel)?.as_bytes(),
        "MSI descriptor differs from the reviewed template",
    )?;
    if channel == Channel::Preview {
        let expected = preview::Identity {
            build: preview::Build::current()?,
            product_code: format!("{{{}}}", build.product_code),
            architecture: arch,
            inventory_sha256: fingerprint(&root.join("msi.inventory.json"))?,
        };
        preview::verify_installation(&root.join("msi"), &expected)?;
    }
    for excluded in [alias, "CodeRim.UpdateWorker.exe", "CodeRim.bootstrap.json"] {
        expected.remove(excluded);
    }
    expected.insert("AppxManifest.xml".into());
    for entry in fs::read_dir(store.join("Assets"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "png") {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("Bad Store asset name")?;
            same_as_repo(
                &root.join("msix"),
                &mut expected,
                &format!("Assets/{name}"),
                &path,
            )?;
        }
    }
    require(
        names(&msix) == expected
            && bounded(&root.join("msix/AppxManifest.xml"), 65536)?
                == layout::store_manifest(&store, arch, channel)?.as_bytes(),
        "Unexpected Store package contents",
    )?;
    let file = format!("{}.zip", build.package_stem);
    let archive = root.join(&file);
    verify_zip(&archive, &files)?;
    require(
        bounded(&archive.with_extension("zip.sha256"), 1024)?
            == format!("{}  {file}\n", fingerprint(&archive)?).as_bytes(),
        "ZIP checksum sidecar mismatch",
    )
}
