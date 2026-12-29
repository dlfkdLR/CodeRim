//! 2.1.41 history preview. The desktop keeps exclusive ownership across
//! copy, human review, source recheck and activation. No login is migrated.
use super::*;
use crate::recovery::Review;
use coderim_migration::{self as convert, Error, exchange};
mod rows;
use coderim_runtime::legacy;

const PRIVACY_REQUEST: &str = "screen-sharing.request";

pub(super) fn resume_privacy(root: &std::path::Path, prefs: &mut Settings) -> Result<()> {
    let marker = root.join(PRIVACY_REQUEST);
    match read_bounded(&marker, 64) {
        Err(contract::Error::Missing) => return Ok(()),
        Ok(value) if value == prefs.namespace.as_bytes() => {}
        Ok(_) => return Err("Unexpected screen sharing request".into()),
        Err(error) => return Err(error.into()),
    }
    // Never persist settings from the previous side of an activation.
    prefs.privacy = true;
    let current = Settings::existing(root)?;
    if current.namespace != prefs.namespace {
        return Err("Settings changed during transfer".into());
    }
    let mut protected = current.clone();
    protected.privacy = true;
    protected.save_after(root, &current)?;
    fs::remove_file(marker)?;
    Ok(())
}

#[derive(Default)]
pub(super) struct Transfer {
    pub job: Job,
    pub review: Option<Box<Review>>,
    pub committing: bool,
    pub interrupted: bool,
    pub copies: Vec<convert::Recovery>,
    pub kept: Vec<exchange::Kept>,
    pub pruning: bool,
    pub recovered: Option<Vec<Provider>>,
}
pub(super) enum Outcome {
    Review(Box<Review>),
    Activated(Vec<Provider>),
    Discarded,
    RolledBack,
    Interrupted,
    Recovered(Vec<Provider>),
    Failure(Error),
}
impl Transfer {
    pub fn showing(&self) -> bool {
        self.interrupted || self.review.is_some() || self.job.busy()
    }
    pub fn cancel(&mut self) {
        if !self.committing {
            self.job.cancel();
            self.review = None;
        }
    }
}
impl App {
    fn transfer_busy(&self) -> bool {
        self.services
            .values()
            .any(|s| s.busy() || s.local_job.busy() || s.account_job.busy())
            || self.accounts.job.busy()
            || self.login_cleanup.busy()
            || self.signin.job.busy()
            || self.mobile.client.is_busy()
            || self.mobile.client.is_pairing()
            || self.hook_busy
            || self.transfer.pruning
    }
    fn can_review(&self) -> bool {
        !self.prefs.privacy
            && (self.paths.profile == Profile::Mac || self.services.is_empty())
            && self.incomplete_clear.is_empty()
            && self.clearing.is_empty()
            && !self.transfer_busy()
    }
    pub(super) fn begin_preview(&mut self, dir: PathBuf) {
        self.begin_review(move |request, home, signal| request.prepare(&dir, &home, signal));
    }
    fn begin_review(
        &mut self,
        prepare: impl FnOnce(
            crate::recovery::Request,
            PathBuf,
            &mut dyn FnMut(convert::Stage) -> convert::Result<()>,
        ) -> convert::Result<Review>
        + Send
        + 'static,
    ) {
        if !self.can_review() || self.transfer.showing() {
            self.message(
                "진행 중인 작업을 마친 뒤 다시 시도하세요.",
                "Finish pending work, then retry.",
            );
            return;
        }
        self.section = Section::Diagnostics;
        let request = crate::recovery::Request {
            lock: self.lock.clone(),
            profile: self.paths.profile,
            before: self.prefs.clone(),
            now: Timestamp::now(),
            zone: self.zone.clone(),
            week: None,
        };
        let home = self.paths.home.clone();
        let task = self.transfer.job.begin();
        let post = self.post.clone();
        if !self.writer.submit(move || {
            let result = prepare(request, home, &mut |_| {
                if task.active() {
                    Ok(())
                } else {
                    Err(Error::Cancelled)
                }
            });
            if task.active() {
                let outcome = result
                    .map(|r| Outcome::Review(Box::new(r)))
                    .unwrap_or_else(Outcome::Failure);
                post.send(Completed::Transfer(task, Box::new(outcome)));
            }
        }) {
            self.transfer.cancel();
            self.message("작업자를 열 수 없습니다.", "History worker unavailable.");
        }
    }
    pub(super) fn discard_kept(&mut self, id: &str) {
        if !self.can_review() || self.transfer.showing() {
            return;
        }
        let Some(item) = self.transfer.kept.iter().find(|k| k.id == id).cloned() else {
            return;
        };
        let lock = self.lock.clone();
        let post = self.post.clone();
        let task = self.transfer.job.begin();
        self.transfer.committing = true;
        if !self.writer.submit(move || {
            let outcome = item
                .discard(&lock)
                .map(|_| Outcome::Discarded)
                .unwrap_or_else(Outcome::Failure);
            post.send(Completed::Transfer(task, Box::new(outcome)));
        }) {
            self.transfer.committing = false;
            self.transfer.cancel();
            self.message("작업자를 열 수 없습니다.", "History worker unavailable.");
        }
    }

    fn activate_review(&mut self) {
        if !self.can_review() || self.transfer.committing {
            return;
        }
        let Some(review) = self.transfer.review.take() else {
            return;
        };
        if self.prefs != review.before {
            self.message(
                "설정이 달라졌습니다. 다시 미리 보세요.",
                "Settings changed. Preview again.",
            );
            return;
        }
        // Scheduling is suspended by Transfer::showing. Both single-threaded
        // queues must reach a barrier before either history can move.
        self.invalidate_query();
        self.activity.job.cancel();
        self.mobile.invalidate();
        let (done, drained) = mpsc::channel();
        if !self.reader.submit(move || {
            let _ = done.send(());
        }) {
            self.message("작업자를 열 수 없습니다.", "History worker unavailable.");
            return;
        }
        self.transfer.committing = true;
        let (post, lock, profile, snapshot, zone) = (
            self.post.clone(),
            self.lock.clone(),
            self.paths.profile,
            self.paths.snapshot.clone(),
            self.zone.clone(),
        );
        let task = self.transfer.job.begin();
        if !self.writer.submit(move || {
            let result = drained
                .recv()
                .map_err(|_| Error::Busy)
                .and_then(|_| review.commit(&lock, &snapshot, profile, Timestamp::now(), &zone));
            let outcome = result.map(Outcome::Activated).unwrap_or_else(|error| {
                if matches!(error, Error::SwitchCommitted(_))
                    || convert::exchange::pending(&lock).unwrap_or(true)
                    || lock
                        .root()
                        .join(convert::ACTIVE)
                        .join(legacy::JOURNAL)
                        .try_exists()
                        .unwrap_or(true)
                {
                    Outcome::Interrupted
                } else {
                    Outcome::Failure(error)
                }
            });
            post.send(Completed::Transfer(task, Box::new(outcome)));
        }) {
            self.transfer.committing = false;
            self.transfer.cancel();
            self.message("작업자를 열 수 없습니다.", "History worker unavailable.");
        }
    }
    pub(super) fn transfer_action(&mut self, key: &str) -> Result<()> {
        match key {
            "import" if self.can_review() => {
                let hint = if self.paths.profile == Profile::Mac {
                    self.paths
                        .home
                        .join("Library/Application Support/CodexMeter")
                } else {
                    self.paths
                        .root
                        .parent()
                        .unwrap_or(&self.paths.home)
                        .join("CodeRim")
                };
                self.request(
                    if self.paths.profile == Profile::Mac {
                        Effect::ChoosePath {
                            title: self
                                .text(
                                    "기존 앱을 종료한 뒤 2.1.41 데이터 폴더를 선택하세요.",
                                    "Quit the original app, then choose its 2.1.41 data directory.",
                                )
                                .into(),
                            directory: true,
                            initial: Some(hint.display().to_string()),
                        }
                    } else {
                        Effect::Input {
                            title: self
                                .text("2.1.41 데이터 폴더 경로", "2.1.41 data directory path")
                                .into(),
                            detail: format!(
                                "{}\n{}",
                                self.text(
                                    "기존 앱을 종료한 뒤 폴더의 전체 경로를 입력하세요.",
                                    "Quit the original app, then enter the full folder path."
                                ),
                                hint.display()
                            ),
                            secret: false,
                        }
                    },
                    Response::Import,
                );
            }
            "import-start" if self.can_review() && self.services.is_empty() => {
                self.section = Section::Usage;
                self.selected = None;
                self.search.clear();
                self.message(
                    "서비스를 추가하려면 제공업체를 여세요.",
                    "Open Providers when you want to add a service.",
                );
            }
            "import-cancel" => self.transfer.cancel(),
            "import-apply" => self.activate_review(),
            _ if key.starts_with("import-restore/") && self.can_review() => {
                let id = &key["import-restore/".len()..];
                if let Some(item) = self.transfer.kept.iter().find(|k| k.id == id).cloned() {
                    self.begin_review(move |request, _, signal| request.restore(&item, signal));
                }
            }
            _ if key.starts_with("import-discard/") && self.can_review() => {
                let id = &key["import-discard/".len()..];
                if self.transfer.kept.iter().any(|k| k.id == id) {
                    self.pending = Some(Pending::DiscardKept(id.into()));
                }
            }
            "import-purge" if !self.transfer.copies.is_empty() && !self.transfer.pruning => {
                self.pending = Some(Pending::PurgeCopies)
            }
            "import-rollback" if !self.prefs.privacy && self.transfer.kept.is_empty() => {
                self.pending = Some(Pending::Rollback)
            }
            "import-read"
                if !self.prefs.privacy
                    && self.clearing.is_empty()
                    && self.incomplete_clear.is_empty() =>
            {
                let post = self.post.clone();
                let root = self.paths.root.clone();
                let zone = self.zone.clone();
                let bounds = Bounds::at(
                    Timestamp::now().as_millisecond(),
                    zone.clone(),
                    self.prefs.week,
                )?;
                let task = self.transfer.job.begin();
                self.writer.submit(move || {
                    let result = crate::offline::recover(&root, bounds, &zone)
                        .map(Outcome::Recovered)
                        .unwrap_or(Outcome::Failure(Error::Invalid));
                    post.send(Completed::Transfer(task, Box::new(result)));
                });
            }
            "import-close" => self.transfer.recovered = None,
            _ => {}
        }
        Ok(())
    }

    pub(super) fn prune_due(&mut self) {
        let now = Timestamp::now().as_second();
        if self
            .transfer
            .copies
            .iter()
            .any(|r| !r.pending && r.expires_at <= now)
        {
            self.prune_copies(false);
        }
    }
    pub(super) fn prune_copies(&mut self, all: bool) {
        if self.transfer.pruning {
            return;
        }
        self.transfer.pruning = true;
        let lock = self.lock.clone();
        let post = self.post.clone();
        self.writer.submit(move || {
            let result = convert::prune(&lock, Timestamp::now().as_second(), all);
            post.send(Completed::Purged(result.is_ok()));
        });
    }
    pub(super) fn begin_rollback(&mut self) {
        if self
            .services
            .values()
            .any(|s| s.busy() || s.local_job.busy() || s.account_job.busy())
            || self.accounts.job.busy()
            || self.login_cleanup.busy()
            || !self.incomplete_clear.is_empty()
            || !self.clearing.is_empty()
        {
            self.message(
                "진행 중인 조회가 끝난 뒤 다시 시도하세요.",
                "Finish pending refreshes, then retry.",
            );
            return;
        }
        self.invalidate_query();
        self.activity.job.cancel();
        self.transfer.committing = true;
        let post = self.post.clone();
        let lock = self.lock.clone();
        let snapshot = self.paths.snapshot.clone();
        let profile = self.paths.profile;
        let task = self.transfer.job.begin();
        self.writer.submit(move || {
            let active = lock.root().join(convert::ACTIVE);
            let present = active.is_dir();
            let result = crate::recovery::deactivate(&lock, &snapshot, profile)
                .map(|_| Outcome::RolledBack)
                .unwrap_or_else(|error| {
                    if present && !active.is_dir() {
                        Outcome::Interrupted
                    } else {
                        Outcome::Failure(error)
                    }
                });
            post.send(Completed::Transfer(task, Box::new(result)));
        });
    }
    // After the atomic move, never start workers against an empty folder
    // or allow preferences to overwrite the unfinished journal. Restart
    // reconciles it before workers can open any databases.
    fn pause_after_move(&mut self) {
        self.transfer.interrupted = true;
        self.watch = None;
        self.next_refresh = None;
        self.changed = None;
        self.cancel_sign_in();
        self.cancel_pairing();
        self.mobile.invalidate();
        self.invalidate_query();
        self.accounts.job.cancel();
        self.activity.job.cancel();
        for service in self.services.values_mut() {
            service.cancel();
        }
        self.services.clear();
        self.stats.clear();
        self.profile_roots.clear();
        self.reset_activity();
        self.notice = None;
        self.pending = None;
        self.effect = None;
        self.message(
            "기록 전환 후 동기화를 멈췄습니다.",
            "Sync paused after moving history.",
        );
    }

    pub(super) fn defer_privacy(&mut self) -> Result<()> {
        write_atomic(
            &self.paths.root.join(PRIVACY_REQUEST),
            self.prefs.namespace.as_bytes(),
        )?;
        Ok(())
    }

    pub(super) fn transfer_done(&mut self, ticket: Ticket, result: Outcome) -> Result<()> {
        let protect = self.prefs.privacy;
        let finished = self.apply_transfer(ticket, result);
        // A failed save must not unmask this process. An interrupted move
        // leaves the marker for startup, after recovery and settings handoff.
        if protect && !self.transfer.committing {
            self.prefs.privacy = true;
            if !self.transfer.interrupted {
                resume_privacy(&self.paths.root, &mut self.prefs)?;
            }
        }
        finished
    }

    fn apply_transfer(&mut self, ticket: Ticket, result: Outcome) -> Result<()> {
        if !self.transfer.job.complete(&ticket) {
            return Ok(());
        }
        self.transfer.committing = false;
        self.transfer.recovered = None;
        self.section = Section::Diagnostics;
        match result {
            Outcome::Review(review) => self.transfer.review = Some(review),
            Outcome::Interrupted => self.pause_after_move(),
            Outcome::Discarded => {
                self.transfer.kept = exchange::kept(&self.lock)?;
                self.message(
                    "선택한 보관본을 삭제했습니다.",
                    "The selected retained history was deleted.",
                );
            }
            Outcome::Activated(mut rows) => {
                let root = &self.paths.root;
                let Ok(current) = Settings::existing(root).and_then(|mut prefs| {
                    legacy::finish(root, &root.join(convert::ACTIVE), &mut prefs)?;
                    Ok(prefs)
                }) else {
                    self.pause_after_move();
                    return Ok(());
                };
                self.prefs = current;
                let Ok(kept) = exchange::kept(&self.lock) else {
                    self.pause_after_move();
                    return Ok(());
                };
                self.transfer.kept = kept;
                self.notice = None;
                self.selected = None;
                self.profile_retry = None;
                self.failed.clear();
                self.stats.clear();
                self.profile_roots.clear();
                self.search.clear();
                self.accounts = accounts::List::default();
                self.reset_activity();
                if !self.prefs.mobile_paired {
                    self.mobile = mobile::Link::new(self.paths.profile, &self.prefs);
                }
                self.usage.reset();
                self.selection = Selection::default();
                self.services.clear();
                self.source = self
                    .prefs
                    .ordered
                    .iter()
                    .find_map(|k| local_source(k))
                    .unwrap_or(Source::Codex);
                for id in self.prefs.ordered.clone() {
                    let monitor = &self.prefs.monitors[&id];
                    let mut service = Service::new(&id, &monitor.scope(), self.paths.profile)
                        .ok_or("Unrecognized provider")?;
                    if let Some(index) = rows.iter().position(|row| row.id == id) {
                        service.provider = rows.swap_remove(index);
                    }
                    self.services.insert(id.clone(), service);
                    self.resolve_profile(&id);
                    if let Some(source) = local_source(&id)
                        && self.paths.db(source).is_file()
                    {
                        self.local(&id, jobs::Operation::Reopen);
                    }
                }
                self.schedule();
                self.configure_watches();
                self.publish()?;
                self.message(
                    "복사본을 활성화했습니다. 서비스별로 확인한 뒤 조회를 재개하세요.",
                    "Verified copies activated. Resume each provider when ready.",
                );
            }
            Outcome::RolledBack => {
                self.watch = None;
                for service in self.services.values_mut() {
                    service.cancel();
                }
                self.services.clear();
                self.stats.clear();
                let Ok(saved) = Settings::existing(&self.paths.root) else {
                    self.pause_after_move();
                    return Ok(());
                };
                self.prefs = saved;
                self.transfer.copies = convert::recoveries(&self.lock)?;
                self.reset_activity();
                self.profile_roots.clear();
                self.mobile.invalidate();
                self.publish()?;
                self.message(
                    "이전을 취소했습니다. 원본 앱의 기록과 등록은 그대로입니다.",
                    "Migration reverted. The original app and its data are unchanged.",
                );
            }
            Outcome::Recovered(rows) => self.transfer.recovered = Some(rows),
            Outcome::Failure(e) => {
                let (ko, en) = match e {
                    Error::Changed => (
                        "원본이나 설정이 달라졌습니다. 다시 미리 보세요.",
                        "Source or settings changed. Preview again.",
                    ),
                    Error::Space => (
                        "복사본을 저장할 공간이 부족합니다.",
                        "Insufficient space for a complete copy.",
                    ),
                    Error::Busy => (
                        "기존 앱을 종료하고 다시 시도하세요.",
                        "Close the old app and retry.",
                    ),
                    Error::Schema(_) => (
                        "지원하지 않는 기록 형식입니다. 원본은 그대로입니다.",
                        "Unsupported history version. Original files are unchanged.",
                    ),
                    Error::Occupied => (
                        "이미 이 위치에 기록이 있습니다. 기존 기록은 덮어쓰지 않습니다.",
                        "This location already contains history and cannot be overwritten.",
                    ),
                    Error::RecoveryRequired => (
                        "변경된 기록을 보존했습니다. 읽기 전용 복구를 사용하세요.",
                        "History changed. Use read-only recovery to preserve newer records.",
                    ),
                    Error::Deletions => (
                        "지운 기록이 돌아올 수 있어 전환을 중지했습니다. 현재 기록을 유지합니다.",
                        "The switch would risk restoring deleted records. Current history kept.",
                    ),
                    Error::PendingClear => (
                        "기록 삭제를 마친 뒤 다시 시도하세요.",
                        "Finish clearing history before switching.",
                    ),
                    Error::Mismatch => (
                        "기록 대조에 실패해 전환하지 않았습니다.",
                        "The histories did not match. Activation was stopped.",
                    ),
                    Error::Cancelled => ("이전을 취소했습니다.", "Migration cancelled."),
                    _ => (
                        "기록을 열 수 없습니다. 폴더·권한·데이터 형식을 확인하세요.",
                        "Cannot read history. Check the folder, permissions and format.",
                    ),
                };
                self.message(ko, en);
            }
        }
        Ok(())
    }
}
