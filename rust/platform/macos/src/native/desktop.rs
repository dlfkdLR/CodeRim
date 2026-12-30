//! Lifecycle for an explicitly reviewed official login. Never terminate by
//! name. AppKit handles quit requests, including a user's refusal to quit.
pub mod login;
use super::focus;
use coderim_presentation::focus::Process;
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::ns_string;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn signed(path: &Path) -> bool {
    (path==Path::new("/Applications/Codex.app") || path==Path::new("/Applications/ChatGPT.app"))
        && path.canonicalize().is_ok_and(|p|p==path)
        && Command::new("/usr/bin/codesign").env_clear()
            .args(["--verify","--all-architectures",r#"-R=anchor apple generic and identifier "com.openai.codex" and certificate leaf[subject.OU] = "2DC432GLL2""#])
            .arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .status().is_ok_and(|s|s.success())
}

/// Capture just the signed bundle and the process start time for confirmation.
/// No process environment, arguments or credentials are requested.
pub fn running() -> Result<Option<(PathBuf, Process)>, &'static str> {
    autoreleasepool(|_| {
        let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(ns_string!(
            "com.openai.codex"
        ));
        let mut current = apps.iter().filter(|app| !app.isTerminated());
        let Some(app) = current.next() else {
            return Ok(None);
        };
        if current.next().is_some() || !app.isFinishedLaunching() {
            return Err("Ambiguous desktop");
        }
        let path = app
            .bundleURL()
            .and_then(|url| url.path())
            .map(|p| PathBuf::from(p.to_string()))
            .ok_or("Unknown desktop")?;
        let process = focus::inspect(app.processIdentifier() as u32).ok_or("Unknown owner")?;
        if !signed(&path) || app.isTerminated() {
            return Err("Cannot verify desktop");
        }
        Ok(Some((path, process)))
    })
}

pub fn request_quit(
    path: &Path,
    expected: Process,
    may_request: impl Fn() -> bool,
    may_observe: impl Fn() -> bool,
) -> bool {
    if !may_request()
        || !running().is_ok_and(|v| v.as_ref().is_some_and(|(p, i)| p == path && *i == expected))
    {
        return false;
    }
    let mut parent = std::process::id();
    for _ in 0..32 {
        if parent == expected.pid {
            return false;
        }
        if parent <= 1 {
            break;
        }
        let Some(info) = focus::inspect(parent) else {
            return false;
        };
        parent = info.parent;
    }
    if parent > 1 {
        return false;
    }
    autoreleasepool(|_| {
        let Some(app) =
            NSRunningApplication::runningApplicationWithProcessIdentifier(expected.pid as i32)
        else {
            return false;
        };
        if app.isTerminated()
            || focus::inspect(expected.pid) != Some(expected)
            // Verification may take time. Recheck the user's choice just
            // before the only call that can ask this application to quit.
            || !may_request()
            || !app.terminate()
        {
            return false;
        }
        // Cancelling after the request still permits observing the outcome
        // so an unchanged, verified desktop can be restored.
        let end = Instant::now() + Duration::from_secs(15);
        while !app.isTerminated() {
            if !may_observe() || Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        running().is_ok_and(|v| v.is_none())
    })
}

pub fn reopen(path: &Path) -> bool {
    signed(path)
        && running().is_ok_and(|v| v.is_none())
        && Command::new("/usr/bin/open")
            .env_clear()
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
}
