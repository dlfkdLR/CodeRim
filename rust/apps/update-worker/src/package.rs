//! Host-only packager. Build into a fresh directory, verify all three layouts
//! and the ZIP, then publish that directory atomically. MSI and MSIX compilers
//! on Windows consume the same verified layouts without harvesting user files.
#![forbid(unsafe_code)]

#[path = "package/layout.rs"]
mod layout;
#[path = "package/notices.rs"]
mod notices;
#[path = "package/verify.rs"]
mod verify;

use coderim_update_worker::{
    Architecture, Inventory, MAX_FILE, Version, bounded, digest, open_regular, plain, validate_path,
};
use serde_json::json;
use std::{
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::ExitCode,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

type BuildResult<T> = Result<T, Box<dyn std::error::Error>>;
const BINARIES: [(&str, &str); 4] = [
    ("coderim-desktop.exe", "CodeRim.exe"),
    ("coderim-preview.exe", "CodeRimCLI.exe"),
    ("coderim-claude-bridge.exe", "coderim-claude-bridge.exe"),
    ("coderim-update-worker.exe", "CodeRim.UpdateWorker.exe"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Channel {
    Preview,
    MigrationLab,
}
impl Channel {
    fn name(self) -> &'static str {
        match self {
            Self::Preview => "preview",
            Self::MigrationLab => "migration-lab",
        }
    }
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap()
        .to_owned()
}

fn target_architecture(triple: &str) -> BuildResult<Architecture> {
    match triple {
        "x86_64-pc-windows-msvc" | "x86_64-pc-windows-gnullvm" => Ok(Architecture::X64),
        "aarch64-pc-windows-msvc" | "aarch64-pc-windows-gnullvm" => Ok(Architecture::Arm64),
        _ => Err("Expected an x64 or ARM64 Windows target triple".into()),
    }
}

fn check_pe(bytes: &[u8], arch: Architecture, graphical: bool, resources: bool) -> BuildResult<()> {
    let dos = bytes.get(..64).ok_or("Missing DOS header")?;
    let offset = u32::from_le_bytes(dos[60..64].try_into()?) as usize;
    let header = bytes
        .get(offset..)
        .and_then(|tail| tail.get(..24 + 136))
        .ok_or("Missing PE header")?;
    let machine = match arch {
        Architecture::X64 => 0x8664,
        Architecture::Arm64 => 0xaa64,
    };
    let subsystem = if graphical { 2 } else { 3 };
    if &dos[..2] != b"MZ"
        || &header[..4] != b"PE\0\0"
        || u16::from_le_bytes(header[4..6].try_into()?) != machine
        || u16::from_le_bytes(header[24..26].try_into()?) != 0x20b
        || u16::from_le_bytes(header[92..94].try_into()?) != subsystem
    {
        return Err("Incorrect Windows architecture or PE subsystem".into());
    }
    // Require a nonempty resources directory and our native DPI declaration.
    if resources
        && (u32::from_le_bytes(header[156..160].try_into()?) == 0
            || !bytes
                .windows(b"PerMonitorV2".len())
                .any(|part| part == b"PerMonitorV2"))
    {
        return Err("Missing CodeRim Windows resources".into());
    }
    Ok(())
}

fn copy(source: &Path, destination: &Path) -> BuildResult<()> {
    plain(source, false)?;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut input = open_regular(source, MAX_FILE)?;
    let mut output = File::create_new(destination)?;
    if io::copy(&mut input, &mut output)? != input.metadata()?.len() {
        return Err("Resource size changed during staging".into());
    }
    Ok(())
}

fn copy_assets(source: &Path, output: &Path, allowed: &[&str]) -> BuildResult<()> {
    plain(source, true)?;
    let mut copied = 0;
    for item in fs::read_dir(source)? {
        let item = item?;
        let path = item.path();
        if !path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| allowed.contains(&ext))
        {
            continue;
        }
        let name = item.file_name();
        validate_path(name.to_str().ok_or("Invalid asset name")?)?;
        copy(&path, &output.join(name))?;
        copied += 1;
    }
    if copied == 0 {
        return Err("Missing Windows assets".into());
    }
    Ok(())
}

fn fingerprint(path: &Path) -> BuildResult<String> {
    let file = open_regular(path, MAX_FILE)?;
    let len = file.metadata()?.len();
    Ok(digest(file, len)?)
}

fn inventory(output: &Path, layout: &str, arch: Architecture) -> BuildResult<Inventory> {
    let root = output.join(layout);
    let catalog = Inventory::capture(&root, Version::current(), arch)?;
    let file = output.join(format!("{layout}.inventory.json"));
    fs::write(&file, serde_json::to_vec(&catalog)?)?;
    Inventory::read(&file)?.verify(&root)?;
    Ok(catalog)
}

fn write_zip(root: &Path, catalog: &Inventory, archive: &Path) -> BuildResult<()> {
    let mut writer = ZipWriter::new(File::create_new(archive)?);
    let options = SimpleFileOptions::default()
        .last_modified_time(zip::DateTime::default())
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    for item in &catalog.files {
        writer.start_file(item.path.as_str(), options)?;
        let mut source = open_regular(&root.join(&item.path), item.size)?;
        if io::copy(&mut source, &mut writer)? != item.size {
            return Err("ZIP source changed".into());
        }
    }
    writer.finish()?.sync_all()?;
    verify_zip(archive, catalog)?;
    let name = archive
        .file_name()
        .ok_or("Archive name missing")?
        .to_string_lossy();
    fs::write(
        archive.with_extension("zip.sha256"),
        format!("{}  {name}\n", fingerprint(archive)?),
    )?;
    Ok(())
}

fn verify_zip(archive: &Path, catalog: &Inventory) -> BuildResult<()> {
    let mut zip = ZipArchive::new(open_regular(archive, MAX_FILE)?)?;
    if zip.len() != catalog.files.len() {
        return Err("Incomplete archive".into());
    }
    for (i, item) in catalog.files.iter().enumerate() {
        let entry = zip.by_index(i)?;
        if entry.name()? != item.path
            || entry.size() != item.size
            || entry.is_symlink()
            || digest(entry, item.size)? != item.sha256
        {
            return Err("ZIP contents differ from payload".into());
        }
    }
    Ok(())
}

fn assemble(triple: &str, release: &Path, output: &Path, channel: Channel) -> BuildResult<()> {
    let arch = target_architecture(triple)?;
    let version = Version::current();
    let repo = repository();
    let windows = repo.join("Windows");
    let assets = windows.join("src/CodeRim.Windows/Assets");
    let project = repo.join("rust/platform/windows/packaging");
    let store = windows.join("Installer/Store");
    if output.try_exists()? {
        return Err("Select a new, unused output directory".into());
    }
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let stage = tempfile::Builder::new()
        .prefix(".CodeRim-stage-")
        .tempdir_in(parent)?;
    let root = stage.path();
    let portable = root.join("portable");
    fs::create_dir(&portable)?;
    for (input, name) in BINARIES {
        let bytes = bounded(&release.join(input), MAX_FILE)?;
        check_pe(
            &bytes,
            arch,
            name == "CodeRim.exe",
            matches!(name, "CodeRim.exe" | "CodeRim.UpdateWorker.exe"),
        )?;
        fs::write(portable.join(name), bytes)?;
    }
    let gui_hash = fingerprint(&portable.join("CodeRim.exe"))?;
    let worker_hash = fingerprint(&portable.join("CodeRim.UpdateWorker.exe"))?;
    fs::write(
        portable.join("CodeRim.bootstrap.json"),
        serde_json::to_vec(&json!({
            "version":version.to_string(), "guiSha256":gui_hash, "workerSha256":worker_hash
        }))?,
    )?;
    let alias = if channel == Channel::Preview {
        "coderim-preview.cmd"
    } else {
        "coderim.cmd"
    };
    copy(
        &windows.join("Scripts/coderim.cmd"),
        &portable.join("bin").join(alias),
    )?;
    for resource in ["pricing.json", "providers.json"] {
        copy(
            &windows.join("src/CodeRim.Core/Resources").join(resource),
            &portable.join("Resources").join(resource),
        )?;
    }
    copy_assets(
        &assets.join("ProviderLogos"),
        &portable.join("Assets/ProviderLogos"),
        &["svg", "png"],
    )?;
    copy(
        &assets.join("CodeRim.ico"),
        &portable.join("Assets/CodeRim.ico"),
    )?;
    for name in ["LICENSE", "NOTICE"] {
        copy(&repo.join(name), &portable.join(name))?;
    }
    fs::write(
        portable.join("THIRD-PARTY-NOTICES.txt"),
        notices::collect(&repo.join("rust"), triple)?,
    )?;
    let catalog = inventory(root, "portable", arch)?;
    let stem = format!(
        "CodeRim-Rust-Windows-{}-{}-{}",
        env!("CARGO_PKG_VERSION"),
        arch.name(),
        channel.name()
    );
    write_zip(&portable, &catalog, &root.join(format!("{stem}.zip")))?;

    let msi = root.join("msi");
    let msix = root.join("msix");
    for entry in &catalog.files {
        let file = &entry.path;
        copy(&portable.join(file), &msi.join(file))?;
        // The Store manages its own aliases, installation and updates.
        if !file.starts_with("bin/")
            && !matches!(
                file.as_str(),
                "CodeRim.UpdateWorker.exe" | "CodeRim.bootstrap.json"
            )
        {
            copy(&portable.join(file), &msix.join(file))?;
        }
    }
    let (template, product) = match channel {
        Channel::Preview => (project.join("Preview.wxs"), "CodeRim.Windows.RustPreview"),
        Channel::MigrationLab => (windows.join("Installer/Package.wxs"), "CodeRim.Windows"),
    };
    fs::write(
        msi.join("CodeRim.install.json"),
        serde_json::to_vec(&json!({
            "product":product, "version":version.to_string(), "architecture":arch, "format":"msi",
        }))?,
    )?;
    let msi_files = inventory(root, "msi", arch)?;
    copy(&template, &root.join("Package.wxs"))?;
    fs::write(
        root.join("Payload.wxs"),
        layout::wix_payload(&msi_files, channel)?,
    )?;
    copy_assets(&store.join("Assets"), &msix.join("Assets"), &["png"])?;
    fs::write(
        msix.join("AppxManifest.xml"),
        layout::store_manifest(&store, arch, channel)?,
    )?;
    inventory(root, "msix", arch)?;
    fs::write(
        root.join("build.json"),
        serde_json::to_vec_pretty(&json!({
            "channel":channel.name(), "target":triple, "architecture":arch, "version": version.to_string(),
            "build":env!("CARGO_PKG_VERSION"), "packageStem":stem,
            "productCode":layout::product_code(channel, arch), "guiSha256":gui_hash, "workerSha256":worker_hash,
            "publisherVerified":false
        }))?,
    )?;
    verify::verify(root)?;
    fs::rename(root, output)?;
    // The original temporary path no longer exists. Do not delete a replacement at that path.
    let _ = stage.keep();
    println!(
        "Verified Windows {} ZIP, MSI and Store layouts: {}",
        arch.name(),
        output.display()
    );
    Ok(())
}

fn run() -> BuildResult<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [mode, triple, release, output] if mode == "preview" || mode == "migration-lab" => {
            let channel = if mode == "preview" { Channel::Preview } else { Channel::MigrationLab };
            assemble(triple.to_str().ok_or("Invalid Windows target")?, Path::new(release), Path::new(output), channel)
        }
        [mode, output] if mode == "verify" => {
            verify::verify(Path::new(output))?;
            println!("Verified Windows layouts, resources, ZIP and installer descriptors.");
            Ok(())
        }
        _ => Err("Usage: coderim-windows-package (preview|migration-lab) TARGET RELEASE_DIR NEW_DIR | verify DIR".into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Windows packaging failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pe_architecture_and_subsystem_are_required() {
        let mut app = vec![0_u8; 512];
        app[..2].copy_from_slice(b"MZ");
        app[60] = 64;
        app[64..68].copy_from_slice(b"PE\0\0");
        app[68..70].copy_from_slice(&0x8664_u16.to_le_bytes());
        app[88..90].copy_from_slice(&0x20b_u16.to_le_bytes());
        app[156] = 2;
        check_pe(&app, Architecture::X64, true, false).unwrap();
        assert!(check_pe(&app, Architecture::Arm64, true, false).is_err());
        assert!(check_pe(&app, Architecture::X64, false, false).is_err());
        assert!(check_pe(&app, Architecture::X64, true, true).is_err());
        for truncated in 0..224 {
            assert!(check_pe(&app[..truncated], Architecture::X64, true, false).is_err());
        }
    }

    #[test]
    fn reproducible_zip_matches_the_numeric_inventory() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("payload");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("alpha"), b"fixture").unwrap();
        fs::write(root.join("beta"), b"other").unwrap();
        let inventory = Inventory::capture(&root, Version::current(), Architecture::X64).unwrap();
        let first = tmp.path().join("first.zip");
        let second = tmp.path().join("second.zip");
        write_zip(&root, &inventory, &first).unwrap();
        write_zip(&root, &inventory, &second).unwrap();
        assert_eq!(fs::read(first).unwrap(), fs::read(second).unwrap());
        fs::write(root.join("alpha"), b"changed").unwrap();
        assert!(write_zip(&root, &inventory, &tmp.path().join("stale.zip")).is_err());
    }
}
