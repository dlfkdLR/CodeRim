//! Restart mode of the signed companion, reached through its private bundle alias.
use std::ffi::{CStr, OsStr};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

fn application(executable: &Path) -> Option<PathBuf> {
    let helpers = executable.parent()?;
    let contents = helpers.parent()?;
    let app = contents.parent()?;
    (helpers.file_name()? == "Helpers"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app"
        && executable.file_name()? == "CodeRimCLI")
        .then(|| app.to_owned())
}

fn parent() -> libc::pid_t {
    // SAFETY: getppid takes no arguments and never borrows process memory.
    unsafe { libc::getppid() }
}

fn wait_event(pid: libc::pid_t, deadline: Instant) -> io::Result<bool> {
    // SAFETY: a successful kqueue returns a new file descriptor exclusively owned here.
    let fd = unsafe { libc::kqueue() };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let change = libc::kevent {
        ident: pid as usize,
        filter: libc::EVFILT_PROC,
        flags: libc::EV_ADD | libc::EV_ONESHOT,
        fflags: libc::NOTE_EXIT,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    // SAFETY: one valid input event, no output buffer, no timeout pointer.
    if unsafe {
        libc::kevent(
            fd.as_raw_fd(),
            &change,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    loop {
        // Guard the registration race, including reparenting before this helper was scheduled.
        if parent() != pid {
            return Ok(true);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(false);
        }
        let timeout = libc::timespec {
            tv_sec: remaining.as_secs() as _,
            tv_nsec: remaining.subsec_nanos() as _,
        };
        let mut event = std::mem::MaybeUninit::uninit();
        // SAFETY: one writable event slot and an initialized timespec live through the call.
        let result = unsafe {
            libc::kevent(
                fd.as_raw_fd(),
                std::ptr::null(),
                0,
                event.as_mut_ptr(),
                1,
                &timeout,
            )
        };
        if result >= 0 {
            return Ok(result > 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn wait_for_parent(pid: libc::pid_t, duration: Duration) -> bool {
    let deadline = Instant::now() + duration;
    if parent() != pid {
        return true;
    }
    if let Ok(exited) = wait_event(pid, deadline) {
        return exited;
    }
    // Systems which restrict NOTE_EXIT still retain the original bounded polling cadence.
    while parent() == pid {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(200)));
    }
    true
}

fn pid_from(argument: &OsStr) -> Option<libc::pid_t> {
    argument.to_str()?.parse().ok().filter(|pid| *pid > 1)
}

fn process_not_found(message: &[u8]) -> bool {
    let text = message.trim_ascii_end();
    text.strip_suffix(b".").unwrap_or(text).ends_with(b" -600")
}

pub fn run() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(pid) = args.next().as_deref().and_then(pid_from) else {
        return ExitCode::from(64);
    };
    if args.next().is_some() {
        return ExitCode::from(64);
    }
    let Some(app) = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .ok()
        .and_then(|path| application(&path))
    else {
        return ExitCode::from(66);
    };
    // LaunchServices briefly retains the exiting app as its reopen target. A
    // procNotFound reply means it could not deliver the event to that process.
    if wait_for_parent(pid, Duration::from_secs(60)) {
        match Command::new("/usr/bin/open").arg(&app).output() {
            Ok(first) if first.status.success() => return ExitCode::SUCCESS,
            Ok(first) if process_not_found(&first.stderr) => {
                std::thread::sleep(Duration::from_millis(200));
            }
            Ok(first) => {
                let _ = io::stderr().write_all(&first.stderr);
                return ExitCode::from(first.status.code().unwrap_or(1) as u8);
            }
            Err(error) => {
                eprintln!("Unable to reopen CodeRim: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    // A live parent at the deadline receives one normal reopen. After confirmed
    // exit, retry only a failed delivery and keep the same enclosing-bundle URL.
    let error = Command::new("/usr/bin/open").arg(app).exec();
    eprintln!("Unable to reopen CodeRim: {error}");
    ExitCode::FAILURE
}

/// Darwin's current_exe remembers the launch alias even after the bundle moves.
fn renamed_application() -> Option<PathBuf> {
    let mut buffer = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: proc_pidpath fills at most this many bytes and only queries our own PID.
    let length = unsafe {
        libc::proc_pidpath(
            std::process::id() as _,
            buffer.as_mut_ptr().cast(),
            buffer.len() as _,
        )
    };
    if length <= 0 {
        return None;
    }
    let path = OsStr::from_bytes(CStr::from_bytes_until_nul(&buffer).ok()?.to_bytes());
    application(Path::new(path)).filter(|app| app.file_name() == Some(OsStr::new("CodeRim.app")))
}

pub fn rename() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(arg) = args.next() else {
        return ExitCode::from(64);
    };
    if args.next().is_some() {
        return ExitCode::from(64);
    }
    if arg == "--protocol-version" {
        println!("coderim-rename-v1");
        return ExitCode::SUCCESS;
    }
    let Some(pid) = pid_from(&arg) else {
        return ExitCode::from(64);
    };
    let mut action = [0; 9];
    if io::stdin().read_exact(&mut action).is_err() || &action != b"relaunch\n" {
        return ExitCode::SUCCESS;
    }
    if !wait_for_parent(pid, Duration::from_secs(60)) {
        return ExitCode::FAILURE;
    }
    // Resolve our actual executable after the move; no launch destination is supplied by the caller.
    let Some(app) = renamed_application() else {
        return ExitCode::from(66);
    };
    let error = Command::new("/usr/bin/open").arg("-n").arg(&app).exec();
    eprintln!("Unable to reopen renamed CodeRim: {error}");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_enclosing_application_can_be_reopened() {
        let app = Path::new("/tmp/CodeRim's QA 한글.app");
        assert_eq!(
            application(&app.join("Contents/Helpers/CodeRimCLI")),
            Some(app.to_owned())
        );
        for path in [
            "/bin/CodeRimRestart",
            "/tmp/QA/Contents/Helpers/CodeRimCLI",
            "/tmp/QA.app/Contents/MacOS/CodeRimCLI",
            "/tmp/QA.app/Contents/Helpers/other",
        ] {
            assert!(application(Path::new(path)).is_none());
        }
    }

    #[test]
    fn retries_only_the_reported_missing_process_status() {
        assert!(process_not_found(
            b"_LSOpenURLsWithCompletionHandler() failed with error -600.\n"
        ));
        assert!(process_not_found("상태 -600\n".as_bytes()));
        assert!(!process_not_found(b"error -6000.\n"));
        assert!(!process_not_found(
            b"CodeRim -600.app failed with error -10810."
        ));
        assert!(!process_not_found(b""));
    }

    #[test]
    fn already_reparented_and_vetoed_quit_finish_within_the_bound() {
        wait_for_parent(-1, Duration::from_secs(60));
        let start = Instant::now();
        wait_for_parent(parent(), Duration::from_millis(55));
        assert!(start.elapsed() >= Duration::from_millis(50));
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
