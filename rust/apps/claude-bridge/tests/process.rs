//! Exercise only disposable Claude configuration trees. Never run a command
//! read from settings, and never invoke Claude or a network endpoint.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::TempDir;

struct Sandbox {
    root: TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("config")).unwrap();
        Self { root }
    }
    fn path(&self) -> &Path {
        self.root.path()
    }
    fn run(&self, args: &[&str], input: &[u8], code: i32) -> String {
        self.invoke(args, input, code, Some(&self.path().join("preview")))
    }
    fn invoke(&self, args: &[&str], input: &[u8], code: i32, preview: Option<&Path>) -> String {
        let mut command = Command::new(env!("CARGO_BIN_EXE_coderim-claude-bridge"));
        if let Some(preview) = preview {
            command.env("CODERIM_PREVIEW_DATA_DIR", preview);
        } else {
            command.env_remove("CODERIM_PREVIEW_DATA_DIR");
        }
        let mut process = command
            .args(args)
            .env("CLAUDE_CONFIG_DIR", self.path().join("config"))
            .env("CODERIM_DATA_DIR", self.path().join("stable"))
            .env("LOCALAPPDATA", self.path().join("local"))
            .env("APPDATA", self.path().join("roaming"))
            .env("CODEX_HOME", self.path().join("codex"))
            .env("HOME", self.path())
            .env("USERPROFILE", self.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input_result = process.stdin.take().unwrap().write_all(input);
        let result = process.wait_with_output().unwrap();
        assert_eq!(
            result.status.code(),
            Some(code),
            "{args:?} {}",
            String::from_utf8_lossy(&result.stderr)
        );
        if code == 0 {
            input_result.unwrap();
            assert!(result.stderr.is_empty());
        }
        let out = String::from_utf8(result.stdout).unwrap();
        assert!(!out.contains("synthetic-private"));
        assert!(
            !String::from_utf8(result.stderr)
                .unwrap()
                .contains("synthetic-private")
        );
        out
    }
    fn settings(&self) -> Value {
        serde_json::from_slice(&fs::read(self.path().join("config/settings.json")).unwrap())
            .unwrap()
    }
    fn set(&self, value: &Value) {
        fs::write(
            self.path().join("config/settings.json"),
            serde_json::to_vec(value).unwrap(),
        )
        .unwrap();
    }
    fn login(&self, id: &str) {
        let credential = json!({
            "claudeAiOauth":{"accessToken":"synthetic-private-marker","refreshToken":"synthetic-private-refresh",
                "expiresAt":2000000000000i64,"scopes":["user:inference"]}
        });
        let account = json!({"oauthAccount":{
            "emailAddress":format!("synthetic-private-{id}@example.invalid"),
            "organizationUuid":"fixture-org","accountUuid":format!("fixture-{id}")
        }});
        fs::write(
            self.path().join("config/.credentials.json"),
            credential.to_string(),
        )
        .unwrap();
        fs::write(self.path().join("config/.claude.json"), account.to_string()).unwrap();
    }
}

#[test]
fn registered_callbacks_use_their_own_root_and_reject_removed_or_edited_bindings() {
    for mac in [false, true] {
        let env = Sandbox::new();
        env.login("A");
        let preview = env.path().join("preview 한글");
        let elsewhere = env.path().join("other");
        let install = if mac {
            "--install-mac"
        } else {
            "claude-connect"
        };
        let remove = if mac {
            "--remove-mac"
        } else {
            "claude-disconnect"
        };
        let start = if mac {
            "--session-mac"
        } else {
            "claude-session-start"
        };
        let output = preview.join(if mac {
            "Claude/ClaudeLimits.json"
        } else {
            "claude-limits.json"
        });
        let marker = format!(
            "--preview-registration={:X}",
            Sha256::digest(preview.to_str().unwrap().as_bytes())
        );
        let callback = if mac {
            vec![marker.as_str(), "--output", output.to_str().unwrap()]
        } else {
            vec![marker.as_str(), "claude-status"]
        };
        env.invoke(&[install], b"", 0, Some(&preview));
        let settings = env.settings();
        let commands = &settings["hooks"]["SessionStart"][0]["hooks"];
        assert!(
            commands[0]["command"]
                .as_str()
                .unwrap()
                .ends_with(&format!("{marker} {start}"))
        );
        assert!(
            settings["statusLine"]["command"]
                .as_str()
                .unwrap()
                .contains(&marker)
        );
        let input = br#"{"session_id":"one","rate_limits":{"five_hour":{"used_percentage":33}}}"#;
        env.invoke(&[&marker, start], input, 0, None);
        env.invoke(&callback, input, 0, Some(&elsewhere));
        let before = fs::read(&output).unwrap();
        let wrong = format!("--preview-registration={}", "0".repeat(64));
        env.invoke(&[&wrong, start], input, 1, None);
        env.invoke(&[&marker, remove], b"", 2, None);

        // A registration on its own cannot authorize a redirected destination.
        let path = env
            .path()
            .join("config/settings.json.coderim-preview-state.json");
        let saved = fs::read(&path).unwrap();
        let mut changed: Value = serde_json::from_slice(&saved).unwrap();
        changed["targets"][0]["preview_root"] = json!(env.path().join("stable"));
        fs::write(&path, changed.to_string()).unwrap();
        env.invoke(&[&marker, start], input, 1, None);
        fs::write(&path, &saved).unwrap();
        let mut edited = settings.clone();
        edited["hooks"]["SessionStart"] = json!([]);
        env.set(&edited);
        env.invoke(&callback, input, 1, None);
        env.set(&settings);
        env.invoke(&[remove], b"", 0, None);
        env.invoke(&callback, input, 1, Some(&elsewhere));
        assert_eq!(fs::read(&output).unwrap(), before);
        assert!(!elsewhere.exists());
        assert!(!env.path().join("stable").exists());
        assert!(!env.path().join("local/CodeRim Preview").exists());
        assert!(
            !env.path()
                .join("Library/Application Support/CodeRim Preview")
                .exists()
        );
    }
}

#[test]
fn old_callback_journals_upgrade_without_forgetting_the_original_status_line() {
    let env = Sandbox::new();
    let original = json!({"statusLine":{"type":"command","command":"user-owned"}});
    env.set(&original);
    env.run(&["claude-connect", "--replace-statusline"], b"", 0);
    let path = env
        .path()
        .join("config/settings.json.coderim-preview-state.json");
    let mut old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    old["targets"][0]
        .as_object_mut()
        .unwrap()
        .remove("preview_root")
        .unwrap();
    fs::write(&path, old.to_string()).unwrap();
    let executable = old["targets"][0]["executable"].as_str().unwrap();
    let mut settings = env.settings();
    settings["statusLine"]["command"] = json!(format!("\"{executable}\" claude-status"));
    settings["hooks"]["SessionStart"][0]["hooks"][0]["command"] =
        json!(format!("\"{executable}\" claude-session-start"));
    env.set(&settings);
    env.run(&["claude-connect"], b"", 0);
    assert_eq!(
        env.settings()["hooks"]["SessionStart"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    env.run(&["claude-disconnect"], b"", 0);
    assert_eq!(env.settings(), original);
}

#[test]
fn explicit_connect_reconnect_and_disconnect_restore_only_the_original_status() {
    let env = Sandbox::new();
    let original = json!({
        "statusLine":{"type":"command","command":"custom-status"},
        "hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"custom-start"}]}]},
        "otherSetting":"unchanged"
    });
    env.set(&original);
    env.run(&["claude-connect"], b"", 1);
    assert_eq!(env.settings(), original);
    env.run(&["claude-connect", "--replace-statusline"], b"", 0);
    let installed = env.settings();
    assert!(
        installed["statusLine"]["command"]
            .as_str()
            .unwrap()
            .ends_with(" claude-status")
    );
    assert_eq!(
        installed["hooks"]["SessionStart"].as_array().unwrap().len(),
        2
    );
    env.run(&["claude-connect"], b"", 0);
    assert_eq!(env.settings(), installed);
    let mut edited = installed;
    edited["userEdit"] = json!(true);
    env.set(&edited);
    env.run(&["claude-disconnect"], b"", 0);
    let mut expected = original;
    expected["userEdit"] = json!(true);
    assert_eq!(env.settings(), expected);
    env.run(&["claude-disconnect"], b"", 0);
    assert_eq!(env.settings(), expected);
    assert!(
        !env.path()
            .join("config/settings.json.coderim-preview-state.json")
            .exists()
    );
}

#[test]
fn user_edits_win_even_after_install_or_approved_reconnect() {
    let env = Sandbox::new();
    let first = json!({"statusLine":"noncommand-original"});
    env.set(&first);
    env.run(&["claude-connect", "--replace-statusline"], b"", 0);
    let mut edited = env.settings();
    edited["statusLine"] = json!({"type":"command","command":"user-edited-status"});
    env.set(&edited);
    env.run(&["claude-connect"], b"", 1);
    assert_eq!(env.settings(), edited);
    env.run(&["claude-connect", "--replace-statusline"], b"", 0);
    env.run(&["claude-disconnect"], b"", 0);
    assert_eq!(env.settings(), first);
    env.run(&["claude-connect", "--replace-statusline"], b"", 0);
    env.set(&edited);
    env.run(&["claude-disconnect"], b"", 0);
    assert_eq!(
        env.settings(),
        json!({"statusLine":{"type":"command","command":"user-edited-status"}})
    );
}

#[test]
fn invalid_settings_active_writer_and_corrupt_recovery_never_overwrite() {
    let env = Sandbox::new();
    for value in [
        json!([]),
        json!("not an object"),
        json!({"hooks":3}),
        json!({"hooks":{"SessionStart":{}}}),
    ] {
        env.set(&value);
        env.run(&["claude-connect"], b"", 1);
        assert_eq!(env.settings(), value);
    }
    let settings = json!({"statusLine":null});
    env.set(&settings);
    let lease = fs::File::options()
        .read(true)
        .write(true)
        .open(env.path().join("config/settings.json.coderim-preview.lock"))
        .unwrap();
    lease.try_lock().unwrap();
    env.run(&["claude-connect"], b"", 1);
    assert_eq!(env.settings(), settings);
    drop(lease);
    env.run(&["claude-connect"], b"", 0);
    env.run(&["claude-disconnect"], b"", 0);
    assert_eq!(env.settings(), settings);
    env.run(&["claude-connect"], b"", 0);
    let installed = env.settings();
    fs::write(
        env.path()
            .join("config/settings.json.coderim-preview-state.json"),
        b"{broken",
    )
    .unwrap();
    env.run(&["claude-disconnect"], b"", 1);
    assert_eq!(env.settings(), installed);
}

#[test]
fn sessions_remain_bound_across_changes_and_public_payload_is_projected() {
    let env = Sandbox::new();
    env.login("A");
    let snapshot = env.path().join("preview/claude-limits.json");
    let input = |id: &str| {
        json!({"session_id":id,
            "conversation":"synthetic-private-body",
            "rate_limits":{
                "five_hour":{"used_percentage":53,"resets_at":1960000000},
                "seven_day":{"used_percentage":150},
                "unknown":{"used_percentage":0}
            }
        })
        .to_string()
    };
    let a = input("synthetic-private-session-a");
    let b = input("synthetic-private-session-b");
    env.run(&["claude-status"], a.as_bytes(), 0);
    assert!(!snapshot.exists());
    env.run(&["claude-session-start"], a.as_bytes(), 0);
    env.run(&["claude-status"], a.as_bytes(), 0);
    let original = fs::read_to_string(&snapshot).unwrap();
    assert!(!original.contains("synthetic-private"));
    let parsed: Value = serde_json::from_str(&original).unwrap();
    assert_eq!(
        parsed["rate_limits"]["five_hour"]["used_percentage"],
        json!(53.0)
    );
    assert!(parsed["rate_limits"].get("seven_day").is_none());
    env.login("B");
    env.run(&["claude-session-start"], a.as_bytes(), 0);
    env.run(&["claude-status"], a.as_bytes(), 0);
    assert_eq!(fs::read_to_string(&snapshot).unwrap(), original);
    env.run(&["claude-session-start"], b.as_bytes(), 0);
    env.run(&["claude-status"], b.as_bytes(), 0);
    let current = fs::read_to_string(&snapshot).unwrap();
    let now: Value = serde_json::from_str(&current).unwrap();
    assert_ne!(now["accountScope"], parsed["accountScope"]);
    fs::remove_file(env.path().join("config/.credentials.json")).unwrap();
    env.run(&["claude-status"], b.as_bytes(), 0);
    assert_eq!(fs::read_to_string(&snapshot).unwrap(), current);
}

#[test]
fn mac_preview_path_rate_projection_and_restore() {
    let env = Sandbox::new();
    let original = json!({"statusLine":{"type":"command","command":"user-owned"}});
    env.set(&original);
    env.run(&["--install-mac"], b"", 1);
    env.run(&["--install-mac", "--replace-statusline"], b"", 0);
    let allowed = env.path().join("preview").join("Claude/ClaudeLimits.json");
    let args = ["--output", allowed.to_str().unwrap()];
    let quoted = args[1].replace('\'', "'\\''");
    assert!(
        env.settings()["statusLine"]["command"]
            .as_str()
            .unwrap()
            .ends_with(&format!(" --output '{quoted}'"))
    );
    env.login("A");
    env.run(&["--session-mac"], br#"{"session_id":"fixture-a"}"#, 0);
    let input=br#"{"session_id":"fixture-a","conversation":"synthetic-private-body","rate_limits":{"five_hour":{"used_percentage":25},"seven_day":{"used_percentage":80,"resets_at":1900000000}}}"#;
    env.run(
        &[
            "--output",
            env.path().join("outside.json").to_str().unwrap(),
        ],
        input,
        2,
    );
    assert!(!env.path().join("outside.json").exists());
    let waiting = env.run(&args, b"{}", 0);
    assert!(waiting.contains("first response"));
    assert!(!allowed.exists());
    assert_eq!(env.run(&args, input, 0).trim(), "5h 75% left · 7d 20% left");
    let saved = fs::read_to_string(&allowed).unwrap();
    assert!(!saved.contains("synthetic-private"));
    let row: Value = serde_json::from_str(&saved).unwrap();
    assert!(row["fetchedAt"].is_number());
    assert_eq!(row["fiveHour"]["usedPercentage"], json!(25.0));
    assert_eq!(row["sevenDay"]["resetsAt"], json!(1900000000.0));
    env.run(
        &args,
        br#"{"rate_limits":{"five_hour":{"used_percentage":true}}}"#,
        0,
    );
    env.run(&args, &vec![b' '; 1_048_577], 1);
    assert_eq!(fs::read_to_string(&allowed).unwrap(), saved);
    env.login("B");
    env.run(&["--session-mac"], br#"{"session_id":"fixture-a"}"#, 0);
    env.run(&args, input, 0);
    assert_eq!(fs::read_to_string(&allowed).unwrap(), saved);
    env.run(&["--remove-mac"], b"", 0);
    assert_eq!(env.settings(), original);
}

#[cfg(unix)]
#[test]
fn linked_settings_leave_the_target_unchanged() {
    let env = Sandbox::new();
    let other = env.path().join("outside");
    fs::write(&other, b"{}").unwrap();
    std::os::unix::fs::symlink(&other, env.path().join("config/settings.json")).unwrap();
    env.run(&["claude-connect"], b"", 1);
    env.run(&["claude-disconnect"], b"", 1);
    assert_eq!(fs::read(other).unwrap(), b"{}");
}
