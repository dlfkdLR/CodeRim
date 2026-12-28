//! User-authorized iPhone sharing. All state changes live on the desktop
//! owner. A queued job rechecks the disclosure generation at the transport
//! boundary. A request already received by the relay cannot be unsent.
use super::*;
use coderim_mobile::{
    Call, Completion, Credential, DEFAULT_RELAY, Desktop, Endpoint, Error, Event, Https, Phase,
    Relay, Session, Transport,
};
use coderim_runtime::activity::Phase as Local;
use std::sync::atomic::{AtomicU64, Ordering};
type Connection = Arc<dyn Transport + Send + Sync>;
mod review;
pub(super) use review::Consent;

pub(super) struct Link {
    pub client: Desktop,
    pub transport: Option<Connection>,
    pub next: Option<Instant>,
    epoch: Arc<AtomicU64>,
    needs_correction: bool,
    consent: Option<Box<Consent>>,
    expanded: bool,
}

struct Gate {
    transport: Connection,
    current: Arc<AtomicU64>,
    issued: Option<u64>,
}
impl Transport for Gate {
    fn execute(&self, call: &Call) -> coderim_mobile::Result<(u16, Vec<u8>)> {
        if self
            .issued
            .is_some_and(|g| g != self.current.load(Ordering::Acquire))
        {
            return Err(Error::Cancelled);
        }
        self.transport.execute(call)
    }
}

impl Link {
    pub fn new(profile: Profile, prefs: &Settings) -> Self {
        Self {
            client: Desktop::new(profile, &prefs.mobile_name),
            transport: None,
            next: None,
            epoch: Arc::default(),
            needs_correction: false,
            consent: None,
            expanded: false,
        }
    }
    fn online(&mut self) -> coderim_mobile::Result<()> {
        if self.transport.is_none() {
            self.transport = Some(Arc::new(Https::new()?));
        }
        Ok(())
    }
    pub(super) fn stop_queue(&self) -> u64 {
        self.epoch.fetch_add(1, Ordering::AcqRel)
    }
    pub fn invalidate(&mut self) {
        self.expanded = false;
        self.stop_queue();
        self.needs_correction = self.client.is_connected();
        self.client.invalidate_projection();
        if self.client.is_connected() {
            self.next = Some(Instant::now());
        }
    }
}
impl App {
    fn origin(&self) -> &str {
        if self.prefs.mobile_relay.is_empty() {
            DEFAULT_RELAY
        } else {
            &self.prefs.mobile_relay
        }
    }
    pub(super) fn restore_mobile(&mut self) {
        if !self.prefs.mobile_paired {
            return;
        }
        let restored = self
            .vault
            .load("mobile", "pairing")
            .ok()
            .and_then(|value| Credential::from_storage(&value).ok())
            .filter(|c| c.endpoint().as_str() == self.origin());
        if let Some(credential) = restored
            && self.mobile.online().is_ok()
        {
            self.mobile.client.restore(credential);
            self.mobile.next = Some(Instant::now());
        } else {
            self.message(
                "휴대폰 연결을 불러올 수 없습니다. 보관소를 확인하거나 연결을 해제하세요.",
                "Could not restore phone pairing. Check the OS credential store or disconnect.",
            );
        }
    }
    pub(super) fn pair(&mut self, consent: Box<Consent>) -> Result<()> {
        if !consent.current(self) || !self.prefs.matches_saved(&self.paths.root)? {
            self.sharing_changed();
            return Ok(());
        }
        let origin = Endpoint::parse(self.origin())?;
        self.mobile.online()?;
        self.mobile.client.start(origin)?;
        self.mobile.consent = Some(consent);
        self.mobile.next = Some(Instant::now());
        Ok(())
    }
    fn clear_qr(&mut self) {
        if matches!(self.effect.as_ref(), Some((_, Response::Qr))) {
            self.effect = None;
        }
    }
    pub(super) fn cancel_pairing(&mut self) {
        self.mobile.consent = None;
        self.clear_qr();
        if self.mobile.client.is_pairing() {
            self.mobile.invalidate();
            self.mobile.client.cancel();
        }
    }
    fn erase_pairing(&mut self) -> Result<()> {
        self.mobile.invalidate();
        self.clear_qr();
        self.prefs.mobile_paired = false;
        self.prefs.mobile_titles = false;
        self.schedule_activity(false);
        // Persist the opt-out even when the OS vault is unavailable. Merge
        // just these flags, leaving an unrelated edit made during a prompt.
        let saved = Settings::existing(&self.paths.root).and_then(|current| {
            if current.namespace != self.prefs.namespace
                || current.mobile_relay != self.prefs.mobile_relay
            {
                return Err(contract::Error::Write);
            }
            let mut stopped = current.clone();
            stopped.mobile_paired = false;
            stopped.mobile_titles = false;
            stopped.save_after(&self.paths.root, &current)
        });
        let removed = self.vault.remove("mobile", "pairing");
        saved?;
        removed?;
        Ok(())
    }
    fn show_qr(&mut self) {
        if !self.prefs.privacy
            && let Some(offer) = self.mobile.client.offer()
        {
            self.request(
                Effect::ShowQr {
                    title: self
                        .text(
                            "iPhone 연결 · 5분 이내에 스캔하세요",
                            "Pair iPhone · Scan within five minutes",
                        )
                        .into(),
                    payload: offer.link.payload(),
                },
                Response::Qr,
            );
        }
    }
    pub(super) fn phone_action(&mut self, command: &str) -> Result<()> {
        match command {
            "phone-restore" if !self.mobile.client.is_connected() => self.restore_mobile(),
            "phone-pair"
                if !self.prefs.privacy
                    && !self.prefs.mobile_paired
                    && !self.mobile.client.is_pairing() =>
            {
                self.pending = Some(Pending::Pair(Box::new(Consent::new(self))))
            }
            "phone-preview" if !self.prefs.privacy && self.prefs.mobile_paired => {
                self.mobile.expanded = !self.mobile.expanded;
            }
            "phone-qr" => self.show_qr(),
            "phone-cancel" => self.cancel_pairing(),
            "phone-disconnect" => {
                let can_revoke = self.mobile.client.is_connected();
                self.mobile.client.disconnect();
                self.mobile.next = Some(Instant::now());
                let erased = self.erase_pairing();
                if can_revoke {
                    erased?;
                    self.message(
                        "공유를 중단했습니다. 서버에서 기기를 제거 중입니다.",
                        "Sharing stopped. Removing the device from the relay.",
                    );
                } else if erased.is_ok() {
                    self.message(
                        "이 컴퓨터에서 공유를 중지했습니다. iPhone에서도 이 컴퓨터를 제거하세요.",
                        "Local sharing stopped. Remove this computer on iPhone to finish server cleanup.",
                    );
                } else {
                    self.message(
                        "현재 공유는 중지했지만 저장된 연결을 지우지 못했습니다. iPhone에서 이 컴퓨터를 제거하세요.",
                        "Sharing paused. Saved pairing could not be cleared. Remove this computer on iPhone.",
                    );
                }
            }
            "phone-titles"
                if self.mobile.client.is_connected()
                    && !self.prefs.privacy
                    && self.prefs.show_sessions =>
            {
                if self.prefs.mobile_titles {
                    self.prefs.mobile_titles = false;
                } else {
                    let mut next = self.prefs.clone();
                    next.mobile_titles = true;
                    self.apply_preferences(next)?;
                }
                self.mobile.invalidate();
            }
            "phone-name" if !self.prefs.privacy && !self.mobile.client.is_pairing() => {
                self.request(
                    Effect::Input {
                        title: self.text("컴퓨터 이름", "Computer name").into(),
                        detail: self
                            .text(
                                "휴대폰에 표시할 이름을 입력하세요. 최대 24자입니다.",
                                "Enter a label for this computer, up to 24 characters.",
                            )
                            .into(),
                        secret: false,
                    },
                    Response::Computer,
                );
            }
            "phone-relay"
                if !self.prefs.privacy
                    && !self.prefs.mobile_paired
                    && !self.mobile.client.is_pairing() =>
            {
                self.request(
                    Effect::Input {
                        title: self
                            .text("신뢰하는 HTTPS 릴레이", "Trusted HTTPS relay")
                            .into(),
                        detail: format!("{} · {DEFAULT_RELAY}", self.text("기본값", "Default")),
                        secret: false,
                    },
                    Response::Relay,
                );
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn phone_input(&mut self, target: Response, value: &str) -> Result<()> {
        if self.prefs.privacy || self.mobile.client.is_pairing() {
            return Ok(());
        }
        match target {
            Response::Computer => {
                let mut next = self.prefs.clone();
                next.mobile_name = Desktop::new(self.paths.profile, value).name().into();
                self.apply_preferences(next)?;
                self.mobile.client.set_name(&self.prefs.mobile_name);
                self.mobile.next = Some(Instant::now());
            }
            Response::Relay if !self.prefs.mobile_paired => {
                if let Ok(origin) = Endpoint::parse(value) {
                    let mut next = self.prefs.clone();
                    next.mobile_relay = origin.as_str().into();
                    self.apply_preferences(next)?;
                } else {
                    self.message(
                        "경로와 로그인 정보를 제외한 HTTPS 주소를 입력하세요.",
                        "Enter an HTTPS origin without credentials, query or path.",
                    );
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn share_snapshot(&self, now: Timestamp) -> Snapshot {
        let mut snapshot = self.snapshot(now);
        // Some API responses use account or workspace names as labels.
        // Only transmit the measurement interval in that position.
        for p in &mut snapshot.providers {
            if let Some(d) = contract::provider(&p.id) {
                p.name = d.display_name().to_owned();
            }
            for (i, w) in p.limits.windows.iter_mut().enumerate() {
                w.name = match w.duration_minutes {
                    0 => format!("Limit {}", i + 1),
                    n if n % 1440 == 0 => format!("{}d", n / 1440),
                    n if n % 60 == 0 => format!("{}h", n / 60),
                    n => format!("{n}m"),
                };
            }
        }
        snapshot
    }
    pub(super) fn mobile_tick(&mut self) {
        if self.mobile.next.is_none_or(|due| due > Instant::now()) {
            return;
        }
        self.check_pairing_scope();
        self.mobile.next = None;
        let Some(transport) = self.mobile.transport.clone() else {
            return;
        };
        let now = Timestamp::now();
        let share_titles = self.phone_titles_allowed();
        let mut sessions = Vec::new();
        let source = self.mobile.client.needs_source(now, share_titles).then(|| {
            sessions = self.phone_sessions(share_titles);
            self.share_snapshot(now)
        });
        let job =
            self.mobile
                .client
                .next(now, source.as_ref(), &sessions, share_titles, &self.zone);
        if let Some(job) = job {
            let post = self.post.clone();
            let issued = (!job.is_revocation()).then(|| self.mobile.epoch.load(Ordering::Acquire));
            let gate = Gate {
                transport,
                current: self.mobile.epoch.clone(),
                issued,
            };
            let snapshot = job.is_snapshot();
            self.network.submit(move || {
                let done = job.run(&Relay::new(gate));
                post.send(Completed::Phone(
                    Box::new(done),
                    issued.filter(|_| snapshot),
                ));
            });
        } else if !self.mobile.client.is_busy() {
            if self.mobile.client.is_pairing() {
                self.mobile.next = Some(Instant::now() + Duration::from_secs(1));
            } else if self.mobile.client.is_connected() {
                self.mobile.next = Some(Instant::now() + Duration::from_secs(15));
            }
        }
    }
    pub(super) fn mobile_result(&mut self, done: Completion, epoch: Option<u64>) -> Result<()> {
        self.check_pairing_scope();
        let event = self.mobile.client.complete(done, Timestamp::now());
        self.mobile.next = Some(Instant::now());
        if epoch.is_some_and(|g| g != self.mobile.epoch.load(Ordering::Acquire)) {
            self.mobile.client.invalidate_projection();
        } else if event == Event::Published || !self.mobile.client.is_connected() {
            self.mobile.needs_correction = false;
        }
        if !self.mobile.client.is_pairing() {
            self.mobile.consent = None;
            self.clear_qr();
        }
        match event {
            Event::OfferReady => self.show_qr(),
            Event::Connected => {
                let mut next = self.prefs.clone();
                next.mobile_paired = true;
                next.mobile_titles = false;
                let stored = self
                    .mobile
                    .client
                    .credential()
                    .and_then(|c| c.to_storage().ok())
                    .is_some_and(|s| {
                        self.commit_field(&next, "mobile", "pairing", Some(&s))
                            .is_ok()
                    });
                if !stored {
                    self.mobile.invalidate();
                    self.mobile.client.disconnect();
                    self.clear_qr();
                    self.message(
                        "연결을 저장하지 못해 공유를 중지했습니다.",
                        "Could not save this connection. Sharing stopped.",
                    );
                } else {
                    self.prefs = next;
                    self.schedule_activity(true);
                    self.message(
                        "iPhone에 연결했습니다. 대화 제목은 제외합니다.",
                        "iPhone connected. Task titles are excluded.",
                    );
                }
            }
            Event::Expired => {
                if self.prefs.mobile_paired {
                    self.erase_pairing()?;
                }
                self.message(
                    "기한이 만료되었습니다. 휴대폰을 다시 연결하세요.",
                    "Pairing expired. Reconnect the phone.",
                );
            }
            Event::Disconnected => self.message(
                "서버에서 이 컴퓨터를 제거했습니다.",
                "The relay removed this computer.",
            ),
            Event::Unconfirmed => self.message(
                "기기에서 공유를 중지했습니다. iPhone에서도 이 컴퓨터를 제거하세요.",
                "Local sharing stopped. Remove this computer on iPhone to finish server cleanup.",
            ),
            Event::Failed(Error::Cancelled) => {}
            Event::Failed(_) => self.message(
                "휴대폰 업데이트에 실패했습니다. 네트워크와 릴레이를 확인하세요.",
                "Phone update failed. Check your network and relay.",
            ),
            Event::None | Event::Renamed | Event::Published => {}
        }
        Ok(())
    }
    pub(super) fn finish_pending(&mut self, closing_epoch: u64) -> bool {
        let mut ok = true;
        for result in self.results.try_iter() {
            match result {
                Completed::Cleared(id, success) => {
                    self.clearing.remove(&id);
                    ok &= success;
                }
                Completed::Phone(done, epoch) => {
                    let event = self.mobile.client.complete(*done, Timestamp::now());
                    if event == Event::Published && epoch == Some(closing_epoch) {
                        self.mobile.needs_correction = false;
                    }
                    ok &= event != Event::Unconfirmed;
                }
                _ => {}
            }
        }
        ok &= self.clearing.is_empty() && self.incomplete_clear.is_empty();
        let Some(transport) = self.mobile.transport.clone() else {
            return ok;
        };
        let relay = Relay::new(transport.as_ref());
        while let Some(job) = self.mobile.client.next_revocation() {
            let event = self
                .mobile
                .client
                .complete(job.run(&relay), Timestamp::now());
            ok &= event != Event::Unconfirmed;
        }
        // In-flight writes may have reached the relay before cancellation.
        // Only a later replacement or revocation can remove the old data.
        if self.mobile.needs_correction && self.mobile.client.is_connected() {
            let now = Timestamp::now();
            let mut source = self.share_snapshot(now);
            if self.transfer.committing || self.transfer.interrupted {
                source.providers.clear();
            }
            let Some(job) = self.mobile.client.final_redaction(&source, now, &self.zone) else {
                return false;
            };
            ok &= self
                .mobile
                .client
                .complete(job.run(&relay), Timestamp::now())
                == Event::Published;
        }
        ok
    }
    pub(super) fn phone_rows(&self, r: &mut view::Rows) {
        let link = &self.mobile.client;
        if self.prefs.mobile_paired {
            if self.prefs.privacy {
                r.info(
                    "화면 공유 보호",
                    "Screen sharing protection",
                    self.text(
                        "대화 제목은 숨기지만 수치와 작업 상태는 계속 전송될 수 있습니다.",
                        "Task titles are hidden. Usage and task status may still be sent.",
                    ),
                );
            }
            if link.is_connected() {
                r.info(
                    "휴대폰에 마지막 전송",
                    "Last sent to phone",
                    self.time(link.last_sent_at()),
                );
                if !self.prefs.privacy {
                    if self.prefs.show_sessions {
                        r.toggle(
                            "대화 제목 공유",
                            "Share task titles",
                            self.prefs.mobile_titles,
                            "phone-titles",
                        );
                    } else {
                        r.info(
                            "대화 제목",
                            "Task titles",
                            self.text("세션 숨김으로 제외", "Excluded while sessions are hidden"),
                        );
                    }
                    if let Some(notice) = link.notice() {
                        r.info("릴레이 공지", "Relay notice", notice);
                    }
                }
            } else {
                r.cmd(
                    "휴대폰 연결 복원",
                    "Restore phone pairing",
                    "",
                    "phone-restore",
                );
            }
            r.cmd(
                "휴대폰 공유 중단",
                "Stop sharing with phone",
                if link.is_connected() {
                    self.text(
                        "서버에서 이 컴퓨터의 데이터를 제거합니다.",
                        "Also requests removal of this computer’s copy from the relay.",
                    )
                } else {
                    self.text(
                        "이 컴퓨터에서 중단합니다. iPhone에서도 이 컴퓨터를 제거하세요.",
                        "Stops sharing locally. Also remove this computer on iPhone.",
                    )
                },
                "phone-disconnect",
            );
            if !self.prefs.privacy && link.is_connected() {
                r.cmd(
                    "공유 항목 미리보기",
                    "Preview shared data",
                    "",
                    "phone-preview",
                );
                if self.mobile.expanded {
                    self.phone_preview(r, self.prefs.mobile_titles, None);
                }
            }
        } else if link.is_pairing() {
            if link.offer().is_some() {
                r.cmd("QR 코드 다시 보기", "Show QR again", "", "phone-qr");
            }
            r.cmd("연결 취소", "Cancel pairing", "", "phone-cancel");
        } else if !self.prefs.privacy {
            r.cmd(
                "iPhone 연결",
                "Pair iPhone",
                self.text("QR 코드로 연결", "Scan a QR code"),
                "phone-pair",
            );
            r.cmd("릴레이 주소", "Relay origin", self.origin(), "phone-relay");
        }
        if !self.prefs.privacy && !link.is_pairing() {
            r.cmd("컴퓨터 이름", "Computer name", link.name(), "phone-name");
        }
    }
}
