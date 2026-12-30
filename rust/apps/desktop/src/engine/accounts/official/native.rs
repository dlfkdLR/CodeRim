use super::*;
use std::{
    path::Path,
    process::{Command, Stdio},
};

pub(in crate::engine) struct Native;

#[cfg(target_os = "macos")]
use coderim_macos::desktop::login;

#[cfg(target_os = "macos")]
impl From<login::Error> for SwitchError {
    fn from(error: login::Error) -> Self {
        match error {
            login::Error::Invalid => Self::Invalid,
            login::Error::Unsafe => Self::Unsafe,
            login::Error::Changed => Self::Changed,
            login::Error::Busy => Self::Busy,
            login::Error::Backup => Self::Backup,
        }
    }
}

fn valid_claude(path: &Path) -> bool {
    Command::new("/usr/bin/codesign").env_clear()
        .args(["--verify","--all-architectures",r#"-R=anchor apple generic and identifier "com.anthropic.claude-code" and certificate leaf[subject.OU] = "Q6L2SF6YDW""#])
        .arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .status().is_ok_and(|s|s.success())
}

impl Driver for Native {
    fn tool(&self, request: &providers::Request, home: &Path) -> Option<PathBuf> {
        match request.id.as_str() {
            "codex" => providers::codex_program(request).ok(),
            "claude" => tools::claude_program(home).ok().filter(|p| valid_claude(p)),
            _ => None,
        }
    }
    fn desktop(&self) -> Result<Host> {
        #[cfg(target_os = "macos")]
        {
            Ok(coderim_macos::desktop::running()?)
        }
        #[cfg(not(target_os = "macos"))]
        {
            Err("Unsupported desktop".into())
        }
    }
    fn close(&self, bundle: &Path, pid: Process, request: &Ticket, cleanup: &Ticket) -> bool {
        #[cfg(target_os = "macos")]
        {
            coderim_macos::desktop::request_quit(
                bundle,
                pid,
                || request.active(),
                || cleanup.active(),
            )
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (bundle, pid, request, cleanup);
            false
        }
    }
    fn reopen(&self, bundle: &Path) -> bool {
        #[cfg(target_os = "macos")]
        {
            coderim_macos::desktop::reopen(bundle)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = bundle;
            false
        }
    }
    fn inspect_saved(
        &self,
        request: &providers::Request,
        current: &Path,
        previous: Option<&Account>,
        target: &Account,
    ) -> SwitchResult<Binding> {
        #[cfg(target_os = "macos")]
        {
            let selected = login::identity(&target.folder)?.ok_or(SwitchError::Invalid)?;
            let original = login::identity(current)?;
            if original.as_ref().map(|i| &i.email) != previous.map(|a| &a.label)
                || selected.email != target.label
            {
                return Err(SwitchError::Changed);
            }
            if original.as_ref().is_some_and(|i| i.id == selected.id) {
                return Err(SwitchError::Already);
            }
            providers::codex_switch_policy(request, current, &selected.workspace).map_err(|e| {
                match e {
                    Failure::AccessDenied => SwitchError::Policy,
                    Failure::Unsupported => SwitchError::Storage,
                    _ => SwitchError::Unavailable,
                }
            })?;
            Ok(Binding {
                previous: original.map(|i| i.id),
                selected: selected.id,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (request, current, previous, target);
            Err(SwitchError::Unavailable)
        }
    }
    fn switch_saved(&self, job: SavedSwitch<'_>) -> SwitchResult<()> {
        #[cfg(target_os = "macos")]
        {
            login::Switch {
                current: job.current,
                target: job.target,
                backup: job.backup,
                previous: job.binding.previous,
                selected: job.binding.selected,
            }
            .commit(job.valid, job.saved)
            .map_err(Into::into)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (
                job.current,
                job.target,
                job.backup,
                job.binding,
                job.valid,
                job.saved,
            );
            Err(SwitchError::Unavailable)
        }
    }
    fn matches_saved(&self, current: &Path, expected: Option<Id>) -> bool {
        #[cfg(target_os = "macos")]
        {
            login::identity(current).is_ok_and(|v| v.map(|i| i.id) == expected)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (current, expected);
            false
        }
    }

    fn stopped(&self, id: &str) -> bool {
        #[cfg(target_os = "macos")]
        {
            // Read a yes/no process match only. Intentionally conservative
            // when a CLI is open, even if activity logs are not available.
            let Some(name) = (match id {
                "claude" => Some("claude"),
                _ => None,
            }) else {
                return false;
            };
            Command::new("/usr/bin/pgrep")
                .env_clear()
                .args(["-x", name])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.code() == Some(1))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = id;
            false
        }
    }
    fn login(&self, run: &Run<'_>, ticket: &Ticket) -> bool {
        let Run {
            id,
            program,
            folder,
            home,
            post,
        } = *run;
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("HOME", home)
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .current_dir(home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for key in ["TMPDIR", "USER", "LOGNAME", "LANG", "LC_CTYPE"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        // The signed tool owns the authorization UI and its storage. No
        // logout, credential import/export, tokens or passwords are involved.
        match id {
            "codex" => {
                command.env("CODEX_HOME", folder);
                return codex::login(command, ticket, post);
            }
            "claude" => {
                if folder != home.join(".claude") {
                    command.env("CLAUDE_CONFIG_DIR", folder);
                }
                command.args(["auth", "login"]);
            }
            _ => return false,
        };
        if !ticket.active() {
            return false;
        }
        let Ok(mut child) = command.spawn() else {
            return false;
        };
        let deadline = Instant::now() + Duration::from_secs(300);
        while ticket.active() && Instant::now() < deadline {
            match child.try_wait() {
                Ok(Some(status)) => return status.success(),
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(_) => break,
            }
        }
        // Only the short-lived sign-in child we spawned can be cancelled.
        let _ = child.kill();
        let _ = child.wait();
        false
    }
}
