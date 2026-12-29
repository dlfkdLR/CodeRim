//! Standalone Claude Code status-line helper. It has no network client and
//! never writes login files. Only explicit connection commands edit settings.
#![forbid(unsafe_code)]

mod identity;
mod manage;
mod status;

use coderim_contracts::{Profile, default_snapshot_path};
use jiff::Timestamp;
use manage::Target;
use status::Input;
use std::{
    env,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

struct Config {
    folder: PathBuf,
    profile: PathBuf,
    data: PathBuf,
}

fn directory(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn config(mac: bool, registration: Option<&str>) -> Result<Config, &'static str> {
    let profile = if mac { Profile::Mac } else { Profile::Windows };
    let explicit = directory("CLAUDE_CONFIG_DIR");
    let home = directory(if mac { "HOME" } else { "USERPROFILE" });
    let folder = explicit
        .clone()
        .or_else(|| home.as_ref().map(|d| d.join(".claude")))
        .ok_or("No Claude configuration directory is available.")?;
    let profile_path = explicit
        .clone()
        .or(home)
        .ok_or("No profile directory is available.")?
        .join(".claude.json");
    // CODERIM_DATA_DIR belongs to the installed 2.1.41 app. Never inherit
    // that directory, even when Claude uses a named profile.
    let data = if let Some(id) = registration {
        manage::registered_root(&folder, mac, id)?
    } else if let Some(preview) = directory("CODERIM_PREVIEW_DATA_DIR") {
        preview
    } else {
        let snapshot =
            default_snapshot_path(profile).map_err(|_| "No preview directory is available.")?;
        let parent = snapshot.parent().ok_or("Invalid snapshot location.")?;
        if mac {
            parent
                .parent()
                .ok_or("Invalid preview location.")?
                .to_path_buf()
        } else {
            parent.to_path_buf()
        }
    };
    if !folder.is_absolute() || !data.is_absolute() {
        return Err("Expected absolute configuration paths.");
    }
    Ok(Config {
        folder,
        profile: profile_path,
        data,
    })
}

fn run() -> Result<String, (u8, &'static str)> {
    let mut args = env::args_os().skip(1).peekable();
    let registration = args
        .peek()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix(manage::REGISTRATION))
        .map(str::to_owned);
    if registration.is_some() {
        args.next();
    }
    let command = args
        .next()
        .and_then(|s| s.into_string().ok())
        .unwrap_or_default();
    let option = args.next();
    let bad = (
        2,
        "Use --output PATH, claude-status, claude-session-start, claude-connect or claude-disconnect.",
    );
    if args.next().is_some()
        || (registration.is_some()
            && !matches!(
                command.as_str(),
                "--output" | "--session-mac" | "claude-status" | "claude-session-start"
            ))
    {
        return Err(bad);
    }
    let failure = |reason| (1, reason);
    let mac = matches!(
        command.as_str(),
        "--output" | "--install-mac" | "--remove-mac" | "--session-mac"
    );
    let env = config(mac, registration.as_deref()).map_err(failure)?;
    let output = env.data.join("Claude/ClaudeLimits.json");
    match command.as_str() {
        "--output" => {
            if option.as_deref() != Some(output.as_os_str()) {
                return Err((2, "Expected the CodeRim Preview Claude output path."));
            }
            Input::read(1_048_576)
                .map_err(failure)?
                .publish_mac(&env, &output, Timestamp::now())
                .map_err(failure)
        }
        "claude-session-start" | "--session-mac" if option.is_none() => {
            let scope_for = if mac {
                identity::profile_scope
            } else {
                identity::current_scope
            };
            let before = scope_for(&env);
            let input = Input::read(524_288).map_err(failure)?;
            if let Some(scope) = before
                && let Some(session) = input.session_id
                && scope_for(&env).as_ref() == Some(&scope)
            {
                identity::register(&env, &session, &scope).map_err(failure)?;
            }
            Ok(String::new())
        }
        "claude-status" if option.is_none() => Input::read(524_288)
            .map_err(failure)?
            .publish_windows(&env, Timestamp::now())
            .map_err(failure),
        "--install-mac" | "--remove-mac" | "claude-connect" | "claude-disconnect" => {
            let target = Target {
                executable: env::current_exe()
                    .map_err(|_| failure("Missing helper executable."))?,
                mac_output: mac.then_some(output),
                preview_root: Some(env.data),
            };
            if matches!(command.as_str(), "claude-connect" | "--install-mac") {
                let replace = option.as_ref().is_some_and(|s| s == "--replace-statusline");
                if option.is_some() && !replace {
                    return Err(bad);
                }
                manage::install(&env.folder, target, replace).map_err(failure)?;
                Ok(
                    "Connected CodeRim Preview. Start a new Claude Code session to read limits."
                        .to_owned(),
                )
            } else {
                if option.is_some() {
                    return Err(bad);
                }
                manage::uninstall(&env.folder, target).map_err(failure)?;
                Ok("Disconnected CodeRim Preview's Claude callbacks.".to_owned())
            }
        }
        _ => Err(bad),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(text) => {
            if !text.is_empty() {
                let _ = writeln!(io::stdout(), "{text}");
            }
            ExitCode::SUCCESS
        }
        Err((code, message)) => {
            let _ = writeln!(io::stderr(), "{message}");
            ExitCode::from(code)
        }
    }
}
