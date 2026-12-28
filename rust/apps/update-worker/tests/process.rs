//! Verify process behaviour without a real installation or publisher credentials.
use coderim_update_worker::{Architecture, Inventory, Version};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn invoke(at: &Path, args: &[&str], expected: bool) -> Value {
    let result = Command::new(env!("CARGO_BIN_EXE_coderim-update-worker"))
        .current_dir(at)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(result.status.success(), expected);
    assert!(result.stderr.is_empty());
    assert!(result.stdout.len() <= 8192);
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn bootstrap_and_recovery_never_install_unsigned_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let id = "0123456789abcdef0123456789abcdef";
    for args in [
        vec![],
        vec!["prepare", "{}", "absent.zip"],
        vec!["--bootstrap-install", "unknown"],
        vec!["--bootstrap-recover-install", id],
        vec!["--child", "install", "absent", id],
        vec!["--child", "recover-install", id],
    ] {
        let result = invoke(root, &args, true);
        assert_eq!(result, json!({"Status":7, "OperationId":null}));
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    }
}

mod support;

#[test]
fn read_only_inventory_does_not_authorize_installation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let layout = root.join("stage");
    fs::create_dir(&layout).unwrap();
    let gui = support::app_fixture(Architecture::X64, Version::current());
    fs::write(layout.join("CodeRim.exe"), &gui).unwrap();
    let manifest = Inventory::capture(&layout, Version::current(), Architecture::X64).unwrap();
    fs::write(
        root.join("inventory.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let args = ["--inspect-payload", "inventory.json", "stage"];
    assert_eq!(
        invoke(root, &args, true),
        json!({"matchesInventory":true, "publisherVerified":false})
    );
    for mismatch in [
        Inventory {
            architecture: Architecture::Arm64,
            ..manifest.clone()
        },
        Inventory {
            version: "1.0.0".to_owned(),
            ..manifest.clone()
        },
    ] {
        fs::write(
            root.join("inventory.json"),
            serde_json::to_vec(&mismatch).unwrap(),
        )
        .unwrap();
        assert_eq!(
            invoke(root, &args, false),
            json!({"matchesInventory":false,"publisherVerified":false})
        );
    }
    fs::write(
        root.join("inventory.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    fs::write(layout.join("changed"), "untracked").unwrap();
    assert_eq!(
        invoke(root, &args, false),
        json!({"matchesInventory":false, "publisherVerified":false})
    );
    assert_eq!(fs::read(layout.join("changed")).unwrap(), b"untracked");
    fs::write(root.join("bad.sig"), b"invalid").unwrap();
    assert_eq!(
        invoke(
            root,
            &["--verify-msi", "inventory.json", "bad.sig", "stage"],
            false
        ),
        json!({"publisherVerified":false,"installed":false})
    );
    assert_eq!(fs::read(layout.join("CodeRim.exe")).unwrap(), gui);
}

#[test]
fn production_handoff_and_missing_preview_signatures_cannot_launch_an_installer() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp
        .path()
        .join("CodeRim-Rust-Windows-2.1.42-rust.1-arm64-preview-Setup.msi");
    fs::write(&path, b"synthetic").unwrap();
    assert_eq!(
        invoke(
            temp.path(),
            &["--verify-preview-msi", path.to_str().unwrap()],
            false
        ),
        json!({"publisherVerified":false,"installed":false})
    );
    assert_eq!(
        invoke(
            temp.path(),
            &[
                "--msi-update",
                "0123456789abcdef0123456789abcdef",
                "legacy-pipe"
            ],
            false
        ),
        json!({"Status":5,"ExitCode":null})
    );
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    assert_eq!(fs::read(path).unwrap(), b"synthetic");
}
