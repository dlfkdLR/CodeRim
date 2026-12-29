use super::*;
use coderim_presentation::notch::{Session, SessionPhase};

impl App {
    fn show_remote(&self) -> bool {
        self.paths.profile == Profile::Mac
            && !self.prefs.privacy
            && self.prefs.show_unknown
            && self.prefs.show_sessions
            && self.prefs.collects("codex")
            && self.services.contains_key("codex")
            && self
                .prefs
                .monitors
                .get("codex")
                .is_some_and(|m| !m.paused && m.selected.is_none())
    }

    pub(super) fn remote_sessions(&self) -> Vec<Session> {
        if !self.show_remote() {
            return Vec::new();
        }
        let now = Timestamp::now().as_millisecond();
        self.activity
            .current
            .remote
            .iter()
            .filter(|t| t.recent(now))
            .map(|t| {
                let status = self.text("상태 미상", "Unknown");
                let project = t
                    .project
                    .as_deref()
                    .unwrap_or_else(|| self.text("원격 작업", "Remote task"));
                Session {
                    id: t.key.clone(),
                    title: t.title.clone(),
                    detail: format!("{} · {project} · {status}", t.kind),
                    action: Some(Action::Command(format!("remote/{}", t.key))),
                    phase: SessionPhase::Unknown,
                    depth: 0,
                    remote: true,
                }
            })
            .collect()
    }

    pub(super) fn open_remote(&mut self, key: &str) {
        if !self.show_remote() {
            return;
        }
        if let Some(task) = self
            .activity
            .current
            .remote
            .iter()
            .find(|t| t.key == key && t.recent(Timestamp::now().as_millisecond()))
        {
            self.request(Effect::Open(task.url()), Response::Native);
        }
    }
}
