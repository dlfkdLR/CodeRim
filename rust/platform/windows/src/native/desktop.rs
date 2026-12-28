use crate::{
    actions::{LoginChange, destination, login_change, msix_command},
    model::wide,
};
use coderim_presentation::Reply;
use std::{
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{APPMODEL_ERROR_NO_PACKAGE, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND},
        Storage::Packaging::Appx::GetCurrentPackageFamilyName,
        System::Registry::*,
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{PCWSTR, w},
};

pub(super) fn open(owner: HWND, url: &str) -> Reply {
    if !destination(url) {
        return Reply::Failed;
    }
    // SAFETY: The validated URL is a single terminated value. No command,
    // arguments, execution path or working directory are supplied.
    let result = unsafe {
        ShellExecuteW(
            owner,
            w!("open"),
            wide(url).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize > 32 {
        Reply::Success
    } else {
        Reply::Failed
    }
}

pub(super) fn packaged() -> bool {
    !matches!(package_family(), Ok(None))
}

fn package_family() -> Result<Option<String>, ()> {
    let mut name = [0u16; 256];
    let mut length = name.len() as u32;
    // SAFETY: Windows writes only into this stack buffer. The count is in
    // UTF-16 units and includes the terminating zero. An API error must not
    // silently fall back to registering a package's versioned file path.
    match unsafe { GetCurrentPackageFamilyName(&mut length, name.as_mut_ptr()) } {
        APPMODEL_ERROR_NO_PACKAGE => Ok(None),
        ERROR_SUCCESS => {
            let units = name.get(..length as usize).ok_or(())?;
            let units = units.strip_suffix(&[0]).ok_or(())?;
            String::from_utf16(units).map(Some).map_err(|_| ())
        }
        _ => Err(()),
    }
}

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APPROVED: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const ENTRY: PCWSTR = w!("CodeRim Rust Preview");

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: RegCreateKeyExW returned this owned subkey on success.
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

fn current() -> Result<Option<Vec<u16>>, ()> {
    let mut value = [0u16; 262];
    let mut bytes = size_of_val(&value) as u32;
    // SAFETY: A bounded REG_SZ is read from HKCU only.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            ENTRY,
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if result != ERROR_SUCCESS || !bytes.is_multiple_of(2) || bytes as usize > size_of_val(&value) {
        return Err(());
    }
    Ok(Some(value[..bytes as usize / 2].to_vec()))
}

fn disabled() -> bool {
    let mut status = [0_u8; 64];
    let mut len = status.len() as u32;
    // SAFETY: Read the OS-owned startup approval. Never change policy or approval.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED,
            ENTRY,
            RRF_RT_REG_BINARY,
            null_mut(),
            status.as_mut_ptr().cast(),
            &mut len,
        )
    };
    code != ERROR_FILE_NOT_FOUND
        && (code != ERROR_SUCCESS || len < 1 || !matches!(status[0], 2 | 6))
}

fn login_command() -> Result<Vec<u16>, Reply> {
    if let Some(family) = package_family().map_err(|_| Reply::Failed)? {
        return msix_command(&family).ok_or(Reply::Failed);
    }
    if !coderim_update_worker::windows::supports_login() {
        return Err(Reply::NeedsApproval);
    }
    let Ok(path) = std::env::current_exe() else {
        return Err(Reply::Failed);
    };
    let mut own = vec![u16::from(b'"')];
    own.extend(path.as_os_str().encode_wide());
    own.extend([u16::from(b'"'), 0]);
    if !path.is_absolute() || own.len() > 261 {
        return Err(Reply::Failed);
    }
    Ok(own)
}

/// A signed-package smoke test can compare the command with the family
/// observed independently by Get-AppxPackage. Never touch startup settings.
pub(super) fn verify_login_identity() -> Result<(), String> {
    let Some(family) = std::env::var_os("CODERIM_TEST_MSIX_FAMILY") else {
        return Ok(());
    };
    let expected = family
        .to_str()
        .and_then(msix_command)
        .ok_or("Expected an isolated preview package")?;
    if login_command().ok() != Some(expected) {
        return Err("Store startup identity does not match the installed GUI".into());
    }
    Ok(())
}

pub(super) fn login_item(enable: bool) -> Reply {
    let own = match login_command() {
        Ok(own) => own,
        Err(reply) => return reply,
    };
    let Ok(previous) = current() else {
        return Reply::Failed;
    };
    let change = login_change(&own, previous.as_deref(), enable);
    if change == LoginChange::Foreign || (enable && disabled()) {
        return Reply::NeedsApproval;
    }
    if change == LoginChange::Keep {
        return Reply::Success;
    }
    let mut key = null_mut();
    // SAFETY: Only the current user's Run key and our exact value are writable.
    let result = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN,
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        )
    };
    if result != ERROR_SUCCESS {
        return Reply::Failed;
    }
    let key = Key(key);
    if current().as_ref() != Ok(&previous) {
        return Reply::Failed;
    }
    // SAFETY: The REG_SZ byte length includes the UTF-16 terminator.
    let result = unsafe {
        match change {
            LoginChange::Add => RegSetValueExW(
                key.0,
                ENTRY,
                0,
                REG_SZ,
                own.as_ptr().cast(),
                (own.len() * 2) as u32,
            ),
            LoginChange::Remove => RegDeleteValueW(key.0, ENTRY),
            _ => return Reply::Failed,
        }
    };
    if result == ERROR_SUCCESS && current() == Ok(enable.then_some(own)) {
        Reply::Success
    } else {
        Reply::Failed
    }
}
