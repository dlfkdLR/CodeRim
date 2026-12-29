//! One user-initiated sign-in at a time. Codes and URLs are ephemeral, and
//! neither the downloaded credential nor the client registration enters a view.
use super::*;
use coderim_runtime::signin::{self as auth, Error, Prompt};

#[derive(Default)]
pub(super) struct SignIn {
    pub(super) job: Job,
    target: Option<(String, String)>,
    prompt: Option<Prompt>,
}

pub(super) enum Update {
    Browser(Ticket, Prompt),
    Finished(Ticket, std::result::Result<String, Error>),
}
impl App {
    pub(super) fn can_sign_in(&self, id: &str) -> bool {
        matches!(id, "copilot" | "gemini" | "gemini-cli")
            && !self.prefs.privacy
            && self.section == Section::Providers
            && self.selected.as_deref() == Some(id)
            && self
                .prefs
                .monitors
                .get(id)
                .is_some_and(|m| m.fields.contains("oauth_client_id"))
    }

    pub(super) fn sign_in_rows(&self, r: &mut view::Rows, id: &str) -> bool {
        if !self.can_sign_in(id) {
            return false;
        }
        if !self.signin.job.busy() {
            r.cmd(
                "브라우저에서 로그인",
                "Sign in with browser",
                if id == "copilot" { "GitHub" } else { "Google" },
                "signin",
            );
            return false;
        }
        if let Some(prompt) = &self.signin.prompt {
            if let Some(code) = &prompt.code {
                r.info("GitHub 기기 코드", "GitHub device code", code);
                r.info(
                    "코드를 입력할 사이트",
                    "Only enter this code at",
                    "github.com/login/device",
                );
            } else {
                r.info(
                    "Google에서 승인 대기 중",
                    "Waiting for Google approval",
                    "accounts.google.com",
                );
            }
            r.info(
                "제한 시간",
                "Time limit",
                format!("{} {}", prompt.expires_in, self.text("초", "seconds")),
            );
        } else {
            r.info("로그인 준비 중", "Preparing sign-in", "")
        }
        r.cmd(
            "로그인 취소",
            "Cancel sign-in",
            self.text(
                "이 화면을 벗어나도 취소됩니다.",
                "Leaving this screen also cancels sign-in.",
            ),
            "signin-cancel",
        );
        true
    }

    pub(super) fn cancel_sign_in(&mut self) {
        self.signin.job.cancel();
        self.signin.target = None;
        self.signin.prompt = None;
        if matches!(self.effect, Some((_, Response::SignIn))) {
            self.effect = None;
        }
    }

    pub(super) fn prepare_sign_in(&mut self, id: &str) -> Option<Ticket> {
        if !self.can_sign_in(id) || self.effect.is_some() {
            return None;
        }
        self.cancel_sign_in();
        self.signin.target = Some((id.into(), self.prefs.monitors[id].scope()));
        Some(self.signin.job.begin())
    }

    pub(super) fn begin_sign_in(&mut self, id: &str) {
        let Some(ticket) = self.prepare_sign_in(id) else {
            return;
        };
        let has_secret = self.prefs.monitors[id]
            .fields
            .contains("oauth_client_secret");
        let id = id.to_owned();
        let post = self.post.clone();
        let vault = Arc::clone(&self.vault);
        self.network.submit(move || {
            if !ticket.active() {
                return;
            }
            let result = (|| {
                let client = vault
                    .load(&id, "oauth_client_id")
                    .map_err(|_| Error::Configuration)?;
                let secret = has_secret
                    .then(|| vault.load(&id, "oauth_client_secret"))
                    .transpose()
                    .map_err(|_| Error::Configuration)?;
                auth::sign_in(
                    &id,
                    &client,
                    secret.as_deref(),
                    ticket.cancelled(),
                    |prompt| {
                        if ticket.active() {
                            post.send(Completed::SignIn(Update::Browser(ticket.clone(), prompt)))
                        }
                    },
                )
            })();
            if ticket.active() {
                post.send(Completed::SignIn(Update::Finished(ticket, result)))
            }
        });
    }

    pub(super) fn sign_in_result(&mut self, event: Update) -> Result<()> {
        let Some((id, scope)) = self.signin.target.clone() else {
            return Ok(());
        };
        let ticket = match &event {
            Update::Browser(t, _) | Update::Finished(t, _) => t,
        };
        if !ticket.active() {
            return Ok(());
        }
        if !self.can_sign_in(&id) || self.prefs.monitors[&id].scope() != scope {
            self.cancel_sign_in();
            return Ok(());
        }
        match event {
            Update::Browser(_, prompt) => {
                if self.effect.is_some()
                    || self.signin.prompt.is_some()
                    || !coderim_presentation::sign_in_destination(&prompt.url)
                    || (id == "copilot") != prompt.code.is_some()
                    || (id == "copilot") != (prompt.url == "https://github.com/login/device")
                {
                    self.cancel_sign_in();
                    self.sign_in_failure(Error::Invalid);
                    return Ok(());
                }
                self.request(Effect::Open(prompt.url.clone()), Response::SignIn);
                self.signin.prompt = Some(prompt);
            }
            Update::Finished(ticket, result) => {
                if !self.signin.job.complete(&ticket) {
                    return Ok(());
                }
                ticket.cancel();
                let prompted = self.signin.prompt.is_some();
                self.cancel_sign_in();
                match result {
                    Err(error) => self.sign_in_failure(error),
                    Ok(token) if prompted && !token.is_empty() => {
                        // A settings import or an external edit must not silently
                        // redirect the result to another provider or namespace.
                        if !self.prefs.matches_saved(&self.paths.root)? {
                            self.sign_in_failure(Error::Cancelled);
                            return Ok(());
                        }
                        self.update_field(&id, "token", Some(&token))?;
                        self.message(
                            "로그인했습니다. 토큰은 OS 보관소에 저장했습니다.",
                            "Signed in. Token saved in the OS credential store.",
                        );
                    }
                    Ok(_) => self.sign_in_failure(Error::Invalid),
                }
            }
        }
        Ok(())
    }
    fn sign_in_failure(&mut self, error: Error) {
        let (ko, en) = match error {
            Error::Cancelled => (
                "로그인을 취소했습니다. 설정을 확인하세요.",
                "Sign-in cancelled. Check your settings.",
            ),
            Error::Declined => ("로그인 권한이 거절되었습니다.", "Access was declined."),
            Error::Expired => (
                "시간이 초과되었습니다. 다시 로그인하세요.",
                "Authorization expired. Sign in again.",
            ),
            Error::Configuration => (
                "등록한 OAuth 클라이언트 설정을 확인하세요.",
                "Check your registered OAuth client settings.",
            ),
            Error::Invalid => (
                "승인 응답을 확인할 수 없습니다.",
                "Could not verify the authorization response.",
            ),
            Error::Unavailable => (
                "로그인 서비스에 연결할 수 없습니다.",
                "The sign-in service is unavailable.",
            ),
        };
        self.message(ko, en);
    }
}
