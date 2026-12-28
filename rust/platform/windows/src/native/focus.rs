//! Explicit session jumps only. A running process must still belong to the
//! current Windows session and have the same creation time and parent.
use coderim_presentation::{
    Reply,
    focus::{Process, SessionOwner, resolve},
};
use std::{
    collections::HashMap,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{FILETIME, HWND, INVALID_HANDLE_VALUE, LPARAM, WAIT_TIMEOUT},
    System::{
        Diagnostics::ToolHelp::*,
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            WaitForSingleObject,
        },
    },
    UI::WindowsAndMessaging::*,
};

fn parents() -> Option<HashMap<u32, u32>> {
    // SAFETY: The snapshot is read-only, closed once, and copied only as
    // numeric links. No command lines, executable paths or titles are used.
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(handle);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut map = HashMap::new();
        let mut more = Process32FirstW(handle.as_raw_handle(), &mut entry);
        while more != 0 && map.len() < 100_000 {
            map.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            more = Process32NextW(handle.as_raw_handle(), &mut entry);
        }
        Some(map)
    }
}

fn session(pid: u32) -> Option<u32> {
    let mut id = 0;
    // SAFETY: Session ID is returned in a live u32 on success.
    (unsafe { ProcessIdToSessionId(pid, &mut id) } != 0).then_some(id)
}

fn inspect(pid: u32, parent: u32, desktop_session: u32) -> Option<Process> {
    if session(pid)? != desktop_session {
        return None;
    }
    // SAFETY: Only limited query/wait access to an existing process. Handle
    // ownership transfers on success and all FILETIMEs have independent storage.
    let created = unsafe {
        let raw = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        if raw.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        if GetProcessTimes(
            handle.as_raw_handle(),
            &mut start,
            &mut end,
            &mut kernel,
            &mut user,
        ) == 0
            || WaitForSingleObject(handle.as_raw_handle(), 0) != WAIT_TIMEOUT
        {
            return None;
        }
        u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime)
    };
    let started_us = (created / 10).checked_sub(11_644_473_600_000_000)?;
    Some(Process {
        pid,
        parent,
        started_us,
    })
}

#[derive(Clone, Copy)]
struct Window {
    pid: u32,
    handle: HWND,
}

fn eligible(window: HWND, pid: u32) -> bool {
    let mut id = 0;
    // SAFETY: Queries accept a borrowed top-level HWND. A stale handle
    // does not qualify, nor does a tooltip, tool palette or shell window.
    unsafe {
        GetWindowThreadProcessId(window, &mut id) != 0
            && id == pid
            && IsWindowVisible(window) != 0
            && GetWindow(window, GW_OWNER).is_null()
            && GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW == 0
            && window != GetShellWindow()
    }
}

unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
    // SAFETY: EnumWindows visits synchronously with the pointer to our local
    // Window. Nothing retains the reference past this single callback.
    let target = unsafe { &mut *(data as *mut Window) };
    if eligible(hwnd, target.pid) {
        target.handle = hwnd;
        return 0;
    }
    1
}

fn application(pid: u32) -> Option<Window> {
    let mut target = Window {
        pid,
        handle: null_mut(),
    };
    // SAFETY: The local value is exclusively borrowed while enumeration runs.
    unsafe { EnumWindows(Some(visit), (&mut target as *mut Window) as LPARAM) };
    (!target.handle.is_null()).then_some(target)
}

fn selected(owner: SessionOwner) -> Option<Window> {
    if owner.pid == std::process::id() || owner.pid <= 1 || owner.parent <= 1 || owner.started == 0
    {
        return None;
    }
    let session = session(std::process::id())?;
    let parents = parents()?;
    // A Windows process's creating parent is fixed. Start time and liveness
    // are checked live on both passes so a reused PID breaks the chain.
    resolve(
        owner,
        |pid| inspect(pid, *parents.get(&pid)?, session),
        application,
    )
}

pub(super) fn activate(owner: SessionOwner) -> Reply {
    let Some(window) = selected(owner) else {
        return Reply::Failed;
    };
    if !eligible(window.handle, window.pid) {
        return Reply::Failed;
    }
    // SAFETY: Only the verified existing window is involved. Do not override
    // foreground permissions. The engine opens local usage when denied.
    unsafe {
        if IsIconic(window.handle) != 0 {
            ShowWindowAsync(window.handle, SW_RESTORE);
        }
        if SetForegroundWindow(window.handle) != 0 {
            return Reply::Success;
        }
    }
    Reply::Failed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_probe_the_test_process_and_reject_an_unrelated_desktop() {
        let pid = std::process::id();
        let session_id = session(pid).unwrap();
        let own = inspect(pid, 0, session_id).unwrap();
        assert_eq!(own.pid, pid);
        assert!(own.started_us > 0);
        assert!(inspect(pid, 0, session_id.wrapping_add(1)).is_none());
    }
}
