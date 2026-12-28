//! Windows preview handoff. A separate update root keeps all requests,
//! cached installers and results away from production and migration-lab.
#![deny(unsafe_op_in_unsafe_fn)]
mod database;
mod handoff;
mod worker;
pub use handoff::{Handoff, acknowledge_restart, installed_preview, prepare, supports_login};
pub use worker::execute;

use crate::{
    Architecture, Consent, Error, InstallOutcome, MAX_FILE, Result, bounded, digest, open_regular,
    parent_consent, plain,
    preview::{self, Authorization, Build, Identity},
    transaction::{self, Driver, InstallerExit, Report, Stage},
    valid_operation,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{FILETIME, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW},
        System::{
            Com::{CoCreateGuid, CoTaskMemFree},
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
            SystemInformation::{
                GetSystemDirectoryW, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64,
                IMAGE_FILE_MACHINE_UNKNOWN,
            },
            Threading::{
                CREATE_NO_WINDOW, GetCurrentProcess, GetExitCodeProcess, GetProcessTimes,
                IsWow64Process2, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
            },
        },
        UI::{
            Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath},
            WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW},
        },
    },
    core::{GUID, w},
};

const RESTART_ID: &str = "CODERIM_PREVIEW_RESTART_ID";
const UPDATES: &str = ".CodeRimRustPreviewUpdate";
const WORKER: &str = "CodeRim.UpdateWorker.exe";
const GUI: &str = "CodeRim.exe";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "PascalCase")]
struct Request {
    manifest: String,
    signature: String,
    parent: Parent,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "PascalCase")]
struct Parent {
    id: u32,
    started_utc_ticks: u64,
}

fn architecture() -> Result<Architecture> {
    let mut process = 0;
    let mut native = 0;
    // SAFETY: Query only the current process using initialized machine fields.
    if unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, &mut native) } == 0
        || process != IMAGE_FILE_MACHINE_UNKNOWN
    {
        return Err(Error::Version);
    }
    let arch = match native {
        IMAGE_FILE_MACHINE_ARM64 => Architecture::Arm64,
        IMAGE_FILE_MACHINE_AMD64 => Architecture::X64,
        _ => return Err(Error::Version),
    };
    if Architecture::current()? != arch {
        return Err(Error::Version);
    }
    Ok(arch)
}

pub fn verify_installer(path: &Path, auth: &Authorization) -> Result<()> {
    if architecture()? != auth.identity().architecture {
        return Err(Error::Version);
    }
    database::verify(path, auth.identity())
}

fn installed(root: &Path) -> Result<Identity> {
    plain(root, true)?;
    let identity = Identity {
        build: registry("Build")?.parse()?,
        architecture: architecture()?,
        product_code: registry("ProductCode")?,
        inventory_sha256: registry("InventorySha256")?,
    };
    if registry("Version")? != identity.build.version.to_string()
        || registry("RevisionOrder")? != identity.build.revision_order()
    {
        return Err(Error::Version);
    }
    preview::verify_installation(root, &identity)?;
    database::registered(&identity)?;
    Ok(identity)
}

// Atomically publish each control file. The destination must not exist.
// A read cannot observe a truncated ready/consent signal or a partial JSON.
fn write_once(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(".pending");
    let mut output = File::create_new(&name)?;
    output.write_all(bytes)?;
    output.sync_all()?;
    drop(output);
    // SAFETY: Both paths are terminated. No replacement flag is passed.
    if unsafe {
        MoveFileExW(
            wide(&name).as_ptr(),
            wide(path).as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

fn local_apps() -> Result<PathBuf> {
    let mut ptr = null_mut();
    // SAFETY: The known-folder API returns a nul-terminated COM allocation.
    // It is copied here and released before any filesystem operation.
    unsafe {
        if SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, null_mut(), &mut ptr) < 0
            || ptr.is_null()
        {
            return Err(Error::Path);
        }
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let root = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(ptr, len)));
        CoTaskMemFree(ptr.cast());
        if !root.is_absolute()
            || !matches!(root.components().next(),
            Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
        {
            return Err(Error::Path);
        }
        plain(&root, true)?;
        directory(&root, "Programs")
    }
}

fn directory(parent: &Path, component: &str) -> Result<PathBuf> {
    let path = parent.join(component);
    plain(&path, true)?;
    Ok(path)
}

fn system_directory() -> Result<PathBuf> {
    let mut buf = [0u16; 1024];
    // SAFETY: Pass the length in UTF-16 units and bound the returned length.
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(Error::Path);
    }
    Ok(OsString::from_wide(&buf[..n]).into())
}

fn registry(name: &str) -> Result<String> {
    let mut value = [0u16; 128];
    let mut bytes = size_of_val(&value) as u32;
    // SAFETY: Only two bounded REG_SZ values are read from the MSI marker.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\CodeRim\\RustPreview\\Installer"),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 || bytes < 2 || !bytes.is_multiple_of(2) || bytes as usize > size_of_val(&value)
    {
        return Err(Error::Recovery);
    }
    let len = (bytes / 2 - 1) as usize;
    if value[len] != 0 || value[..len].contains(&0) {
        return Err(Error::Recovery);
    }
    String::from_utf16(&value[..len]).map_err(|_| Error::Recovery)
}

fn fingerprint(path: &Path) -> Result<String> {
    let input = open_regular(path, MAX_FILE)?;
    let len = input.metadata()?.len();
    digest(input, len)
}

fn open_parent(parent: &Parent, image: &Path) -> Result<OwnedHandle> {
    // SAFETY: The handle has only query and wait permissions. No process is
    // modified or terminated. Ownership moves to OwnedHandle immediately.
    unsafe {
        let raw = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            parent.id,
        );
        if raw.is_null() {
            return Err(Error::Recovery);
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        let [mut created, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        if GetProcessTimes(raw, &mut created, &mut ended, &mut kernel, &mut user) == 0
            || QueryFullProcessImageNameW(raw, 0, path.as_mut_ptr(), &mut length) == 0
        {
            return Err(Error::Recovery);
        }
        let ticks = (created.dwHighDateTime as u64) << 32 | created.dwLowDateTime as u64;
        let actual = PathBuf::from(OsString::from_wide(&path[..length as usize]));
        // Existing updater request uses .NET ticks since year 1.
        if ticks.checked_add(504_911_232_000_000_000) != Some(parent.started_utc_ticks)
            || actual.canonicalize()? != image.canonicalize()?
        {
            return Err(Error::Recovery);
        }
        Ok(handle)
    }
}

fn signal(launcher: &Path, name: &str, id: &str) -> Result<bool> {
    let path = launcher.join(name);
    if !path.try_exists()? {
        return Ok(false);
    }
    if bounded(&path, 32)? != id.as_bytes() {
        return Err(Error::Recovery);
    }
    Ok(true)
}
