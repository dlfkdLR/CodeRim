//! Consent is local and ephemeral. The reviewed fields and the publisher
//! both use coderim_mobile::Snapshot::project, including its caps and rules.
use super::*;
use coderim_presentation::{count, notch::percent};

#[derive(Clone, PartialEq)]
pub(in crate::engine) struct Consent {
    settings: Settings,
    generation: u64,
}

impl Consent {
    pub(super) fn new(app: &App) -> Self {
        Self {
            settings: app.prefs.clone(),
            generation: app.mobile.epoch.load(Ordering::Acquire),
        }
    }

    pub(in crate::engine) fn current(&self, app: &App) -> bool {
        !app.prefs.mobile_paired
            && self.generation == app.mobile.epoch.load(Ordering::Acquire)
            && self.settings == app.prefs
    }
}

impl App {
    pub(super) fn phone_titles_allowed(&self) -> bool {
        self.prefs.mobile_titles && self.prefs.show_sessions
    }

    pub(super) fn sharing_changed(&mut self) {
        self.message(
            "공유 설정이 바뀌었습니다. 연결할 항목을 다시 확인하세요.",
            "Sharing settings changed. Review the data again before pairing.",
        );
    }

    pub(super) fn check_pairing_scope(&mut self) {
        if self.mobile.client.is_pairing()
            && (self
                .mobile
                .consent
                .as_ref()
                .is_none_or(|consent| !consent.current(self))
                || !self.prefs.matches_saved(&self.paths.root).unwrap_or(false))
        {
            // A late poll result is still delivered to Desktop::complete,
            // which queues revocation without installing that connection.
            self.cancel_pairing();
            self.sharing_changed();
        }
    }

    pub(super) fn phone_sessions(&self, share_titles: bool) -> Vec<Session> {
        self.activity
            .current
            .sessions
            .iter()
            .map(|s| Session {
                provider_id: s.provider.into(),
                phase: match s.phase {
                    Local::Running | Local::Compacting => Phase::Working,
                    Local::Waiting => Phase::Waiting,
                    Local::Done | Local::Stopped => Phase::Idle,
                    Local::Unknown => Phase::Unavailable,
                },
                title: if share_titles {
                    s.title.clone()
                } else {
                    String::new()
                },
                since: (s.since_ms > 0).then_some(s.since_ms as f64 / 1000.),
            })
            .collect()
    }

    pub(in crate::engine) fn phone_projection(
        &self,
        now: Timestamp,
        titles: bool,
    ) -> coderim_mobile::Snapshot {
        let titles = titles && self.phone_titles_allowed();
        coderim_mobile::Snapshot::project(
            &self.share_snapshot(now),
            self.paths.profile,
            &self.phone_sessions(titles),
            titles,
            now,
            &self.zone,
        )
    }

    pub(in crate::engine) fn phone_preview(
        &self,
        rows: &mut view::Rows,
        show_titles: bool,
        confirm: Option<&str>,
    ) {
        let share = self.phone_projection(Timestamp::now(), show_titles);
        rows.group("휴대폰 공유 항목", "Data shared with iPhone");
        rows.info("컴퓨터 이름", "Computer name", self.mobile.client.name());
        rows.info("릴레이 주소", "Relay origin", self.origin());
        let tasks = share.sessions.len();
        let services = share.providers.len();
        let title_count = share
            .sessions
            .iter()
            .filter(|s| !s.title.is_empty())
            .count();
        let titles = show_titles && self.phone_titles_allowed();
        rows.info(
            "현재 공유 범위",
            "Current scope",
            if self.prefs.ko {
                format!("서비스 {services}개 · 작업 {tasks}개 (최대 64개) · 상태와 시작 시각")
            } else {
                format!("{services} providers · {tasks} tasks (up to 64) · status and start time")
            },
        );
        rows.info(
            "대화 제목",
            "Task titles",
            if titles {
                if self.prefs.ko {
                    format!("{title_count}개 포함")
                } else {
                    format!("{title_count} included")
                }
            } else {
                self.text("제외", "Excluded").into()
            },
        );
        rows.info("연결 후 자동 갱신", "Automatic updates after pairing", self.text(
            "현재와 이후에 연결하는 서비스의 오늘 토큰, 상태, 갱신 시각과 대표 한도부터 최대 두 개의 잔여량·초기화 시각을 공유합니다. 수치는 바뀔 수 있습니다.",
            "Current and future providers share today’s tokens, status, update time, and up to two limits with reset times, primary first. Values update over time.",
        ));
        // Show the scope before consent without putting the controls at the
        // end of a potentially seventy-provider document.
        if let Some(detail) = confirm {
            rows.cmd("확인", "Confirm", detail, "confirm");
            rows.cmd("취소", "Cancel", "", "cancel");
        }
        let mac = self.paths.profile == Profile::Mac;
        for provider in share.providers {
            let tokens = provider
                .today_tokens
                .map_or_else(|| "—".into(), |v| count(v, false));
            let label = match provider.local_state {
                State::Stale if mac => self.text("마지막 토큰 수", "Last known tokens"),
                State::Partial if mac => self.text("오늘 토큰 (일부)", "Today’s tokens (partial)"),
                _ => self.text("오늘 토큰", "Today’s tokens"),
            };
            let mut parts = vec![format!("{label} {tokens}")];
            let last_known = mac && !provider.limits_current(share.generated_at);
            for w in provider.windows {
                let value = w
                    .remaining_percent
                    .map_or_else(|| "—".into(), |v| percent(100. - v, true));
                let mut line = format!("{} · {} {value}", w.name, self.text("남음", "remaining"));
                if last_known && w.remaining_percent.is_some() {
                    line.push_str(self.text(" (마지막 값)", " (last known)"));
                }
                if let Some(seconds) = w.resets_at {
                    line.push_str(" · ");
                    line.push_str(&self.time(Timestamp::from_second(seconds as i64).ok()));
                }
                parts.push(line);
            }
            rows.info(&provider.name, &provider.name, parts.join(" · "));
        }
    }
}
