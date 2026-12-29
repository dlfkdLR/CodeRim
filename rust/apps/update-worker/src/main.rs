//! Inert without signed release metadata. Inventory inspection has no write path.
#[cfg(windows)]
use coderim_update_worker::windows;

use coderim_update_worker::{Architecture, Authorization, Inventory, Version, bounded, preview};
use serde_json::json;
use std::{env, ffi::OsString, path::Path, process::ExitCode};

fn run(args: &[OsString]) -> (serde_json::Value, bool) {
    match args {
        [command, manifest, root] if command == "--inspect-payload" => {
            let verified = Inventory::read(Path::new(manifest))
                .and_then(|inventory| inventory.verify_windows(Path::new(root)))
                .is_ok();
            (
                json!({"matchesInventory": verified, "publisherVerified": false}),
                verified,
            )
        }
        [command, manifest, signature, directory] if command == "--verify-msi" => {
            let verify = || {
                let auth = Authorization::verify(
                    &bounded(Path::new(manifest), 4096)?,
                    &bounded(Path::new(signature), 128)?,
                    Architecture::current()?,
                    Version::current(),
                )?;
                auth.open_installer(Path::new(directory))
            };
            let ok = verify().is_ok();
            (json!({"publisherVerified":ok, "installed":false}), ok)
        }
        [command, path] if command == "--verify-preview-msi" => {
            let path = Path::new(path);
            let verify = || {
                let auth = preview::Authorization::from_local(path)?;
                let folder = path.parent().ok_or(coderim_update_worker::Error::Path)?;
                let _lease = auth.open_installer(folder)?;
                #[cfg(windows)]
                windows::verify_installer(path, &auth)?;
                Ok::<_, coderim_update_worker::Error>(())
            };
            let verified = verify().is_ok();
            (
                json!({"publisherVerified":verified,"installed":false}),
                verified,
            )
        }
        #[cfg(windows)]
        [command, operation] if command == "--msi-update" => {
            let result = operation.to_str().and_then(|id| windows::execute(id).ok());
            match result {
                Some(report) => (report.json(), report.succeeded()),
                None => (json!({"Status":5, "ExitCode":null}), false),
            }
        }
        [command, ..] if command == "--msi-update" => {
            // A production pipe argument never enters the preview protocol.
            (json!({"Status":5, "ExitCode":null}), false)
        }
        // Preserve the unconfigured ZIP worker contract. A plain digest or
        // argument flag can never enable the legacy managed installation mode.
        _ => (json!({"Status":7,"OperationId":null}), true),
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let (result, ok) = run(&args);
    println!("{result}");
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
