use super::*;
use std::{
    path::Path,
    process::{Command, Stdio},
};

pub(in crate::engine) struct Native;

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
    fn stopped(&self, id: &str) -> bool {
        #[cfg(target_os = "macos")]
        {
            // Read a yes/no process match only. Intentionally conservative
            // when a CLI is open, even if activity logs are not available.
            let Some(name) = (match id {
                "codex" => Some("codex"),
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
