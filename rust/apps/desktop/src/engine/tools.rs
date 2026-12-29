//! Explicitly open a new instance under an already verified configuration.
//! Only a short-lived local request crosses the terminal boundary. The running
//! editor, its login files, and shell startup files remain untouched.
use super::*;
use coderim_runtime::{
    accounts::{Account, Probe, Review},
    settings::Monitor,
};
use serde::{Deserialize, Serialize};
use std::{path::Path, process::Command};

fn permitted(paths: &Paths, id: &str) -> Result<PathBuf> {
    if !matches!(id, "claude" | "codex") {
        return Err("Unsupported tool".into());
    }
    Ok(paths.root.join(format!(".open-{id}.json")))
}

/// Keep the profile shown on the confirmation screen in memory. The terminal
/// receives only opaque references, never a profile path or a display name.
#[derive(Clone, PartialEq)]
pub(super) struct Launch {
    provider: String,
    key: String,
    account: Account,
    before: Monitor,
}

impl Launch {
    fn label(&self) -> String {
        format!("{} · {}", self.account.label, self.account.workspace)
    }

    fn review(&self) -> Review {
        Review {
            provider: self.provider.clone(),
            target: Some(self.key.clone()),
            account: self.account.clone(),
            before: self.before.clone(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Permit {
    issued: i64,
    namespace: String,
    monitor: String,
    key: String,
    account_scope: String,
}

struct Grant {
    prefs: Settings,
    permit: Permit,
}

fn allows_launch(prefs: &Settings, profile: Profile, id: &str, key: &str) -> bool {
    !prefs.privacy
        && prefs.ordered.iter().any(|item| item == id)
        && prefs.monitors.get(id).is_some_and(|m| {
            !m.paused
                && m.accounts.iter().any(|item| item == key)
                && (profile == Profile::Mac || m.selected.as_deref() == Some(key))
        })
}

fn authorize(paths: &Paths, prefs: &Settings, launch: &Launch, now: i64) -> Result<()> {
    let id = &launch.provider;
    let path = permitted(paths, id)?;
    if !allows_launch(prefs, paths.profile, id, &launch.key)
        || prefs.monitors.get(id) != Some(&launch.before)
    {
        return Err("No active profile".into());
    }
    if let Ok(raw) = read_bounded(&path, 1024) {
        // A pending request from an older Preview still owns its 90-second
        // window. It cannot be mistaken for a newly approved profile.
        let at = match serde_json::from_slice::<Permit>(&raw) {
            Ok(previous) => previous.issued,
            Err(_) => serde_json::from_slice::<(i64, String, String)>(&raw)?.0,
        };
        if (0..90).contains(&now.saturating_sub(at)) {
            return Err("A terminal request is already pending".into());
        }
        fs::remove_file(&path)?;
    }
    let permit = Permit {
        issued: now,
        namespace: prefs.namespace.clone(),
        monitor: launch.before.scope(),
        key: launch.key.clone(),
        account_scope: launch.account.scope.clone(),
    };
    if !contract::write_once(&path, &serde_json::to_vec(&permit)?)? {
        return Err("A terminal request is already pending".into());
    }
    Ok(())
}

fn consume(paths: &Paths, id: &str, now: i64) -> Result<Grant> {
    let path = permitted(paths, id)?;
    let raw = read_bounded(&path, 1024)?;
    fs::remove_file(&path)?;
    let permit: Permit = serde_json::from_slice(&raw)?;
    let prefs = Settings::existing(&paths.root)?;
    if !allows_launch(&prefs, paths.profile, id, &permit.key)
        || permit.namespace != prefs.namespace
        || permit.monitor != prefs.monitors[id].scope()
        || !(0..90).contains(&now.saturating_sub(permit.issued))
    {
        return Err("Expired or changed selection".into());
    }
    Ok(Grant { prefs, permit })
}

fn launch_command(id: &str, program: &Path, account: &Account, home: &Path) -> Result<Command> {
    if !program.is_absolute()
        || !program.is_file()
        || !account.folder.is_absolute()
        || !fs::symlink_metadata(&account.folder)?.is_dir()
    {
        return Err("Missing tool or account folder".into());
    }
    let mut command = Command::new(program);
    command.current_dir(home).env_clear();
    // Avoid inheriting credentials, endpoint overrides or another tool profile.
    for key in [
        "PATH",
        "USER",
        "LOGNAME",
        "TERM",
        "TERM_PROGRAM",
        "COLORTERM",
        "SHELL",
        "TMPDIR",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "SystemRoot",
        "SystemDrive",
        "LOCALAPPDATA",
        "APPDATA",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "WINDIR",
        "COMSPEC",
        "TEMP",
        "TMP",
        "USERNAME",
        "PATHEXT",
        "HOMEDRIVE",
        "HOMEPATH",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "no_proxy",
    ] {
        if let Some(s) = std::env::var_os(key) {
            command.env(key, s);
        }
    }
    command.env("HOME", home);
    #[cfg(windows)]
    command.env("USERPROFILE", home);
    match id {
        "codex" => {
            command.env("CODEX_HOME", &account.folder);
        }
        "claude" if !account.default_folder => {
            command.env("CLAUDE_CONFIG_DIR", &account.folder);
        }
        "claude" if account.folder == home.join(".claude") => {}
        _ => return Err("Invalid tool profile".into()),
    }
    Ok(command)
}

fn prepared(
    paths: &Paths,
    id: &str,
    grant: &Grant,
    vault: &dyn Vault,
    probe: Probe,
    resolver: impl FnOnce(&providers::Request) -> Result<PathBuf>,
) -> Result<Command> {
    let Grant { prefs, permit } = grant;
    let m = prefs.monitors.get(id).ok_or("Missing profile")?;
    let key = &permit.key;
    let account = Account::load(vault, id, key).map_err(|_| "Profile unavailable")?;
    if account.scope != permit.account_scope {
        return Err("Profile changed".into());
    }
    let review = Review {
        provider: id.into(),
        target: Some(key.into()),
        account: account.clone(),
        before: m.clone(),
    };
    let mut request = providers::Request::new(id, paths.profile, &paths.root);
    request.config = vault.config(id, m)?;
    let tool = resolver(&request)?;
    if id == "codex" {
        request.config.insert(
            "codex_path".into(),
            tool.to_str().ok_or("Invalid executable path")?.into(),
        );
    }
    account.apply(&mut request).map_err(|_| "Invalid account")?;
    let actual = probe(&request).map_err(|_| "Account unavailable")?;
    if actual.scope != account.scope
        || actual.label != account.label
        || actual.workspace != account.workspace
    {
        return Err("Account changed".into());
    }
    review
        .check_current(&paths.root, prefs, vault)
        .map_err(|_| "Settings changed")?;
    launch_command(id, &tool, &account, &paths.home)
}

pub(super) fn claude_program(home: &Path) -> Result<PathBuf> {
    let binary = if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    };
    let mut dirs = vec![home.join(".local/bin")];
    #[cfg(unix)]
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    #[cfg(windows)]
    dirs.extend(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute()),
    );
    for dir in dirs {
        let file = dir.join(binary);
        if file.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&file)?.permissions().mode();
                if mode & 0o111 == 0 || mode & 0o002 != 0 {
                    continue;
                }
            }
            return Ok(file.canonicalize()?);
        }
    }
    Err("Install the official Claude CLI first".into())
}

pub(crate) fn run_selected(id: &str) -> std::result::Result<(), String> {
    run_once(id).map_err(|_|"Could not open the selected tool. Verify the CLI installation and the profile in CodeRim Preview.".into())
}

fn run_once(id: &str) -> Result<()> {
    let paths = Paths::native()?;
    let grant = consume(&paths, id, Timestamp::now().as_second())?;
    let vault = SystemVault::new(&grant.prefs.namespace)?;
    let mut command = prepared(&paths, id, &grant, &vault, providers::identity, |request| {
        if id == "codex" {
            providers::codex_program(request).map_err(|_| "Codex unavailable".into())
        } else {
            claude_program(&paths.home)
        }
    })?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        command.creation_flags(CREATE_NEW_CONSOLE).spawn()?;
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().into())
    }
}

#[cfg(target_os = "macos")]
fn launcher(paths: &Paths, id: &str) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let name = match id {
        "codex" => "LaunchCodex.command",
        "claude" => "LaunchClaude.command",
        _ => return Err("Unsupported tool".into()),
    };
    if !paths.helpers.ends_with("Contents/Helpers") {
        return Err("Missing application bundle".into());
    }
    let folder = paths.helpers.parent().ok_or("No bundle")?.join("Resources");
    if !fs::symlink_metadata(&folder)?.is_dir() {
        return Err("Missing launch resources".into());
    }
    let file = folder.join(name);
    let attr = fs::symlink_metadata(&file)?;
    if !attr.is_file() || attr.permissions().mode() & 0o111 == 0 {
        return Err("Missing launch helper".into());
    }
    Ok(file)
}

#[cfg(target_os = "macos")]
fn start(paths: &Paths, id: &str) -> Result<()> {
    // Finder starts Terminal in the user's normal profile. A custom preview
    // directory may refer to a test installation, so never mix the two.
    if std::env::var_os("CODERIM_PREVIEW_DATA_DIR").is_some() {
        return Err("Open profiles from the installed preview".into());
    }
    let file = launcher(paths, id)?;
    let status = Command::new("/usr/bin/open")
        .args(["-b", "com.apple.Terminal"])
        .arg(file)
        .status()?;
    if !status.success() {
        return Err("Terminal is unavailable".into());
    }
    Ok(())
}
#[cfg(windows)]
fn start(_: &Paths, id: &str) -> Result<()> {
    run_once(id)
}

#[cfg(all(test, not(any(windows, target_os = "macos"))))]
fn start(_: &Paths, _: &str) -> Result<()> {
    Err("Profile launch requires a supported desktop".into())
}

impl App {
    pub(super) fn launch_rows(&self, rows: &mut view::Rows, launch: &Launch) {
        let monitored = match &launch.before.selected {
            Some(key) => self
                .accounts
                .names
                .get(key)
                .map(String::as_str)
                .unwrap_or_else(|| self.text("확인 필요", "Needs verification")),
            None => self.text("기본 로그인", "Default login"),
        };
        rows.info("감시 프로필", "Monitored profile", monitored);
        rows.info("새 CLI에서 사용할 계정", "New CLI profile", launch.label());
        if self.active_tool(&launch.provider) {
            rows.info(
                "진행 중인 작업",
                "Active sessions",
                self.text(
                    "기존 작업은 현재 프로필에서 계속 실행됩니다.",
                    "Active tasks will continue under their existing profile.",
                ),
            );
        }
    }

    pub(super) fn review_tool(&mut self, id: &str, arg: &str) -> Result<()> {
        let Some(monitor) = self.prefs.monitors.get(id) else {
            return Ok(());
        };
        let key = match self.paths.profile {
            Profile::Mac => arg,
            Profile::Windows if arg.is_empty() && !self.active_tool(id) => {
                monitor.selected.as_deref().unwrap_or_default()
            }
            _ => return Ok(()),
        };
        if !allows_launch(&self.prefs, self.paths.profile, id, key) {
            return Ok(());
        }
        let account =
            Account::load(self.vault.as_ref(), id, key).map_err(|_| "Profile unavailable")?;
        let launch = Launch {
            provider: id.into(),
            key: key.into(),
            account,
            before: monitor.clone(),
        };
        if self.paths.profile == Profile::Mac
            && self.accounts.names.get(key) != Some(&launch.label())
        {
            self.message(
                "프로필이 변경되었습니다. 계정 창을 다시 여세요.",
                "Profile changed. Reopen the accounts window.",
            );
            return Ok(());
        }
        self.pending = Some(Pending::OpenTool(Box::new(launch)));
        Ok(())
    }

    pub(super) fn open_tool(&mut self, launch: Box<Launch>) -> Result<()> {
        self.launch_with(launch, start)
    }

    fn launch_with(
        &mut self,
        launch: Box<Launch>,
        start: impl FnOnce(&Paths, &str) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let id = &launch.provider;
        if self.prefs.privacy
            || !self.accounts.visible
            || self.accounts.owner.as_ref() != Some(id)
            || self.accounts.job.busy()
            || (self.paths.profile == Profile::Windows && self.active_tool(id))
        {
            return Ok(());
        }
        launch
            .review()
            .check_current(&self.paths.root, &self.prefs, self.vault.as_ref())
            .map_err(|_| "Profile changed")?;
        let ticket = self.launch_job.begin();
        let post = self.post.clone();
        let paths = self.paths.clone();
        let prefs = self.prefs.clone();
        if !self.network.submit(move || {
            let id = &launch.provider;
            let mut ok = false;
            if ticket.active()
                && authorize(&paths, &prefs, &launch, Timestamp::now().as_second()).is_ok()
            {
                ok = ticket.active() && start(&paths, id).is_ok();
                if !ok && let Ok(file) = permitted(&paths, id) {
                    let _ = fs::remove_file(file);
                }
            }
            post.send(Completed::OpenedTool(
                ticket,
                launch.provider,
                launch.before.scope(),
                ok,
            ));
        }) {
            self.launch_job.cancel();
            return Err("Could not start the terminal request".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod saved;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::{Memory, paths, probe_fixture};

    #[cfg(target_os = "macos")]
    #[test]
    fn terminal_scripts_are_executable_bundle_resources() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let mut p = paths(&dir, Profile::Mac);
        assert!(launcher(&p, "codex").is_err());
        p.helpers = p.home.join("CodeRim.app/Contents/Helpers");
        let resources = p.helpers.parent().unwrap().join("Resources");
        fs::create_dir_all(&resources).unwrap();
        let regular = resources.join("LaunchCodex.command");
        fs::write(&regular, "#!/bin/sh\nexit 0").unwrap();
        fs::set_permissions(&regular, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(launcher(&p, "codex").is_err());
        fs::set_permissions(&regular, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(launcher(&p, "codex").unwrap(), regular);
        symlink(&regular, resources.join("LaunchClaude.command")).unwrap();
        assert!(launcher(&p, "claude").is_err());
    }

    #[test]
    fn terminal_action_is_explicit_short_lived_and_rechecks_the_saved_identity() {
        if let Some(key) = std::env::var_os("CODERIM_FIXTURE_EXPECT_PROFILE") {
            let home = PathBuf::from(std::env::var_os("HOME").unwrap());
            assert_eq!(
                std::env::current_dir().unwrap().canonicalize().unwrap(),
                home.canonicalize().unwrap()
            );
            let folder = PathBuf::from(std::env::var_os(key).unwrap());
            assert_eq!(folder, home.join("Example user's selected config"));
            for name in [
                "OPENAI_API_KEY",
                "ANTHROPIC_API_KEY",
                "CLAUDE_CODE_OAUTH_TOKEN",
            ] {
                assert!(std::env::var_os(name).is_none());
            }
            assert_eq!(
                fs::read_to_string(folder.join("identity.mock")).unwrap(),
                "a-private"
            );
            println!("fixture child received the selected profile");
            return;
        }
        for profile in [Profile::Mac, Profile::Windows] {
            for id in ["codex", "claude"] {
                let dir = tempfile::tempdir().unwrap();
                let p = paths(&dir, profile);
                fs::create_dir(&p.root).unwrap();
                let (mut settings, _) = Settings::load(&p.root).unwrap();
                settings.connect(id).unwrap();
                let folder = p.home.join("Example user's selected config");
                fs::create_dir(&folder).unwrap();
                let label = folder.join("identity.mock");
                fs::write(&label, "a-private").unwrap();
                let vault = Memory::default();
                let req = providers::Request::new(id, profile, &p.root);
                let account =
                    coderim_runtime::accounts::identify(req, folder.clone(), false, probe_fixture)
                        .unwrap();
                let m = settings.monitor(id).unwrap();
                let key = account.save(&vault, id, m).unwrap();
                m.selected = Some(key.clone());
                let launch = Launch {
                    provider: id.into(),
                    key,
                    account,
                    before: m.clone(),
                };
                settings.save(&p.root).unwrap();
                assert!(consume(&p, id, 50).is_err());
                authorize(&p, &settings, &launch, 50).unwrap();
                assert!(authorize(&p, &settings, &launch, 51).is_err());
                assert!(consume(&p, id, 140).is_err());
                authorize(&p, &settings, &launch, 151).unwrap();
                let bytes = fs::read_to_string(permitted(&p, id).unwrap()).unwrap();
                assert!(!bytes.contains("private") && !bytes.contains("config"));
                let grant = consume(&p, id, 152).unwrap();
                assert_eq!(grant.prefs, settings);
                assert!(consume(&p, id, 152).is_err());
                let fake = std::env::current_exe().unwrap();
                let prepare =
                    || prepared(&p, id, &grant, &vault, probe_fixture, |_| Ok(fake.clone()));
                let cmd = prepare().unwrap();
                assert_eq!(cmd.get_args().count(), 0);
                let env = cmd.get_envs().collect::<BTreeMap<_, _>>();
                let key = if id == "codex" {
                    "CODEX_HOME"
                } else {
                    "CLAUDE_CONFIG_DIR"
                };
                assert_eq!(env[std::ffi::OsStr::new(key)], Some(folder.as_os_str()));
                for key in [
                    "OPENAI_API_KEY",
                    "ANTHROPIC_API_KEY",
                    "CLAUDE_CODE_OAUTH_TOKEN",
                ] {
                    assert!(!env.contains_key(std::ffi::OsStr::new(key)));
                }
                let child = prepare()
                    .unwrap()
                    .env("CODERIM_FIXTURE_EXPECT_PROFILE", key)
                    .args([
                        "--nocapture",
                        "terminal_action_is_explicit_short_lived_and_rechecks_the_saved_identity",
                    ])
                    .output()
                    .unwrap();
                assert!(
                    child.status.success(),
                    "{}",
                    String::from_utf8_lossy(&child.stderr)
                );
                assert!(
                    String::from_utf8_lossy(&child.stdout)
                        .contains("fixture child received the selected profile")
                );
                fs::write(&label, "b-changed").unwrap();
                assert!(prepare().is_err());
                assert_eq!(fs::read_to_string(&label).unwrap(), "b-changed");
                authorize(&p, &settings, &launch, 202).unwrap();
                let mut private = settings.clone();
                private.privacy = true;
                private.save(&p.root).unwrap();
                assert!(consume(&p, id, 203).is_err());
                assert!(authorize(&p, &private, &launch, 204).is_err());
            }
        }
    }
}
