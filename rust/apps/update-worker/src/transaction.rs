//! Post-consent transaction. The installer exit, observed installation, and
//! restart are separate facts. This state machine has no Windows dependencies.
use crate::{InstallOutcome, Result, classify, preview::Identity};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum Restart {
    NotRequested,
    Pending,
    Started,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum Stage {
    Preparation,
    Consent,
    Recheck,
    InstallerStart,
    InstallerWait,
    Installation,
    Checkpoint,
    Relaunch,
    Receipt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub status: InstallOutcome,
    pub installed: Option<InstallOutcome>,
    pub code: Option<i32>,
    pub restart: Restart,
    pub stage: Stage,
}

impl Report {
    pub fn stopped(status: InstallOutcome, stage: Stage) -> Self {
        Self {
            status,
            installed: None,
            code: None,
            restart: Restart::NotRequested,
            stage,
        }
    }

    pub fn recovery(stage: Stage) -> Self {
        Self::stopped(InstallOutcome::RecoveryRequired, stage)
    }

    pub fn json(self) -> Value {
        json!({"Status": self.status as u8, "InstallStatus":self.installed.map(|v| v as u8),
            "ExitCode":self.code,"Restart":self.restart,"Stage":self.stage})
    }

    /// An installer rollback may reopen a usable app but did not update it.
    /// A provisional checkpoint is never a terminal success.
    pub fn succeeded(self) -> bool {
        matches!(
            (self.status, self.restart),
            (InstallOutcome::Applied, Restart::Started)
                | (InstallOutcome::RebootRequired, Restart::NotRequested)
        ) && self.installed == Some(self.status)
    }

    /// Preserve the installer and restart observations even if publishing a
    /// receipt fails. Always attempt the independent second destination.
    pub fn finish(
        mut self,
        local: impl FnOnce(&[u8]) -> Result<()>,
        publish: impl FnOnce(&[u8]) -> Result<()>,
    ) -> Self {
        if local(self.json().to_string().as_bytes()).is_err() {
            self.status = InstallOutcome::RecoveryRequired;
            self.stage = Stage::Receipt;
        }
        if publish(self.json().to_string().as_bytes()).is_err() {
            self.status = InstallOutcome::RecoveryRequired;
            self.stage = Stage::Receipt;
        }
        self
    }
}

pub enum InstallerExit {
    StartFailed,
    Unknown,
    Code(i32),
}

pub trait Driver {
    /// Registration, installed binaries, package resources and their inventory.
    fn snapshot(&self) -> Result<Identity>;
    /// The same open MSI and the final state of the two parent signals.
    fn recheck(&self) -> Result<()>;
    fn install(&self) -> InstallerExit;
    fn checkpoint(&self, report: &Report) -> Result<()>;
    fn restart(&self) -> Result<()>;
}

pub fn apply(driver: &impl Driver, previous: &Identity, target: &Identity) -> Report {
    use InstallOutcome::*;
    if target.build <= previous.build
        || target.product_code == previous.product_code
        || target.architecture != previous.architecture
        || driver.snapshot().as_ref().ok() != Some(previous)
        || driver.recheck().is_err()
    {
        return Report::recovery(Stage::Recheck);
    }
    let (code, stage) = match driver.install() {
        InstallerExit::StartFailed => (None, Stage::InstallerStart),
        // Never guess whether a service-side transaction completed. Do not
        // retry msiexec, kill the service or launch a possibly mixed payload.
        InstallerExit::Unknown => return Report::recovery(Stage::InstallerWait),
        InstallerExit::Code(code) => (Some(code), Stage::Installation),
    };
    let after = driver.snapshot().ok();
    let restored = after.as_ref() == Some(previous);
    let updated = after.as_ref() == Some(target);
    let outcome = match code {
        Some(code) => classify(code, restored, updated),
        None if restored => FailedRestored,
        None => RecoveryRequired,
    };
    let reopen = matches!(outcome, Applied | Busy | Cancelled | FailedRestored);
    let mut report = Report {
        status: outcome,
        installed: Some(outcome),
        code,
        restart: if reopen {
            Restart::Pending
        } else {
            Restart::NotRequested
        },
        stage,
    };
    if driver.checkpoint(&report).is_err() {
        report.status = RecoveryRequired;
        report.stage = Stage::Checkpoint;
        report.restart = Restart::NotRequested;
    } else if reopen {
        // Check again after writing the checkpoint. A launch failure cannot
        // turn into a successful terminal receipt, even on a successful MSI.
        if driver.snapshot().ok() != after || driver.restart().is_err() {
            report.status = RecoveryRequired;
            report.stage = Stage::Relaunch;
            report.restart = Restart::Failed;
        } else {
            report.restart = Restart::Started;
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Architecture, Error};
    use InstallOutcome::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
    enum Fault {
        #[default]
        None,
        Snapshot,
        Signal,
        Start,
        Wait,
        Checkpoint,
        Recheck,
        Restart,
    }

    struct Synthetic {
        fault: Fault,
        original: Identity,
        installed: Identity,
        code: i32,
        installs: Cell<u8>,
        restarts: Cell<u8>,
        saved: RefCell<Option<Report>>,
    }

    impl Driver for Synthetic {
        fn snapshot(&self) -> Result<Identity> {
            if self.fault == Fault::Snapshot
                || (self.fault == Fault::Recheck && self.saved.borrow().is_some())
            {
                return Err(Error::Recovery);
            }
            Ok(if self.installs.get() == 0 {
                self.original.clone()
            } else {
                self.installed.clone()
            })
        }
        fn recheck(&self) -> Result<()> {
            if self.fault == Fault::Signal {
                Err(Error::Recovery)
            } else {
                Ok(())
            }
        }
        fn install(&self) -> InstallerExit {
            self.installs.set(self.installs.get() + 1);
            match self.fault {
                Fault::Start => InstallerExit::StartFailed,
                Fault::Wait => InstallerExit::Unknown,
                _ => InstallerExit::Code(self.code),
            }
        }
        fn checkpoint(&self, report: &Report) -> Result<()> {
            if self.fault == Fault::Checkpoint {
                return Err(Error::Recovery);
            }
            *self.saved.borrow_mut() = Some(*report);
            Ok(())
        }
        fn restart(&self) -> Result<()> {
            assert_eq!(
                self.saved.borrow().as_ref().unwrap().restart,
                Restart::Pending
            );
            self.restarts.set(self.restarts.get() + 1);
            if self.fault == Fault::Restart {
                Err(Error::Recovery)
            } else {
                Ok(())
            }
        }
    }

    fn prior() -> Identity {
        Identity {
            build: "2.1.40-rust.1".parse().unwrap(),
            architecture: Architecture::Arm64,
            product_code: "{E676E84B-0DFC-4CA3-8C04-3F9251653ED6}".into(),
            inventory_sha256: "1".repeat(64),
        }
    }
    fn next() -> Identity {
        Identity {
            build: "2.1.41-rust.1".parse().unwrap(),
            product_code: "{2DC442AE-1D2A-51ED-BE6F-6D05B49FD316}".into(),
            inventory_sha256: "2".repeat(64),
            ..prior()
        }
    }
    fn scenario(code: i32, installed: Identity, fault: Fault) -> Synthetic {
        Synthetic {
            fault,
            original: prior(),
            installed,
            code,
            installs: Cell::new(0),
            restarts: Cell::new(0),
            saved: RefCell::new(None),
        }
    }

    #[test]
    fn partial_installation_and_partial_rollback_never_restart() {
        for (code, expected) in [
            (0, next()),
            (1603, prior()),
            (1602, prior()),
            (1618, prior()),
        ] {
            for changed in [
                Identity {
                    inventory_sha256: "3".repeat(64),
                    ..expected.clone()
                },
                Identity {
                    architecture: Architecture::X64,
                    ..expected.clone()
                },
                Identity {
                    product_code: "{E676E84B-0DFC-4CA3-8C04-3F9251653ED7}".into(),
                    ..expected.clone()
                },
            ] {
                let driver = scenario(code, changed, Fault::None);
                let report = apply(&driver, &prior(), &next());
                assert_eq!(report.status, RecoveryRequired);
                assert_eq!(driver.restarts.get(), 0);
            }
        }
    }

    #[test]
    fn exact_old_or_new_build_reopens_once_after_a_durable_checkpoint() {
        for (code, installed, status, count) in [
            (0, next(), Applied, 1),
            (0, prior(), RecoveryRequired, 0),
            (1618, prior(), Busy, 1),
            (1602, prior(), Cancelled, 1),
            (1603, prior(), FailedRestored, 1),
            (3010, next(), RebootRequired, 0),
            (1641, next(), RebootRequired, 0),
        ] {
            let driver = scenario(code, installed, Fault::None);
            let report = apply(&driver, &prior(), &next());
            assert_eq!(report.status, status);
            assert_eq!(
                report.succeeded(),
                matches!(status, Applied | RebootRequired)
            );
            assert_eq!(driver.installs.get(), 1);
            assert_eq!(driver.restarts.get(), count);
            assert_eq!(report.json()["ExitCode"], code);
            assert_eq!(
                report.json()["Restart"],
                if count == 1 {
                    "Started"
                } else {
                    "NotRequested"
                }
            );
        }
    }

    #[test]
    fn a_missing_receipt_cannot_look_like_a_successful_handoff() {
        for (local, published) in [(true, true), (true, false), (false, true), (false, false)] {
            let driver = scenario(0, next(), Fault::None);
            let report = apply(&driver, &prior(), &next());
            assert!(!driver.saved.borrow().unwrap().succeeded());
            let calls = Cell::new(0);
            let terminal = report.finish(
                |bytes| {
                    calls.set(calls.get() + 1);
                    assert_eq!(bytes, report.json().to_string().as_bytes());
                    local.then_some(()).ok_or(Error::Recovery)
                },
                |bytes| {
                    calls.set(calls.get() + 1);
                    let result: Value = serde_json::from_slice(bytes).unwrap();
                    assert_eq!(result["Status"], if local { 0 } else { 5 });
                    published.then_some(()).ok_or(Error::Recovery)
                },
            );
            assert_eq!(calls.get(), 2);
            assert_eq!(terminal.succeeded(), local && published);
            assert_eq!(terminal.stage == Stage::Receipt, !local || !published);
            assert_eq!(terminal.installed, Some(Applied));
            assert_eq!(terminal.restart, Restart::Started);
            assert_eq!(driver.installs.get(), 1);
            assert_eq!(driver.restarts.get(), 1);
        }
        for outcome in [
            Cancelled,
            ParentStillRunning,
            RecoveryRequired,
            Busy,
            FailedRestored,
        ] {
            assert!(!Report::stopped(outcome, Stage::Consent).succeeded());
        }
    }

    #[test]
    fn every_post_exit_failure_has_a_terminal_report_and_never_retries() {
        for (fault, stage, count) in [
            (Fault::Snapshot, Stage::Recheck, 0),
            (Fault::Signal, Stage::Recheck, 0),
            (Fault::Wait, Stage::InstallerWait, 1),
            (Fault::Checkpoint, Stage::Checkpoint, 1),
            (Fault::Recheck, Stage::Relaunch, 1),
            (Fault::Restart, Stage::Relaunch, 1),
        ] {
            let driver = scenario(0, next(), fault);
            let report = apply(&driver, &prior(), &next());
            assert_eq!(report.json()["Status"], 5);
            assert_eq!(report.stage, stage);
            assert_eq!(driver.installs.get(), count);
            assert_eq!(driver.restarts.get(), u8::from(fault == Fault::Restart));
            if stage == Stage::Relaunch {
                assert_eq!(report.json()["Restart"], "Failed");
                assert_eq!(report.json()["InstallStatus"], 0);
            }
        }
        let driver = scenario(0, prior(), Fault::Start);
        let report = apply(&driver, &prior(), &next());
        assert_eq!(report.status, FailedRestored);
        assert_eq!(report.code, None);
        assert_eq!(report.restart, Restart::Started);
        assert_eq!(driver.restarts.get(), 1);
    }

    #[test]
    fn registration_and_architecture_are_checked_before_the_installer_starts() {
        for target in [
            prior(),
            Identity {
                product_code: prior().product_code,
                ..next()
            },
            Identity {
                architecture: Architecture::X64,
                ..next()
            },
        ] {
            let driver = scenario(0, next(), Fault::None);
            assert_eq!(apply(&driver, &prior(), &target).stage, Stage::Recheck);
            assert_eq!(driver.installs.get(), 0);
        }
    }
}
