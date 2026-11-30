//! Match official hook input to the user's selected CodeRim account without reading provider credentials.
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[path = "../../platform_sha256.rs"]
mod platform;

fn digest(bytes: &[u8]) -> Option<String> {
    use std::fmt::Write as _;
    let mut result = String::with_capacity(64);
    for b in platform::sha256(bytes)? {
        write!(&mut result, "{b:02X}").ok()?;
    }
    Some(result)
}
fn entry(root: &Path, key: &str) -> Option<PathBuf> {
    Some(root.join(format!("{}.bin", digest(key.as_bytes())?)))
}
fn regular(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 == 0
    }
    #[cfg(unix)]
    {
        !metadata.file_type().is_symlink()
    }
}
fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && regular(&m))
}
// Pin Windows ancestors against replacement, including the data and vault directories.
#[cfg(windows)]
fn pin_directories(path: &Path) -> io::Result<Vec<File>> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut guards = Vec::new();
    for parent in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let file = OpenOptions::new()
            .access_mode(0x81)
            .share_mode(3)
            .custom_flags(0x02200000)
            .open(parent)?;
        let m = file.metadata()?;
        if !m.is_dir() || !regular(&m) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        guards.push(file);
    }
    Ok(guards)
}
fn opened(path: &Path, lease: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(lease);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options
            .custom_flags(0x00200000)
            .share_mode(if lease { 0 } else { 1 });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || !regular(&meta) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    #[cfg(unix)]
    if lease {
        file.try_lock().map_err(io::Error::from)?;
    }
    Ok(file)
}
fn read(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let file = opened(path, false).ok()?;
    if file.metadata().ok()?.len() > limit as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= limit).then_some(bytes)
}
fn lock(root: &Path) -> Option<File> {
    let until = Instant::now() + Duration::from_millis(250);
    loop {
        match opened(&root.join(".commit.lock"), true) {
            Ok(file) => return Some(file),
            Err(e)
                if Instant::now() < until
                    && (e.kind() == io::ErrorKind::WouldBlock || e.raw_os_error() == Some(32)) =>
            {
                thread::sleep(Duration::from_millis(5))
            }
            Err(_) => return None,
        }
    }
}

#[derive(PartialEq)]
pub(super) struct Selection {
    root: PathBuf,
    id: String,
    proof: String,
    executable: PathBuf,
    version: String,
    accounts_version: String,
}
impl Selection {
    fn from_vault(root: &Path) -> Option<Self> {
        let raw = read(&entry(root, "official-hook-identity:claude")?, 16384)?;
        let manifest: Value = serde_json::from_slice(&raw).ok()?;
        let field = |k: &str| manifest.get(k)?.as_str();
        let hash = |k: &str| {
            let value = field(k)?;
            (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| value.to_owned())
        };
        let executable = PathBuf::from(field("executable")?);
        if !executable.is_absolute()
            || !executable
                .file_name()?
                .to_str()?
                .eq_ignore_ascii_case("claude.exe")
        {
            return None;
        }
        Some(Self {
            root: root.to_owned(),
            id: hash("id")?,
            proof: hash("proof")?,
            executable,
            version: hash("selectionVersion")?,
            accounts_version: hash("accountsVersion")?,
        })
    }
    fn current(&self) -> bool {
        let valid = |key: &str, version: &str| {
            let file = entry(&self.root, key)?;
            // Only hashes of opaque CodeRim vault entries are used. The hook never decrypts them.
            Some(digest(&read(&file, 1_048_576)?)? == version)
        };
        valid("selected-account:claude", &self.version) == Some(true)
            && valid("official-accounts:claude", &self.accounts_version) == Some(true)
    }
    pub(super) fn capture() -> Option<Self> {
        let data = crate::system::default_path().ok()?.parent()?.to_path_buf();
        if !directory(&data) {
            return None;
        }
        let root = data.join("vault");
        if !directory(&root) {
            return None;
        }
        #[cfg(windows)]
        let _directories = pin_directories(&root).ok()?;
        let _lease = lock(&root)?;
        let selection = Self::from_vault(&root)?;
        selection.current().then_some(selection)
    }
    pub(super) fn official_matches(&self) -> bool {
        let mut command = Command::new(&self.executable);
        command
            .args(["auth", "status"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let Ok(mut child) = command.spawn() else {
            return false;
        };
        let mut output = child.stdout.take().expect("piped output");
        let (sender, receiver) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = output.by_ref().take(16385).read_to_end(&mut bytes);
            let _ = sender.send(bytes);
        });
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            match child.try_wait() {
                Ok(Some(s)) if s.success() => break,
                Ok(Some(_)) => return false,
                Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(8)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
            }
        }
        let Ok(bytes) = receiver.recv_timeout(until.saturating_duration_since(Instant::now()))
        else {
            return false;
        };
        if bytes.len() > 16384 {
            return false;
        }
        let Ok(status) = serde_json::from_slice::<Value>(&bytes) else {
            return false;
        };
        let (Some(email), Some(org)) = (status["email"].as_str(), status["orgId"].as_str()) else {
            return false;
        };
        status["loggedIn"] == true
            && status["authMethod"] == "claude.ai"
            && !email.is_empty()
            && !org.is_empty()
            && !email.contains('\0')
            && !org.contains('\0')
            && digest(format!("{email}\0{org}").as_bytes()).as_ref() == Some(&self.proof)
    }
    pub(super) fn apply(
        &self,
        session: &str,
        quotas: Option<serde_json::Map<String, Value>>,
    ) -> io::Result<()> {
        if session.is_empty() || session.encode_utf16().count() > 256 {
            return Ok(());
        }
        let Some(hash) = digest(session.as_bytes()) else {
            return Ok(());
        };
        let bindings = self.root.join("official-claude-sessions");
        let target = bindings.join(hash);
        let marker = format!("{}\n{}", self.id, self.version);
        // A quota callback alone cannot create or adopt a session, including one opened before a switch.
        if quotas.is_some()
            && (!directory(&bindings) || read(&target, 160).as_deref() != Some(marker.as_bytes()))
        {
            return Ok(());
        }
        // Record the date before the official status subprocess can cross midnight.
        let capture_time = quotas
            .as_ref()
            .filter(|windows| {
                windows
                    .values()
                    .any(|window| window["resets_at"].is_string())
            })
            .map(|_| crate::date::utc_now_iso());
        if !self.official_matches() {
            return Ok(());
        }
        #[cfg(windows)]
        let _directories = pin_directories(&self.root)?;
        let Some(_lease) = lock(&self.root) else {
            return Ok(());
        };
        if !self.current() || Self::from_vault(&self.root).as_ref() != Some(self) {
            return Ok(());
        }
        if let Some(quotas) = quotas {
            if !directory(&bindings) || read(&target, 160).as_deref() != Some(marker.as_bytes()) {
                return Ok(());
            }
            let mut snapshot = json!({"updatedAt":crate::date::utc_now_iso(),"accountScope":self.id,"rate_limits":quotas});
            if let Some(time) = capture_time {
                snapshot["captureResetText"] = time.into();
            }
            let path = self.root.parent().unwrap().join("claude-limits.json");
            if let Ok(m) = fs::symlink_metadata(&path)
                && (!m.is_file() || !regular(&m))
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            publish(&self.root, &path, &serde_json::to_vec(&snapshot)?)
        } else {
            if !bindings.try_exists()? {
                fs::create_dir(&bindings)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&bindings, fs::Permissions::from_mode(0o700))?;
                }
            }
            if !directory(&bindings) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            #[cfg(windows)]
            let _binding_directory = pin_directories(&bindings)?;
            match fs::symlink_metadata(&target) {
                Ok(_) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    publish(&self.root, &target, marker.as_bytes())
                }
                Err(e) => Err(e),
            }
        }
    }
}
fn publish(root: &Path, destination: &Path, contents: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut attempts = 0;
    let (path, mut f) = loop {
        let path = root.join(format!(
            ".hook-{}-{}-{attempts}.tmp",
            std::process::id(),
            crate::date::now()
        ));
        match options.open(&path) {
            Ok(f) => break (path, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempts < 8 => attempts += 1,
            Err(e) => return Err(e),
        }
    };
    let result = (|| {
        f.write_all(contents)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&path, destination)
    })();
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}
