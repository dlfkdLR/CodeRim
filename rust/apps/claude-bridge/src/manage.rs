//! Ownership is exact and local to the selected configuration directory.
//! Journal before changing settings. Disconnect only our callbacks, leaving
//! unrelated settings and any user replacement made since installation alone.

use coderim_contracts::{Error, read_bounded, write_atomic, write_once};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

const MAX_SETTINGS: usize = 262_144;
const INVALID: &str = "Claude settings or their recovery record are invalid.";
const BUSY: &str = "Claude settings changed or are busy. Retry the operation.";
const WRITE: &str = "Could not safely update Claude settings.";
const SIDECAR: &str = "settings.json.coderim-preview-state.json";
pub const REGISTRATION: &str = "--preview-registration=";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Target {
    pub executable: PathBuf,
    pub mac_output: Option<PathBuf>,
    // Older journal entries lack this field. Their original command spelling
    // is needed for lossless removal and upgrades.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_root: Option<PathBuf>,
}

impl Target {
    fn registration(&self) -> Result<Option<String>, &'static str> {
        let Some(root) = &self.preview_root else {
            return Ok(None);
        };
        if !root.is_absolute()
            || root
                .components()
                .any(|c| c == std::path::Component::ParentDir)
            || self
                .mac_output
                .as_ref()
                .is_some_and(|out| out != &root.join("Claude/ClaudeLimits.json"))
        {
            return Err(INVALID);
        }
        let path = root
            .to_str()
            .filter(|s| !s.chars().any(char::is_control))
            .ok_or(INVALID)?;
        Ok(Some(crate::identity::digest(path)))
    }

    fn commands(&self) -> Result<(String, Option<String>), &'static str> {
        let name = self
            .executable
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(INVALID)?;
        let path = self.executable.to_str().ok_or(INVALID)?;
        if !self.executable.is_absolute()
            || path.chars().any(char::is_control)
            || !matches!(name, "coderim-claude-bridge" | "coderim-claude-bridge.exe")
        {
            return Err(INVALID);
        }
        // Only the fixed identifier enters the callback arguments. The path
        // is recovered from the active registration, never from a CLI option.
        let binding = self
            .registration()?
            .map_or_else(String::new, |id| format!(" {REGISTRATION}{id}"));
        if let Some(output) = &self.mac_output {
            if !output.is_absolute() || !output.ends_with("Claude/ClaudeLimits.json") {
                return Err(INVALID);
            }
            let output = output
                .to_str()
                .filter(|v| !v.chars().any(char::is_control))
                .ok_or(INVALID)?;
            let quoted = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
            Ok((
                format!("{}{binding} --output {}", quoted(path), quoted(output)),
                Some(format!("{}{binding} --session-mac", quoted(path))),
            ))
        } else {
            // Use the packaged executable directly. No downloaded commands,
            // aliases, shell profiles or user-supplied arguments are evaluated.
            if path.contains(['"', '%', '!', '$', '\u{0060}']) {
                return Err(INVALID);
            }
            let command = |op: &str| format!("\"{path}\"{binding} {op}");
            Ok((
                command("claude-status"),
                Some(command("claude-session-start")),
            ))
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Journal {
    version: u8,
    had_status: bool,
    original: Option<Value>,
    targets: Vec<Target>,
}

impl Journal {
    fn parse(value: &[u8]) -> Result<Self, &'static str> {
        let journal: Self = serde_json::from_slice(value).map_err(|_| INVALID)?;
        if journal.version != 1
            || !(1..=2).contains(&journal.targets.len())
            || journal
                .targets
                .iter()
                .any(|target| target.commands().is_err())
        {
            return Err(INVALID);
        }
        Ok(journal)
    }
}

struct Settings {
    path: PathBuf,
    sidecar: PathBuf,
    before: Option<Vec<u8>>,
    journal_before: Option<Vec<u8>>,
    root: Value,
    state: Option<Journal>,
    _lease: File,
}

fn optional(path: &Path) -> Result<Option<Vec<u8>>, &'static str> {
    match read_bounded(path, MAX_SETTINGS) {
        Ok(data) => Ok(Some(data)),
        Err(Error::Missing) => Ok(None),
        Err(_) => Err(INVALID),
    }
}

/// A separately launched Claude process does not inherit the desktop's
/// preview environment. Bind both callbacks to the installation that added
/// them. A removed, replaced or interrupted registration never falls back.
pub fn registered_root(folder: &Path, mac: bool, id: &str) -> Result<PathBuf, &'static str> {
    if !folder.is_absolute() || id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(INVALID);
    }
    let executable = std::env::current_exe().map_err(|_| INVALID)?;
    let journal = Journal::parse(&optional(&folder.join(SIDECAR))?.ok_or(INVALID)?)?;
    let contents = optional(&folder.join("settings.json"))?.ok_or(INVALID)?;
    let settings: Value = serde_json::from_slice(&contents).map_err(|_| INVALID)?;
    for target in journal.targets {
        if target.executable != executable
            || target.mac_output.is_some() != mac
            || target.registration()?.as_deref() != Some(id)
        {
            continue;
        }
        let (status, start) = target.commands()?;
        let start = start.ok_or(INVALID)?;
        let configured = &settings["statusLine"];
        if configured["type"] == "command"
            && configured["command"] == status
            && settings["hooks"]["SessionStart"]
                .as_array()
                .is_some_and(|entries| {
                    entries.iter().any(|entry| {
                        entry["hooks"].as_array().is_some_and(|hooks| {
                            hooks
                                .iter()
                                .any(|hook| hook["type"] == "command" && hook["command"] == start)
                        })
                    })
                })
        {
            return target.preview_root.ok_or(INVALID);
        }
    }
    Err(INVALID)
}

fn bytes(value: &impl Serialize) -> Result<Vec<u8>, &'static str> {
    let data = serde_json::to_vec_pretty(value).map_err(|_| INVALID)?;
    if data.len() > MAX_SETTINGS {
        return Err(INVALID);
    }
    Ok(data)
}

fn commit(path: &Path, before: &Option<Vec<u8>>, next: &[u8]) -> Result<(), &'static str> {
    if &optional(path)? != before {
        return Err(BUSY);
    }
    if let Some(previous) = before {
        if previous != next {
            write_atomic(path, next).map_err(|_| WRITE)?;
        }
    } else if !write_once(path, next).map_err(|_| WRITE)? {
        return Err(BUSY);
    }
    Ok(())
}

impl Settings {
    fn acquire(folder: &Path) -> Result<Self, &'static str> {
        if !folder.is_absolute() {
            return Err(INVALID);
        }
        let path = folder.join("settings.json");
        let sidecar = folder.join(SIDECAR);
        let gate = folder.join("settings.json.coderim-preview.lock");
        write_once(&gate, b"").map_err(|_| WRITE)?;
        let lease = File::options()
            .read(true)
            .write(true)
            .open(&gate)
            .map_err(|_| BUSY)?;
        lease.try_lock().map_err(|_| BUSY)?;
        let before = optional(&path)?;
        let root = match &before {
            Some(data) => serde_json::from_slice(data).map_err(|_| INVALID)?,
            None => json!({}),
        };
        if !root.is_object() {
            return Err(INVALID);
        }
        let journal_before = optional(&sidecar)?;
        let state = journal_before.as_deref().map(Journal::parse).transpose()?;
        Ok(Self {
            path,
            sidecar,
            before,
            journal_before,
            root,
            state,
            _lease: lease,
        })
    }

    fn installed(&self, target: &Target) -> Result<bool, &'static str> {
        let current = self
            .root
            .get("statusLine")
            .and_then(|v| v.get("command"))
            .and_then(Value::as_str);
        let (status, _) = target.commands()?;
        Ok(current == Some(status.as_str()))
    }

    fn remove_starts(&mut self, managed: &[String]) -> Result<(), &'static str> {
        let Some(hooks) = self.root.get_mut("hooks").filter(|v| !v.is_null()) else {
            return Ok(());
        };
        let Some(starts) = hooks.get_mut("SessionStart").filter(|v| !v.is_null()) else {
            return Ok(());
        };
        let entries = starts.as_array_mut().ok_or(INVALID)?;
        let mut removed = false;
        entries.retain_mut(|entry| {
            let Some(list) = entry.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let count = list.len();
            list.retain(|handler| {
                !handler
                    .get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|v| managed.iter().any(|owned| owned == v))
            });
            if list.len() == count {
                return true;
            }
            removed = true;
            !list.is_empty()
        });
        if removed && entries.is_empty() {
            let map = hooks.as_object_mut().ok_or(INVALID)?;
            map.remove("SessionStart");
            if map.is_empty() {
                self.root.as_object_mut().ok_or(INVALID)?.remove("hooks");
            }
        }
        Ok(())
    }

    fn add_start(&mut self, command: &str) -> Result<(), &'static str> {
        if self.root["hooks"].is_null() {
            self.root["hooks"] = json!({});
        }
        let hooks = self.root["hooks"].as_object_mut().ok_or(INVALID)?;
        let starts = hooks.entry("SessionStart").or_insert_with(|| json!([]));
        if starts.is_null() {
            *starts = json!([]);
        }
        starts.as_array_mut().ok_or(INVALID)?.push(json!({
            "hooks":[{"type":"command","command":command}]
        }));
        Ok(())
    }

    fn targets(&self, current: &Target) -> Vec<Target> {
        self.state
            .as_ref()
            .map(|s| s.targets.clone())
            .unwrap_or_else(|| vec![current.clone()])
    }
}

fn start_commands(targets: &[Target]) -> Result<Vec<String>, &'static str> {
    let mut list = Vec::new();
    for target in targets {
        if let Some(start) = target.commands()?.1 {
            list.push(start);
        }
    }
    Ok(list)
}

pub fn install(folder: &Path, target: Target, replace: bool) -> Result<(), &'static str> {
    let (status, start) = target.commands()?;
    let mut settings = Settings::acquire(folder)?;
    let managed = settings.targets(&target);
    let mut previous = None;
    for candidate in &managed {
        if settings.installed(candidate)? {
            previous = Some(candidate.clone());
            break;
        }
    }
    if !replace && previous.is_none() && !settings.root["statusLine"].is_null() {
        return Err("An existing status line needs explicit --replace-statusline approval.");
    }
    let mut journal = settings.state.take().unwrap_or_else(|| Journal {
        version: 1,
        had_status: previous.is_none() && settings.root.get("statusLine").is_some(),
        original: if previous.is_none() {
            settings.root.get("statusLine").cloned()
        } else {
            None
        },
        targets: Vec::new(),
    });
    journal.targets = previous
        .into_iter()
        .filter(|existing| existing != &target)
        .collect();
    journal.targets.push(target);
    settings.root["statusLine"] = json!({"type":"command","command":status});
    settings.remove_starts(&start_commands(&managed)?)?;
    if let Some(start) = start {
        settings.add_start(&start)?;
    }
    let next = bytes(&settings.root)?;
    let recover = bytes(&journal)?;
    commit(&settings.sidecar, &settings.journal_before, &recover)?;
    commit(&settings.path, &settings.before, &next)
}

pub fn uninstall(folder: &Path, target: Target) -> Result<(), &'static str> {
    if !folder.try_exists().map_err(|_| INVALID)? {
        return Ok(());
    }
    let mut settings = Settings::acquire(folder)?;
    let managed = settings.targets(&target);
    let original = settings.root.clone();
    for candidate in &managed {
        if settings.installed(candidate)? {
            if let Some(state) = settings.state.as_ref().filter(|s| s.had_status) {
                settings.root["statusLine"] = state.original.clone().unwrap_or(Value::Null);
            } else {
                settings
                    .root
                    .as_object_mut()
                    .ok_or(INVALID)?
                    .remove("statusLine");
            }
            break;
        }
    }
    settings.remove_starts(&start_commands(&managed)?)?;
    if settings.root != original {
        commit(&settings.path, &settings.before, &bytes(&settings.root)?)?;
    }
    if settings.journal_before.is_some() {
        if optional(&settings.sidecar)? != settings.journal_before {
            return Err(BUSY);
        }
        fs::remove_file(&settings.sidecar).map_err(|_| WRITE)?;
    }
    Ok(())
}
