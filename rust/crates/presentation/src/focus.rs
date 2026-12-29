//! A Claude session belongs to the process observed with its registration.
//! Native hosts are allowed to inspect the owner only on an explicit jump.
use std::fmt;

/// A foreground app alone does not prove which session was selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Selected,
    AppOnly,
    Denied,
    Ambiguous,
    Closed,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Authorization {
    #[default]
    Unknown,
    Ask,
    Allowed,
    NoBanners,
    Denied,
}

/// Sparkle owns the persisted preferences. This is a snapshot for the desktop UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateMode {
    Manual,
    Notify,
    Install,
}

impl UpdateMode {
    /// The mode selector and its native target use one ordering. Sparkle is
    /// still the source of truth for the current selection.
    pub const ALL: [Self; 3] = [Self::Manual, Self::Notify, Self::Install];

    pub fn options(self, ko: bool) -> crate::Options {
        let labels = Self::ALL.map(|mode| match (mode, ko) {
            (Self::Manual, true) => "수동 확인",
            (Self::Notify, true) => "새 버전 알림",
            (Self::Install, true) => "자동 설치",
            (Self::Manual, false) => "Manual",
            (Self::Notify, false) => "Notify me",
            (Self::Install, false) => "Auto-install",
        });
        crate::Options {
            selection: Self::ALL.iter().position(|mode| *mode == self).unwrap(),
            labels: labels.into_iter().map(str::to_owned).collect(),
            segmented: false,
        }
    }

    pub fn checks(self) -> bool {
        self != Self::Manual
    }
    pub fn installs(self) -> bool {
        self == Self::Install
    }

    pub fn toggle_checks(self) -> Self {
        if self.checks() {
            Self::Manual
        } else {
            Self::Notify
        }
    }

    pub fn toggle_install(self) -> Self {
        if self.installs() {
            Self::Notify
        } else {
            Self::Install
        }
    }
}

/// Read-only OS observations. Returning from Settings does not grant consent
/// to enable any CodeRim preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemStatus {
    pub login: Option<bool>,
    pub needs_approval: bool,
    pub notifications: Authorization,
    pub automatic_updates: Option<UpdateMode>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SessionOwner {
    pub pid: u32,
    pub parent: u32,
    /// Unix seconds. This is the OS observation, never a timestamp from a log.
    pub started: u64,
}

impl fmt::Debug for SessionOwner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionOwner([redacted])")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    /// Retain native subsecond precision when checking the chain twice.
    pub started_us: u64,
}

/// Resolve the nearest eligible application and revalidate every link before
/// returning it. No jumping to an older ancestor if activation itself fails.
pub fn resolve<T>(
    observed: SessionOwner,
    mut inspect: impl FnMut(u32) -> Option<Process>,
    mut application: impl FnMut(u32) -> Option<T>,
) -> Option<T> {
    if observed.started == 0 || observed.parent <= 1 {
        return None;
    }
    let mut path = Vec::with_capacity(8);
    let mut pid = observed.pid;
    let mut youngest = u64::MAX;
    for _ in 0..8 {
        if pid <= 1 || pid == std::process::id() || path.iter().any(|p: &Process| p.pid == pid) {
            return None;
        }
        let process = inspect(pid)?;
        if process.pid != pid
            || process.started_us == 0
            || process.started_us > youngest
            || (path.is_empty()
                && (process.started_us / 1_000_000 != observed.started
                    || process.parent != observed.parent))
        {
            return None;
        }
        path.push(process);
        if let Some(app) = application(pid) {
            for previous in path.into_iter().rev() {
                if inspect(previous.pid)? != previous {
                    return None;
                }
            }
            return Some(app);
        }
        youngest = process.started_us;
        pid = process.parent;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    const OWNER: SessionOwner = SessionOwner {
        pid: 200003,
        parent: 200002,
        started: 150,
    };
    fn lookup(pid: u32) -> Option<Process> {
        Some(Process {
            pid,
            parent: pid.checked_sub(1)?,
            started_us: (u64::from(pid) - 199853) * 1_000_000 + 508,
        })
    }
    #[test]
    fn nearest_live_owner_only_and_no_process_details_in_diagnostics() {
        let candidate = |pid| (pid <= 200001).then_some(pid);
        assert_eq!(resolve(OWNER, lookup, candidate), Some(200001));
        assert_eq!(resolve(OWNER, lookup, Some), Some(OWNER.pid));
        assert_eq!(resolve(OWNER, lookup, |_| None::<u32>), None);
        for owner in [
            SessionOwner { pid: 0, ..OWNER },
            SessionOwner {
                pid: std::process::id(),
                ..OWNER
            },
            SessionOwner { parent: 1, ..OWNER },
            SessionOwner {
                parent: 200007,
                ..OWNER
            },
            SessionOwner {
                started: 149,
                ..OWNER
            },
        ] {
            assert_eq!(
                resolve(owner, lookup, |_| panic!("stale process")),
                None::<()>
            );
        }
        assert!(!format!("{:?}", crate::Effect::FocusOwner(OWNER)).contains("200003"));
        assert!(!format!("{OWNER:?}").contains("200003"));
    }
    #[test]
    fn dead_recycled_or_reparented_process_and_unbounded_chains_are_rejected() {
        let window = |pid| (pid == 200001).then_some(pid);
        for fault in 0..5 {
            let mut calls = 0;
            let observe = |pid| {
                calls += 1;
                let mut p = lookup(pid)?;
                match (fault, calls) {
                    (0, 2) | (1, 6) => return None,
                    (2, 2) => p.started_us = 150_000_509,
                    (3, 4) => p.started_us += 1,
                    (4, 5) => p.parent = 123,
                    _ => {}
                }
                Some(p)
            };
            assert_eq!(resolve(OWNER, observe, window), None);
        }
        let cycle = |pid| {
            let mut p = lookup(pid)?;
            if pid == 200002 {
                p.parent = OWNER.pid
            }
            Some(p)
        };
        assert_eq!(resolve(OWNER, cycle, window), None);
        assert_eq!(
            resolve(OWNER, lookup, |pid| (pid == 199995).then_some(pid)),
            None
        );
    }
}
