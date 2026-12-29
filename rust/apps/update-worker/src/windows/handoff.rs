//! The running GUI is the sole creator of preview handoffs. Preparation
//! cannot confirm an installation. Dropping a pending handoff cancels it.
use super::*;
use std::process::Child;

fn location() -> Result<Option<PathBuf>> {
    let exe = std::env::current_exe()?;
    let parent = exe.parent().ok_or(Error::Path)?;
    if parent.file_name() != Some(OsStr::new(preview::FOLDER))
        || exe.file_name() != Some(OsStr::new(GUI))
    {
        return Ok(None);
    }
    let root = directory(&local_apps()?, preview::FOLDER)?;
    if exe.canonicalize()? != root.join(GUI).canonicalize()? {
        return Err(Error::Path);
    }
    Ok(Some(root))
}

/// Migration-lab retains its original startup configuration. The preview
/// cannot create another Run entry on behalf of a production installation.
pub fn supports_login() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(parent) = exe.parent() else {
        return false;
    };
    if parent
        .file_name()
        .is_some_and(|v| v.eq_ignore_ascii_case("CodeRim"))
        || parent
            .join(".coderim-install.json")
            .try_exists()
            .unwrap_or(true)
    {
        return false;
    }
    if parent
        .join("CodeRim.install.json")
        .try_exists()
        .unwrap_or(true)
    {
        return matches!(location(), Ok(Some(_)));
    }
    true
}

pub fn installed_preview() -> Result<bool> {
    let Some(root) = location()? else {
        return Ok(false);
    };
    if installed(&root)?.build != Build::current()? {
        return Err(Error::Version);
    }
    Ok(true)
}

fn parent() -> Result<Parent> {
    let [mut created, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: The pseudohandle refers to this process, no handle ownership
    // changes. Four stack values remain valid for the entire query.
    if unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut ended,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return Err(Error::Recovery);
    }
    let ticks = (created.dwHighDateTime as u64) << 32 | created.dwLowDateTime as u64;
    Ok(Parent {
        id: std::process::id(),
        started_utc_ticks: ticks
            .checked_add(504_911_232_000_000_000)
            .ok_or(Error::Recovery)?,
    })
}

fn unique_operation() -> Result<String> {
    let mut guid = GUID::from_u128(0);
    // SAFETY: CoCreateGuid fills an owned GUID, not a pointer.
    if unsafe { CoCreateGuid(&mut guid) } != 0 {
        return Err(Error::Recovery);
    }
    Ok(format!(
        "{:08x}{:04x}{:04x}{:016x}",
        guid.data1,
        guid.data2,
        guid.data3,
        u64::from_be_bytes(guid.data4)
    ))
}

fn ensure_dir(root: &Path, name: &str) -> Result<PathBuf> {
    let path = root.join(name);
    if !path.try_exists()? {
        fs::create_dir(&path)?;
    }
    directory(root, name)
}

pub struct Handoff {
    launcher: PathBuf,
    id: String,
    worker: Child,
    started: Instant,
    confirmed: bool,
}

impl Drop for Handoff {
    fn drop(&mut self) {
        if !self.confirmed && !self.launcher.join("completion.json").exists() {
            let _ = write_once(&self.launcher.join("cancelled"), self.id.as_bytes());
        }
    }
}

impl Handoff {
    /// Called only by the UI thread while the explicit request is still
    /// active. The caller must shut down normally immediately after success.
    pub fn confirm(mut self) -> Result<()> {
        // A worker displaying its timeout notice is still a live process.
        // An old ready signal must not make the app quit after that timeout.
        if self.worker.try_wait()?.is_some()
            || !signal(&self.launcher, "ready", &self.id)?
            || self.launcher.join("completion.json").try_exists()?
            || crate::consent(
                self.started.elapsed(),
                false,
                signal(&self.launcher, "cancelled", &self.id)?,
                false,
            ) != Consent::Wait
        {
            return Err(Error::Recovery);
        }
        write_once(&self.launcher.join("confirmed"), self.id.as_bytes())?;
        self.confirmed = true;
        Ok(())
    }
}

/// Verify the installation before creating any scratch files. Copy only the
/// authenticated bytes into an operation directory, and verify them there.
pub fn prepare(auth: Authorization, source: impl Read) -> Result<Handoff> {
    let install = location()?.ok_or(Error::Path)?;
    let before = installed(&install)?;
    if before.build != Build::current()?
        || before.architecture != auth.identity().architecture
        || auth.identity().build <= before.build
        || before.product_code == auth.identity().product_code
    {
        return Err(Error::Version);
    }
    let updates = ensure_dir(&local_apps()?, UPDATES)?;
    ensure_dir(&updates, "Results")?;
    let launchers = ensure_dir(&updates, "Launchers")?;
    let id = unique_operation()?;
    if !valid_operation(&id) {
        return Err(Error::Metadata);
    }
    fs::create_dir(launchers.join(&id))?;
    let launcher = directory(&launchers, &id)?;
    let lease = auth.stage(source, &launcher)?;
    database::verify(&launcher.join(auth.filename()), auth.identity())?;
    let original = install.join(WORKER);
    let copy = launcher.join(WORKER);
    let mut input = open_regular(&original, MAX_FILE)?;
    let mut output = File::create_new(&copy)?;
    std::io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    drop(output);
    let worker_lease = open_regular(&copy, MAX_FILE)?;
    if fingerprint(&copy)? != fingerprint(&original)? || installed(&install)? != before {
        return Err(Error::Integrity);
    }
    let (raw, sig) = auth.document();
    let request = Request {
        manifest: STANDARD.encode(raw),
        signature: sig.into(),
        parent: parent()?,
    };
    write_once(
        &launcher.join("request.json"),
        &serde_json::to_vec(&request).map_err(|_| Error::Metadata)?,
    )?;
    // Inherit the GUI process environment in memory so the restarted app sees
    // its original profile. The installer itself receives a clean environment.
    let started = Instant::now();
    let worker = Command::new(&copy)
        .current_dir(&launcher)
        .arg("--msi-update")
        .arg(&id)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut result = Handoff {
        launcher,
        id,
        worker,
        started,
        confirmed: false,
    };
    loop {
        if result.worker.try_wait()?.is_some() || started.elapsed() >= Duration::from_secs(30) {
            return Err(Error::Recovery);
        }
        if signal(&result.launcher, "ready", &result.id)? {
            drop(worker_lease);
            drop(lease);
            return Ok(result);
        }
        std::thread::sleep(Duration::from_millis(75));
    }
}

/// The preview host calls this only after its tray, settings and engine
/// channel have initialized. A process creation alone is not a restart.
pub fn acknowledge_restart() -> Result<()> {
    let Ok(id) = std::env::var(RESTART_ID) else {
        return Ok(());
    };
    if !valid_operation(&id) || location()?.is_none() {
        return Err(Error::Metadata);
    }
    let updates = directory(&local_apps()?, UPDATES)?;
    let operation = directory(&directory(&updates, "Launchers")?, &id)?;
    if !signal(&operation, "installing", &id)?
        || !signal(&operation, "confirmed", &id)?
        || operation.join("completion.json").try_exists()?
    {
        return Err(Error::Recovery);
    }
    let check: serde_json::Value =
        serde_json::from_slice(&bounded(&operation.join("install-result.json"), 1024)?)
            .map_err(|_| Error::Metadata)?;
    if check["Restart"] != "Pending" {
        return Err(Error::Recovery);
    }
    write_once(
        &operation.join("started"),
        std::process::id().to_string().as_bytes(),
    )
}
