//! Worker side of the handoff. Parent consent and verified process exit must
//! both arrive before a single Installer transaction is allowed to start.
use super::*;

struct Operation {
    id: String,
    install: PathBuf,
    launcher: PathBuf,
    result: PathBuf,
    _lock: File,
}

impl Operation {
    fn open(id: &str) -> Result<Self> {
        if !valid_operation(id) {
            return Err(Error::Metadata);
        }
        let parent = local_apps()?;
        let install = directory(&parent, preview::FOLDER)?;
        let updates = directory(&parent, UPDATES)?;
        let launcher = directory(&directory(&updates, "Launchers")?, id)?;
        let result = directory(&updates, "Results")?.join(format!("msi-{id}.json"));
        let worker = launcher.join(WORKER);
        if worker.canonicalize()? != std::env::current_exe()?.canonicalize()?
            || fingerprint(&worker)? != fingerprint(&install.join(WORKER))?
        {
            return Err(Error::Recovery);
        }
        let lock_path = updates.join("msi.lock");
        if lock_path.try_exists()? {
            plain(&lock_path, false)?;
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .read(true)
            .open(lock_path)?;
        lock.try_lock().map_err(|_| Error::Recovery)?;
        if result.try_exists()?
            || launcher.join("ready").try_exists()?
            || launcher.join("completion.json").try_exists()?
        {
            return Err(Error::Recovery);
        }
        Ok(Self {
            id: id.into(),
            install,
            launcher,
            result,
            _lock: lock,
        })
    }

    fn run(&self) -> Result<Report> {
        let request: Request =
            serde_json::from_slice(&bounded(&self.launcher.join("request.json"), 16384)?)
                .map_err(|_| Error::Metadata)?;
        let auth = Authorization::verify(
            &STANDARD
                .decode(request.manifest)
                .map_err(|_| Error::Metadata)?,
            request.signature.as_bytes(),
            architecture()?,
            Build::current()?,
        )?;
        let parent = open_parent(&request.parent, &self.install.join(GUI))?;
        let lease = auth.open_installer(&self.launcher)?;
        let msi = self.launcher.join(auth.filename());
        database::verify(&msi, auth.identity())?;
        let before = installed(&self.install)?;
        if before.build != Build::current()? || before.product_code == auth.identity().product_code
        {
            return Err(Error::Version);
        }
        let system = system_directory()?;
        let runtime = Transaction {
            operation: self,
            auth: &auth,
            msi,
            system: &system,
            _lease: lease,
        };
        write_once(&self.launcher.join("ready"), self.id.as_bytes())?;
        match self.wait(parent) {
            Ok(Consent::Proceed) => Ok(transaction::apply(&runtime, &before, auth.identity())),
            Ok(Consent::Cancelled) => {
                Ok(Report::stopped(InstallOutcome::Cancelled, Stage::Consent))
            }
            Ok(Consent::ParentStillRunning) => Ok(Report::stopped(
                InstallOutcome::ParentStillRunning,
                Stage::Consent,
            )),
            _ => Ok(Report::recovery(Stage::Consent)),
        }
    }

    fn wait(&self, process: OwnedHandle) -> Result<Consent> {
        let start = Instant::now();
        loop {
            // SAFETY: The handle is owned throughout the wait and matched by
            // PID, creation timestamp and the installed application path.
            let wait = unsafe { WaitForSingleObject(process.as_raw_handle(), 100) };
            if !matches!(wait, WAIT_TIMEOUT | WAIT_OBJECT_0) {
                return Err(Error::Recovery);
            }
            let exit_code = if wait == WAIT_OBJECT_0 {
                let mut code = 0;
                // SAFETY: The waited process handle has query permission.
                if unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } == 0 {
                    return Err(Error::Recovery);
                }
                Some(code)
            } else {
                None
            };
            let state = parent_consent(
                start.elapsed(),
                signal(&self.launcher, "confirmed", &self.id)?,
                signal(&self.launcher, "cancelled", &self.id)?,
                exit_code,
            )?;
            if state != Consent::Wait {
                return Ok(state);
            }
        }
    }
}

struct Transaction<'a> {
    operation: &'a Operation,
    auth: &'a Authorization,
    msi: PathBuf,
    system: &'a Path,
    _lease: File,
}

impl Driver for Transaction<'_> {
    fn snapshot(&self) -> Result<Identity> {
        installed(&self.operation.install)
    }
    fn recheck(&self) -> Result<()> {
        let op = self.operation;
        let _file = self.auth.open_installer(&op.launcher)?;
        database::verify(&self.msi, self.auth.identity())?;
        if !signal(&op.launcher, "confirmed", &op.id)? || signal(&op.launcher, "cancelled", &op.id)?
        {
            return Err(Error::Recovery);
        }
        write_once(&op.launcher.join("installing"), op.id.as_bytes())
    }
    fn install(&self) -> InstallerExit {
        let Some(root) = self.system.parent() else {
            return InstallerExit::StartFailed;
        };
        let launcher = &self.operation.launcher;
        let child = Command::new(self.system.join("msiexec.exe"))
            .current_dir(launcher)
            .env_clear()
            .env("SystemRoot", root)
            .env("TEMP", launcher)
            .env("TMP", launcher)
            .arg("/i")
            .arg(&self.msi)
            .args([
                "/qn",
                "/norestart",
                "REBOOT=ReallySuppress",
                "LAUNCHAPP=0",
                "MSIRESTARTMANAGERCONTROL=Disable",
            ])
            .spawn();
        let Ok(mut installer) = child else {
            return InstallerExit::StartFailed;
        };
        // Do not kill Windows Installer or infer rollback from elapsed time.
        match installer.wait().ok().and_then(|s| s.code()) {
            Some(code) => InstallerExit::Code(code),
            None => InstallerExit::Unknown,
        }
    }
    fn checkpoint(&self, report: &Report) -> Result<()> {
        write_once(
            &self.operation.launcher.join("install-result.json"),
            report.json().to_string().as_bytes(),
        )
    }
    fn restart(&self) -> Result<()> {
        let root = &self.operation.install;
        let started = self.operation.launcher.join("started");
        if started.try_exists()? {
            return Err(Error::Recovery);
        }
        let mut child = Command::new(root.join(GUI))
            .current_dir(root)
            .env(RESTART_ID, &self.operation.id)
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if child.try_wait()?.is_some() {
                return Err(Error::Recovery);
            }
            if started.try_exists()? {
                if bounded(&started, 16)? != child.id().to_string().as_bytes() {
                    return Err(Error::Recovery);
                }
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // A slow GUI may still become ready. Do not start a second copy.
        Err(Error::Recovery)
    }
}

pub fn execute(id: &str) -> Result<Report> {
    let operation = Operation::open(id)?;
    let report = operation
        .run()
        .unwrap_or_else(|_| Report::recovery(Stage::Preparation));
    // Independent receipts cover a failed Results write. Neither file is
    // created until the restart attempt has a known outcome.
    let report = report.finish(
        |bytes| write_once(&operation.launcher.join("completion.json"), bytes),
        |bytes| write_once(&operation.result, bytes),
    );
    let message = if report.stage == Stage::Receipt {
        Some(
            "The update report could not be saved in full. Review the Preview installation before retrying.",
        )
    } else if report.stage == Stage::Preparation {
        // The running GUI reports preparation failures itself.
        None
    } else {
        match report.status {
            InstallOutcome::RebootRequired => {
                Some("Restart Windows to finish the CodeRim Preview update.")
            }
            InstallOutcome::RecoveryRequired if report.stage == Stage::Relaunch => Some(
                "CodeRim Preview could not reopen. Verify or repair the installation before opening it again.",
            ),
            InstallOutcome::RecoveryRequired => Some(
                "The update could not be confirmed. Repair CodeRim Preview with its signed preview installer. Keep your settings and history.",
            ),
            InstallOutcome::Busy => Some(
                "Another installation is running. The previous preview was verified and reopened.",
            ),
            InstallOutcome::ParentStillRunning => {
                Some("CodeRim Preview did not close in time. No installation was started.")
            }
            InstallOutcome::Cancelled if report.installed.is_some() => {
                Some("Installation was cancelled. The previous preview was verified and reopened.")
            }
            InstallOutcome::FailedRestored => {
                Some("The update failed. The previous preview was verified and reopened.")
            }
            _ => None,
        }
    };
    if let Some(message) = message {
        // SAFETY: Local static messages only. No path, token or installer
        // output is displayed. The user's process may already have exited.
        unsafe {
            MessageBoxW(
                null_mut(),
                wide(message).as_ptr(),
                w!("CodeRim Rust Preview"),
                MB_ICONWARNING | MB_OK,
            );
        }
    }
    Ok(report)
}
