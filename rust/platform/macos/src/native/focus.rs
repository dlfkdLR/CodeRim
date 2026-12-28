//! User-initiated focus only. Resolve an existing regular application from
//! the observed session process. Only the packaged host asks a running,
//! supported terminal to select an unambiguous tab on explicit user action.
mod tab;
use coderim_presentation::focus::{Outcome, Process, SessionOwner, resolve};
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy,
    NSRunningApplication, NSWorkspace,
};

fn info(pid: u32) -> Option<libc::proc_bsdinfo> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let len = i32::try_from(size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: A complete PROC_PIDTBSDINFO response initializes exactly this
    // type. Partial/denied reads, other users and dead processes are rejected.
    let bsd = unsafe {
        if libc::proc_pidinfo(
            i32::try_from(pid).ok()?,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            len,
        ) != len
        {
            return None;
        }
        let result = info.assume_init();
        if result.pbi_uid != libc::geteuid() || result.pbi_status == libc::SZOMB {
            return None;
        }
        result
    };
    Some(bsd)
}

pub(super) fn inspect(pid: u32) -> Option<Process> {
    let bsd = info(pid)?;
    Some(Process {
        pid: bsd.pbi_pid,
        parent: bsd.pbi_ppid,
        started_us: bsd
            .pbi_start_tvsec
            .checked_mul(1_000_000)?
            .checked_add(bsd.pbi_start_tvusec)?,
    })
}

fn application(pid: u32) -> Option<Retained<NSRunningApplication>> {
    let pid = i32::try_from(pid).ok()?;
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
    (app.processIdentifier() == pid
        && !app.isTerminated()
        && app.activationPolicy() == NSApplicationActivationPolicy::Regular
        && app
            .bundleIdentifier()
            .is_some_and(|id| id.to_string() != "com.apple.finder"))
    .then_some(app)
}

pub(super) struct Activation {
    identity: Process,
    owner: SessionOwner,
    selection: Outcome,
}

pub(super) fn activate(app: &NSApplication, owner: SessionOwner) -> Result<Activation, Outcome> {
    let target = resolve(owner, inspect, application).ok_or(Outcome::Closed)?;
    let identity = inspect(
        target
            .processIdentifier()
            .try_into()
            .map_err(|_| Outcome::Closed)?,
    )
    .ok_or(Outcome::Closed)?;
    let mut selection = Outcome::AppOnly;
    if super::services::bundled()
        && !target.isTerminated()
        && let Some(bundle) = target.bundleIdentifier()
    {
        selection = tab::select(owner, &bundle.to_string(), identity);
        if !matches!(selection, Outcome::Selected | Outcome::AppOnly) {
            return Err(selection);
        }
    }
    if target.isTerminated()
        || inspect(identity.pid) != Some(identity)
        || resolve(owner, inspect, application)
            .is_none_or(|live| live.processIdentifier() != target.processIdentifier())
    {
        return Err(Outcome::Closed);
    }
    if !target.isActive() {
        if objc2::available!(macos = 14.0) && app.isActive() {
            app.yieldActivationToApplication(&target);
        }
        if !target.activateWithOptions(NSApplicationActivationOptions::empty()) {
            return Err(Outcome::Failed);
        }
    }
    Ok(Activation {
        identity,
        owner,
        selection,
    })
}

fn confirmed(selection: Outcome, live: bool, front: bool) -> Outcome {
    if !live {
        Outcome::Closed
    } else if !front {
        Outcome::Failed
    } else {
        selection
    }
}

pub(super) fn result(target: Activation) -> Outcome {
    let live = inspect(target.identity.pid) == Some(target.identity)
        && resolve(target.owner, inspect, application)
            .is_some_and(|app| app.processIdentifier() as u32 == target.identity.pid);
    confirmed(target.selection, live, frontmost(target.identity))
}

/// AppKit may grant activation on the next run-loop turn or decline it.
pub(super) fn frontmost(expected: Process) -> bool {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .is_some_and(|app| {
            u32::try_from(app.processIdentifier()).ok() == Some(expected.pid)
                && !app.isTerminated()
                && inspect(expected.pid) == Some(expected)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tab_acknowledgement_and_foreground_are_independent() {
        assert_eq!(confirmed(Outcome::AppOnly, true, true), Outcome::AppOnly);
        assert_eq!(confirmed(Outcome::Selected, false, true), Outcome::Closed);
        assert_eq!(confirmed(Outcome::Selected, true, false), Outcome::Failed);
        assert_eq!(confirmed(Outcome::Selected, true, true), Outcome::Selected);
    }
    #[test]
    fn read_only_probe_of_test_process_never_selects_the_current_app() {
        let pid = std::process::id();
        let p = inspect(pid).unwrap();
        assert_eq!(p.pid, pid);
        assert!(p.started_us > 0);
        let owner = SessionOwner {
            pid,
            parent: p.parent,
            started: p.started_us / 1_000_000,
        };
        assert!(resolve(owner, inspect, |_| Some(())).is_none());
    }
}
