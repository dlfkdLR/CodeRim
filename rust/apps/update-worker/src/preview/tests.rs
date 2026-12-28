use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use std::fs;

fn synthetic() -> Manifest {
    Manifest {
        schema: 2,
        product: PRODUCT.into(),
        version: "2.1.41".into(),
        build: "2.1.41-rust.2".into(),
        architecture: Architecture::Arm64,
        file: "CodeRim-Rust-Windows-2.1.41-rust.2-arm64-preview-Setup.msi".into(),
        size: 7,
        sha256: digest(&b"fixture"[..], 7).unwrap(),
        product_code: "{2DC442AE-1D2A-51ED-BE6F-6D05B49FD316}".into(),
        inventory_sha256: "a".repeat(64),
    }
}

fn verify(item: Manifest) -> Result<Authorization> {
    let bytes = serde_json::to_vec(&item).unwrap();
    let key = SigningKey::from_bytes(&[34; 32]);
    let sig = STANDARD.encode(key.sign(&bytes).to_bytes());
    let current = "2.1.41-rust.1".parse::<Build>()?;
    assert!(matches!(
        Authorization::verify(&bytes, sig.as_bytes(), Architecture::Arm64, current),
        Err(Error::Publisher)
    ));
    Authorization::verify_signed(
        &bytes,
        sig.as_bytes(),
        Architecture::Arm64,
        current,
        key.verifying_key(),
    )
}

#[test]
fn signed_update_requires_a_newer_preview_of_the_same_architecture() {
    let item = synthetic();
    let auth = verify(item.clone()).unwrap();
    assert_eq!(auth.identity().build.to_string(), item.build);
    for bad in [
        "2.1.41",
        "2.1.41-rust.0",
        "2.1.41-rust.02",
        "2.1.41-rc.1",
        "2.1.41-rust.4294967296",
        "2.1.41-rust.+1",
    ] {
        assert!(bad.parse::<Build>().is_err());
    }
    for item in [
        Manifest {
            schema: 1,
            ..synthetic()
        },
        Manifest {
            product: "CodeRim.Windows".into(),
            ..synthetic()
        },
        Manifest {
            version: "2.1.40".into(),
            ..synthetic()
        },
        Manifest {
            file: "CodeRim-Windows-2.1.41-arm64-Setup.msi".into(),
            ..synthetic()
        },
        Manifest {
            product_code: "not-a-guid".into(),
            ..synthetic()
        },
        Manifest {
            inventory_sha256: "0".repeat(63),
            ..synthetic()
        },
        Manifest {
            size: 0,
            ..synthetic()
        },
        Manifest {
            size: MAX_INSTALLER + 1,
            ..synthetic()
        },
        Manifest {
            architecture: Architecture::X64,
            file: "CodeRim-Rust-Windows-2.1.41-rust.2-x64-preview-Setup.msi".into(),
            ..synthetic()
        },
        Manifest {
            build: "2.1.41-rust.1".into(),
            file: "CodeRim-Rust-Windows-2.1.41-rust.1-arm64-preview-Setup.msi".into(),
            ..synthetic()
        },
    ] {
        assert!(verify(item).is_err());
    }
}

#[test]
fn local_copy_is_bounded_and_never_replaces_files() {
    let auth = verify(synthetic()).unwrap();
    for bytes in [b"short".as_slice(), b"unknown", b"toolong..."] {
        let scratch = tempfile::tempdir().unwrap();
        let marker = scratch.path().join("settings.txt");
        fs::write(&marker, b"kept").unwrap();
        assert!(auth.stage(bytes, scratch.path()).is_err());
        assert_eq!(fs::read(&marker).unwrap(), b"kept");
        assert!(auth.open_installer(scratch.path()).is_err());
    }
    let scratch = tempfile::tempdir().unwrap();
    drop(auth.stage(&b"fixture"[..], scratch.path()).unwrap());
    assert!(auth.stage(&b"unknown"[..], scratch.path()).is_err());
    let file = scratch.path().join(auth.filename());
    assert_eq!(fs::read(&file).unwrap(), b"fixture");
    fs::write(&file, b"altered").unwrap();
    assert!(auth.open_installer(scratch.path()).is_err());
}

#[test]
fn preview_revision_order_matches_unsigned_build_order_without_changing_product_version() {
    let mut previous = String::new();
    for revision in [1, 2, 9, 10, 99, 100, i32::MAX as u32, u32::MAX] {
        let build: Build = format!("2.1.41-rust.{revision}").parse().unwrap();
        assert_eq!(build.version.to_string(), "2.1.41");
        assert!(build.revision_order() > previous);
        previous = build.revision_order();
    }
    assert_eq!(previous, "R4294967295");
}

#[test]
fn stable_paths_aliases_and_cross_architecture_databases_are_rejected() {
    let auth = verify(synthetic()).unwrap();
    let identity = auth.identity();
    let clean = || Database {
        identity: identity.clone(),
        name: TITLE.into(),
        upgrade: UPGRADE_CODE.into(),
        version: "2.1.41".into(),
        revision_order: "R0000000002".into(),
        root: "CODERI~1|CodeRim-Rust-Preview".into(),
        programs: "Programs".into(),
        parent: "LocalAppDataFolder".into(),
    };
    clean().verify(identity).unwrap();
    for wrong in [
        Database {
            revision_order: "R0000000001".into(),
            ..clean()
        },
        Database {
            upgrade: "{EC9C7B6D-9A12-49C1-89E6-0164E785E85E}".into(),
            ..clean()
        },
        Database {
            root: "CodeRim".into(),
            ..clean()
        },
        Database {
            version: "2.1.40".into(),
            ..clean()
        },
        Database {
            parent: "ProgramFiles64Folder".into(),
            ..clean()
        },
        Database {
            identity: Identity {
                architecture: Architecture::X64,
                ..identity.clone()
            },
            ..clean()
        },
        Database {
            identity: Identity {
                inventory_sha256: "b".repeat(64),
                ..identity.clone()
            },
            ..clean()
        },
    ] {
        assert!(wrong.verify(identity).is_err());
    }
}

#[path = "../../tests/support/mod.rs"]
mod support;

use crate::{
    InstallOutcome, Inventory,
    transaction::{self, Driver, InstallerExit, Report, Restart},
};
use std::cell::Cell;

fn layout(root: &Path, build: Build, arch: Architecture, code: &str) -> Identity {
    let version = build.version;
    fs::create_dir_all(root.join("bin")).unwrap();
    fs::create_dir(root.join("Resources")).unwrap();
    let mut image = support::app_fixture(arch, version);
    // Same numeric MSI version, different preview revision.
    image[630..634].copy_from_slice(&build.revision.to_le_bytes());
    let hash = digest(image.as_slice(), image.len() as u64).unwrap();
    for exe in [
        "CodeRim.exe",
        "CodeRimCLI.exe",
        "CodeRim.UpdateWorker.exe",
        "coderim-claude-bridge.exe",
    ] {
        fs::write(root.join(exe), &image).unwrap();
    }
    for file in [
        "bin/coderim-preview.cmd",
        "Resources/pricing.json",
        "Resources/providers.json",
    ] {
        fs::write(root.join(file), build.to_string()).unwrap();
    }
    fs::write(
        root.join("CodeRim.install.json"),
        serde_json::json!({
           "product": PRODUCT,"version":version.to_string(),"architecture":arch,"format":"msi"
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join("CodeRim.bootstrap.json"),
        serde_json::json!({
            "version":version.to_string(),"guiSha256":hash,"workerSha256":hash
        })
        .to_string(),
    )
    .unwrap();
    let inventory = Inventory::capture(root, version, arch).unwrap();
    Identity {
        build,
        architecture: arch,
        product_code: code.into(),
        inventory_sha256: inventory.checksum().unwrap(),
    }
}

#[test]
fn an_unknown_file_or_a_changed_non_gui_component_blocks_automatic_replacement() {
    for arch in [Architecture::X64, Architecture::Arm64] {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let identity = layout(
            root,
            "2.1.41-rust.1".parse().unwrap(),
            arch,
            &synthetic().product_code,
        );
        verify_installation(root, &identity).unwrap();
        for name in [
            "coderim-claude-bridge.exe",
            "bin/coderim-preview.cmd",
            "Resources/pricing.json",
            "CodeRimCLI.exe",
        ] {
            let path = root.join(name);
            let bytes = fs::read(&path).unwrap();
            fs::write(&path, b"altered").unwrap();
            assert!(verify_installation(root, &identity).is_err());
            fs::write(&path, bytes).unwrap();
        }
        for name in ["legacy-user-notes.txt", ".coderim-install.json"] {
            let path = root.join(name);
            fs::write(&path, b"untouched").unwrap();
            assert!(verify_installation(root, &identity).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"untouched");
            fs::remove_file(path).unwrap();
        }
        verify_installation(root, &identity).unwrap();
    }
}

/// This synthetic adapter exchanges two temporary, non-executable trees.
/// The publisher, payload checks and transaction stages are real.
struct Files<'a> {
    base: &'a Path,
    before: &'a Identity,
    approved: &'a Authorization,
    swapped: Cell<bool>,
    rollback: bool,
    damage: bool,
}
impl Driver for Files<'_> {
    fn snapshot(&self) -> Result<Identity> {
        let identity = if self.swapped.get() {
            self.approved.identity()
        } else {
            self.before
        };
        verify_installation(&self.base.join("active"), identity)?;
        Ok(identity.clone())
    }
    fn recheck(&self) -> Result<()> {
        self.approved.open_installer(self.base).map(drop)
    }
    fn install(&self) -> InstallerExit {
        let old = self.base.join("old");
        let active = self.base.join("active");
        let next = self.base.join("next");
        fs::rename(&active, &old).unwrap();
        fs::rename(&next, &active).unwrap();
        if self.rollback {
            fs::rename(&active, &next).unwrap();
            fs::rename(&old, &active).unwrap();
        }
        self.swapped.set(!self.rollback);
        if self.damage {
            fs::remove_file(active.join("coderim-claude-bridge.exe")).unwrap();
        }
        InstallerExit::Code(if self.rollback { 1603 } else { 0 })
    }
    fn checkpoint(&self, report: &Report) -> Result<()> {
        fs::write(self.base.join("checkpoint"), report.json().to_string())?;
        Ok(())
    }
    fn restart(&self) -> Result<()> {
        let file = self.base.join("checkpoint");
        let state: serde_json::Value = serde_json::from_slice(&fs::read(file)?).unwrap();
        assert_eq!(state["Restart"], "Pending");
        File::create_new(self.base.join("ready"))?;
        Ok(())
    }
}

#[test]
fn synthetic_signed_handoff_exercises_real_file_verification_and_both_recovery_paths() {
    for rollback in [false, true] {
        for damage in [false, true] {
            let scratch = tempfile::tempdir().unwrap();
            let base = scratch.path();
            fs::write(base.join("profile"), b"settings and history").unwrap();
            let before = layout(
                &base.join("active"),
                "2.1.41-rust.1".parse().unwrap(),
                Architecture::Arm64,
                "{E676E84B-0DFC-4CA3-8C04-3F9251653ED6}",
            );
            let next = layout(
                &base.join("next"),
                "2.1.41-rust.2".parse().unwrap(),
                Architecture::Arm64,
                &synthetic().product_code,
            );
            let approved = verify(Manifest {
                inventory_sha256: next.inventory_sha256.clone(),
                ..synthetic()
            })
            .unwrap();
            drop(approved.stage(&b"fixture"[..], base).unwrap());
            let driver = Files {
                base,
                before: &before,
                approved: &approved,
                swapped: Cell::new(false),
                rollback,
                damage,
            };
            let report = transaction::apply(&driver, &before, approved.identity());
            let expected = if damage {
                InstallOutcome::RecoveryRequired
            } else if rollback {
                InstallOutcome::FailedRestored
            } else {
                InstallOutcome::Applied
            };
            assert_eq!(report.status, expected);
            assert_eq!(report.restart == Restart::Started, !damage);
            assert_eq!(base.join("ready").exists(), !damage);
            assert_eq!(
                fs::read(base.join("profile")).unwrap(),
                b"settings and history"
            );
        }
    }
}
