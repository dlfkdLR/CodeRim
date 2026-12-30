//! An idle, newly installed app can notice the first local session without
//! running the Codex CLI every minute. Only the existing collectors' roots
//! participate. The normal profile probe rechecks these hints before use.
use super::*;

const POLL: Duration = Duration::from_millis(25);

// Opening a cold directory can consume a whole short poll. Allow at most
// the regular search budget for its first entry, without restarting the
// clock or granting another grace period to nested directories.
fn within_budget(limit: Duration, elapsed: Duration, before_first: bool) -> bool {
    elapsed < limit || (before_first && limit == POLL && elapsed < Duration::from_millis(250))
}

#[derive(Default, Clone, Copy)]
pub(super) struct FolderHint {
    pub real: bool,
    pub incomplete: bool,
    claude_metadata: Option<std::time::SystemTime>,
}

impl FolderHint {
    // A dense project tree may need longer than a cheap first-use poll.
    // Give a previously interrupted root more time on the next full check.
    pub(super) fn search_budget(self, interval: Duration) -> Duration {
        match (self.incomplete, interval.is_zero()) {
            (true, _) => Duration::from_secs(2),
            (_, true) => Duration::from_millis(500),
            _ => Duration::from_millis(250),
        }
    }
}

pub(super) struct Evidence<'a> {
    pub folder: &'a Path,
    pub default_folder: bool,
    pub hint: FolderHint,
    pub absent: bool,
    pub has_logs: bool,
}

impl<'a> Evidence<'a> {
    pub fn inspect(
        paths: &'a Paths,
        source: Source,
        budget: Option<Duration>,
        ticket: &Ticket,
    ) -> Self {
        let (folder, default_folder) = match source {
            Source::Codex => (&paths.codex, false),
            Source::Claude => (&paths.claude, paths.default_claude_folder(&paths.claude)),
        };
        let meta = fs::symlink_metadata(folder);
        let real = folder.is_absolute() && meta.as_ref().is_ok_and(|m| m.is_dir());
        // A first sign-in may precede the first project directory. Never
        // use this exception for a symlink, inaccessible or custom root.
        let absent = meta.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        let claude_metadata = (source == Source::Claude && (real || (default_folder && absent)))
            .then(|| {
                let base = if default_folder {
                    paths.home.as_path()
                } else {
                    folder.as_path()
                };
                fs::symlink_metadata(base.join(".claude.json"))
                    .ok()
                    .filter(|m| m.is_file())
                    .and_then(|m| m.modified().ok())
            })
            .flatten();
        let mut hint = FolderHint {
            real,
            claude_metadata,
            incomplete: false,
        };
        // Give active and archived sessions independent budgets. A crowded
        // active directory must not prevent a check of the archive.
        let has_logs = real
            && budget.is_some_and(|limit| {
                paths.folders(source).iter().any(|root| {
                    let start = Instant::now();
                    match coderim_storage::probe_session_log(
                        root,
                        coderim_ingest::Platform::Mac,
                        |before_first| {
                            ticket.active() && within_budget(limit, start.elapsed(), before_first)
                        },
                    ) {
                        Ok(found) => found,
                        Err(coderim_storage::Error::Cancelled) => {
                            hint.incomplete = true;
                            false
                        }
                        Err(_) => false,
                    }
                })
            });
        hint.incomplete &= !has_logs;
        Self {
            folder,
            default_folder,
            hint,
            absent,
            has_logs,
        }
    }

    pub fn can_check(&self) -> bool {
        self.hint.real || self.hint.claude_metadata.is_some()
    }

    fn first_use(&self, prior: FolderHint) -> bool {
        // A short poll ending early cannot itself trigger another login.
        self.has_logs
            || (self.can_check()
                && (self.hint.real != prior.real
                    || self.hint.claude_metadata != prior.claude_metadata))
    }
}

impl App {
    /// Reuse the engine's minute tick and its reader pool. Nothing watches
    /// the home directory or reads a tool's login files to detect a change.
    pub(in crate::engine) fn check_first_use(&mut self) {
        if !self.local_profiles.enabled()
            || self.paths.profile != Profile::Mac
            || self.prefs.cadence != Cadence::Automatic
            || self.transfer.showing()
            || self.login_cleanup.busy()
            || self.local_profiles.first_use.busy()
        {
            return;
        }
        let mut waiting = Vec::new();
        for source in [Source::Codex, Source::Claude] {
            let id = source.as_str();
            if !self.may_detect_new(id)
                || self.local_profiles.available(id)
                || self.local_profiles.checking(id)
            {
                continue;
            }
            if let Some(entry) = self.local_profiles.entries.get(id)
                && entry.checked.is_some()
            {
                waiting.push((source, entry.hint));
            }
        }
        if waiting.is_empty() {
            return;
        }
        let ticket = self.local_profiles.first_use.begin();
        let paths = self.paths.clone();
        let post = self.post.clone();
        if !self.reader.submit(move || {
            let mut found = Vec::new();
            for (source, prior) in waiting {
                if !ticket.active() {
                    return;
                }
                if Evidence::inspect(&paths, source, Some(POLL), &ticket).first_use(prior) {
                    found.push(source);
                }
            }
            if ticket.active() {
                post.send(Completed::FirstUse(ticket, found));
            }
        }) {
            self.local_profiles.first_use.cancel();
        }
    }

    pub(in crate::engine) fn noticed_first_use(&mut self, ticket: Ticket, found: Vec<Source>) {
        if !self.local_profiles.first_use.complete(&ticket)
            || self.prefs.cadence != Cadence::Automatic
        {
            return;
        }
        for source in found {
            let id = source.as_str();
            if self.may_detect_new(id) && !self.local_profiles.available(id) {
                self.discover_profile(source, Duration::ZERO);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::{Memory, paths};

    #[test]
    fn slow_open_can_inspect_one_entry_but_cannot_extend_a_dense_walk() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let probe = || {
            coderim_storage::probe_session_log(root, coderim_ingest::Platform::Mac, |first| {
                within_budget(POLL, Duration::from_millis(40), first)
            })
        };
        fs::write(root.join("first.jsonl"), b"{}").unwrap();
        assert!(probe().unwrap());
        fs::write(root.join("first.jsonl"), b"").unwrap();
        fs::write(root.join("second.jsonl"), b"").unwrap();
        assert!(matches!(probe(), Err(coderim_storage::Error::Cancelled)));
        assert!(!within_budget(POLL, Duration::from_millis(250), true));
        assert!(!within_budget(Duration::ZERO, Duration::ZERO, true));
    }

    #[test]
    fn a_timed_out_search_is_neither_a_new_login_nor_a_confirmed_empty_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let p = paths(&tmp, Profile::Mac);
        fs::create_dir_all(p.codex.join("sessions")).unwrap();
        fs::write(p.codex.join("sessions/test.jsonl"), b"{}\n").unwrap();
        let mut job = Job::default();
        let ticket = job.begin();
        let prior = Evidence::inspect(&p, Source::Codex, None, &ticket);
        let timed = Evidence::inspect(&p, Source::Codex, Some(Duration::ZERO), &ticket);
        assert!(!timed.has_logs && timed.hint.incomplete);
        assert!(!timed.first_use(prior.hint));
        let longer = timed.hint.search_budget(Duration::ZERO);
        assert!(longer > prior.hint.search_budget(Duration::ZERO));
        let full = Evidence::inspect(&p, Source::Codex, Some(longer), &ticket);
        assert!(full.first_use(timed.hint) && full.has_logs && !full.hint.incomplete);
        job.cancel();
        assert!(!Evidence::inspect(&p, Source::Codex, Some(longer), &ticket).has_logs);
        let mut app = App::open(
            p.clone(),
            mpsc::channel().0,
            Some(Arc::<Memory>::default()),
            |_| panic!("No quota"),
        )
        .unwrap();
        app.local_profiles.lookup = Some(|_| panic!("Rendering cannot start a probe"));
        app.local_profiles
            .entries
            .entry("codex".into())
            .or_default()
            .hint = timed.hint;
        for id in ["codex", "claude"] {
            app.local_profiles
                .entries
                .entry(id.into())
                .or_default()
                .checked = Some(Instant::now());
        }
        for (ko, expected) in [
            (true, "기기 기록 확인 미완료"),
            (false, "Local check incomplete"),
        ] {
            app.prefs.ko = ko;
            let view = app.render();
            assert!(view.rows.iter().any(|r| r.title == expected
                && r.detail.contains("Codex")
                && r.action == Some(Action::Command("detect-local".into()))));
        }
        assert!(app.services.is_empty() && !p.db(Source::Codex).exists() && app.stop());
    }
}
