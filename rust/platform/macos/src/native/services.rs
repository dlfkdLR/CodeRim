use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use coderim_presentation::{Reply, focus::UpdateMode};
use objc2_foundation::{MainThreadMarker, NSBundle};

type Invoke = unsafe extern "C" fn(u32) -> i32;

#[repr(u32)]
#[derive(Clone, Copy)]
pub(super) enum Service {
    Probe = 0,
    ReloadWidgets = 1,
    EnableLogin = 2,
    DisableLogin = 3,
    CheckUpdates = 4,
    StartUpdater = 5,
    EnableAutomaticChecks = 6,
    DisableAutomaticChecks = 7,
    LoginStatus = 8,
    EnableAutomaticInstall = 9,
}

pub(super) fn bundled() -> bool {
    NSBundle::mainBundle()
        .bundleIdentifier()
        .is_some_and(|name| name.to_string() == "dev.coderim.CodeRim.RustPreview")
}

fn host_file(bundle: &Path, executable: &Path, frameworks: &Path) -> Option<PathBuf> {
    const HOST: &str = "libCodeRimHostServices.dylib";
    if !bundle.is_absolute()
        || !executable.is_absolute()
        || !frameworks.is_absolute()
        || bundle.extension()? != "app"
    {
        return None;
    }
    // Preserve relocations of the whole app. A partially moved installation
    // must never combine an executable and a service from different copies.
    let contents = bundle.canonicalize().ok()?.join("Contents");
    let image = executable.canonicalize().ok()?;
    let file = frameworks.join(HOST);
    if image != contents.join("MacOS/coderim-desktop")
        || !image.is_file()
        || !file.is_file()
        || file.is_symlink()
        || file.canonicalize().ok()? != contents.join("Frameworks").join(HOST)
    {
        return None;
    }
    Some(file)
}

fn load() -> Option<Invoke> {
    if !bundled() {
        return None;
    }
    let bundle = NSBundle::mainBundle();
    let file = host_file(
        Path::new(&bundle.bundlePath().to_string()),
        &std::env::current_exe().ok()?,
        Path::new(&bundle.privateFrameworksPath()?.to_string()),
    )?;
    let path = CString::new(file.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: Only load the fixed, signed image from this preview bundle.
    // The exported symbol is defined in apple/Mac/HostServices.swift and has
    // the exact Invoke signature. Keep the image resident for the process
    // lifetime because Swift and Sparkle may retain callbacks after a call.
    unsafe {
        let module = libc::dlopen(
            path.as_ptr(),
            libc::RTLD_NOW | libc::RTLD_LOCAL | libc::RTLD_FIRST,
        );
        if module.is_null() {
            return None;
        }
        let symbol = libc::dlsym(module, c"coderim_macos_v1_service".as_ptr());
        if symbol.is_null() {
            return None;
        }
        Some(std::mem::transmute::<*mut libc::c_void, Invoke>(symbol))
    }
}

fn call(_mtm: MainThreadMarker, operation: Service) -> Option<i32> {
    static INTERFACE: OnceLock<Option<Invoke>> = OnceLock::new();
    let service = (*INTERFACE.get_or_init(load))?;
    // SAFETY: _mtm enforces the Swift entry point's main actor requirement.
    Some(unsafe { service(operation as u32) })
}

pub(super) fn login_status(mtm: MainThreadMarker) -> Option<i32> {
    call(mtm, Service::LoginStatus).filter(|s| (0..=2).contains(s))
}

pub(super) fn update_mode(
    mtm: MainThreadMarker,
    desired: Option<UpdateMode>,
) -> Option<UpdateMode> {
    let operation = match desired {
        None => Service::StartUpdater,
        Some(UpdateMode::Manual) => Service::DisableAutomaticChecks,
        Some(UpdateMode::Notify) => Service::EnableAutomaticChecks,
        Some(UpdateMode::Install) => Service::EnableAutomaticInstall,
    };
    match call(mtm, operation)? {
        0 => Some(UpdateMode::Manual),
        1 => Some(UpdateMode::Notify),
        2 => Some(UpdateMode::Install),
        _ => None,
    }
}

pub(super) fn invoke(mtm: MainThreadMarker, operation: Service) -> Reply {
    reply(operation, call(mtm, operation))
}

fn reply(operation: Service, status: Option<i32>) -> Reply {
    match (operation, status) {
        (Service::Probe, Some(1)) => Reply::Success,
        (Service::Probe, _) => Reply::Failed,
        (_, Some(0)) => Reply::Success,
        (Service::EnableLogin, Some(2)) => Reply::NeedsApproval,
        (Service::CheckUpdates, Some(-2)) => Reply::Cancel,
        _ => Reply::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn only_a_pending_login_request_can_need_approval() {
        assert_eq!(reply(Service::Probe, Some(1)), Reply::Success);
        assert_eq!(reply(Service::Probe, Some(0)), Reply::Failed);
        assert_eq!(reply(Service::EnableLogin, Some(2)), Reply::NeedsApproval);
        assert_eq!(reply(Service::CheckUpdates, Some(-2)), Reply::Cancel);
        assert_eq!(reply(Service::EnableLogin, Some(-2)), Reply::Failed);
        for op in [
            Service::DisableLogin,
            Service::CheckUpdates,
            Service::ReloadWidgets,
        ] {
            assert_eq!(reply(op, Some(0)), Reply::Success);
            for result in [None, Some(-1), Some(1), Some(2)] {
                assert_eq!(reply(op, result), Reply::Failed);
            }
        }
    }

    #[test]
    fn moved_bundles_keep_their_own_host_and_reject_a_split_installation() {
        let root = std::env::temp_dir().join(format!("coderim-host-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let original = root.join("Preview.app");
        let app = root.join("New Preview.app");
        let image = app.join("Contents/MacOS/coderim-desktop");
        let frameworks = app.join("Contents/Frameworks");
        let library = frameworks.join("libCodeRimHostServices.dylib");
        fs::create_dir_all(original.join("Contents/MacOS")).unwrap();
        fs::create_dir_all(original.join("Contents/Frameworks")).unwrap();
        fs::rename(original, &app).unwrap();
        fs::write(&image, b"app").unwrap();
        assert!(host_file(&app, &image, &frameworks).is_none());
        fs::write(&library, b"service").unwrap();
        assert_eq!(host_file(&app, &image, &frameworks), Some(library));
        assert!(host_file(&app, Path::new("coderim-desktop"), &frameworks).is_none());
        assert!(host_file(&app, &image, Path::new("Frameworks")).is_none());
        let mismatched = root.join("another-copy/coderim-desktop");
        fs::create_dir(mismatched.parent().unwrap()).unwrap();
        fs::copy(&image, &mismatched).unwrap();
        assert!(host_file(&app, &mismatched, &frameworks).is_none());
        let other = root.join("Different framework directory");
        fs::rename(&frameworks, &other).unwrap();
        symlink(&other, &frameworks).unwrap();
        assert!(host_file(&app, &image, &frameworks).is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
