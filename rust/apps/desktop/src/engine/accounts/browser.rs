//! One browser challenge belongs to one live account job. Buttons carry
//! only an opaque generation. Neither URL goes into display rows or settings.
use super::*;
use coderim_presentation::CodexLogin;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::engine) enum Intent {
    Open,
    Copy,
    Return,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Notice {
    Waiting,
    Copied,
    OpenFailed,
    CopyFailed,
    Mismatch,
    Submitted,
    Retry,
}

pub(in crate::engine) struct Browser {
    ticket: Ticket,
    link: CodexLogin,
    returns: tokio::sync::mpsc::Sender<String>,
    expires: Instant,
    generation: u64,
    notice: Notice,
}

impl Browser {
    pub(super) fn new(
        ticket: Ticket,
        link: CodexLogin,
        returns: tokio::sync::mpsc::Sender<String>,
        expires: Instant,
    ) -> Self {
        Self {
            ticket,
            link,
            returns,
            expires,
            generation: 0,
            notice: Notice::Waiting,
        }
    }
    pub(super) fn expired(&self) -> bool {
        Instant::now() >= self.expires
    }

    fn active(&self) -> bool {
        self.ticket.active() && !self.expired() && !self.returns.is_closed()
    }

    pub(super) fn rows(&self, app: &App, r: &mut Rows) {
        if self.notice == Notice::Submitted || !self.active() {
            r.info(
                "로그인 확인 중",
                "Verifying sign-in",
                app.text(
                    "공식 도구에서 계정을 확인하고 있습니다.",
                    "Waiting for the official tool to confirm your account.",
                ),
            );
            return;
        }
        let key = self.generation;
        r.cmd(
            "이 Mac에서 로그인",
            "Sign in on this Mac",
            match self.notice {
                Notice::OpenFailed => app.text(
                    "브라우저를 열지 못했습니다. 다시 열거나 링크를 복사하세요.",
                    "Couldn’t open the browser. Try again or copy the link.",
                ),
                _ => app.text(
                    "브라우저에서 로그인하면 자동으로 연결됩니다.",
                    "Finish in this browser to connect automatically.",
                ),
            },
            format!("account-browser/{key}"),
        );
        r.cmd(
            "다른 컴퓨터에서 로그인",
            "Sign in on another computer",
            match self.notice {
                Notice::Copied => app.text(
                    "복사했어요. 본인 컴퓨터의 브라우저에서만 여세요.",
                    "Link copied. Open it only on your own computer.",
                ),
                Notice::CopyFailed => app.text(
                    "복사하지 못했습니다. 다시 시도하세요.",
                    "Couldn’t copy the link. Try again.",
                ),
                _ => app.text(
                    "링크를 복사해 다른 컴퓨터에서 여세요.",
                    "Open this link on your other computer.",
                ),
            },
            format!("account-copy/{key}"),
        );
        r.cmd(
            "로그인 마치기",
            "Finish signing in",
            match self.notice {
                Notice::Mismatch => app.text(
                    "이번 로그인과 맞지 않아요. 마지막 localhost 주소 전체를 확인하세요.",
                    "That address doesn’t match this sign-in. Check the full localhost address.",
                ),
                Notice::Retry => app.text(
                    "공식 도구에 연결하지 못했습니다. 다시 시도하세요.",
                    "Couldn’t reach Codex. Try again.",
                ),
                _ => app.text(
                    "로그인 후 localhost 주소 전체를 붙여넣으세요.",
                    "Paste the full localhost address after sign-in.",
                ),
            },
            format!("account-return/{key}"),
        );
    }
}

impl App {
    pub(in crate::engine) fn browser_ready(&mut self, mut browser: Box<Browser>) {
        if !self.accounts.visible
            || !self.accounts.signing_in
            || !self.accounts.job.busy()
            || self.paths.profile != Profile::Mac
            || self.accounts.owner.as_deref() != Some("codex")
            || self.accounts.browser.is_some()
            || !browser.active()
        {
            return;
        }
        self.serial += 1;
        let key = self.serial;
        browser.generation = key;
        self.accounts.browser = Some(browser);
        // Let a new profile choose the browser without opening a local
        // tab first. A confirmed change of default already chose this Mac.
        if self.login_cleanup.busy() && self.effect.is_none() {
            self.browser_action(Intent::Open, key);
        }
    }

    pub(in crate::engine) fn browser_retry(&mut self, ticket: Ticket) {
        if let Some(browser) = self.accounts.browser.as_mut()
            && browser.active()
            && Arc::ptr_eq(&ticket.cancelled(), &browser.ticket.cancelled())
        {
            browser.notice = Notice::Retry;
        }
    }

    pub(super) fn close_browser(&mut self) {
        self.accounts.browser = None;
        if matches!(self.effect, Some((_, Response::Browser(..)))) {
            self.effect = None;
        }
    }

    pub(super) fn browser_action(&mut self, intent: Intent, generation: u64) {
        let Some(browser) = self.accounts.browser.as_ref() else {
            return;
        };
        if !browser.active()
            || browser.generation != generation
            || browser.notice == Notice::Submitted
            || self.effect.is_some()
        {
            return;
        }
        let effect = match intent {
            Intent::Copy | Intent::Open => Effect::CodexSignIn {
                link: browser.link.clone(),
                copy: intent == Intent::Copy,
            },
            Intent::Return => Effect::Input {
                title: self.text("로그인 주소 붙여넣기", "Paste the return address").into(),
                detail: self.text(
                    "다른 컴퓨터에서 연결 오류가 떠도 괜찮아요. 로그인 후 주소창의 http://localhost:…/auth/callback?… 전체를 붙여넣으세요. 이 주소는 다른 사람에게 보내지 마세요.",
                    "A connection error on the other computer is expected. Paste the complete http://localhost:…/auth/callback?… address from that browser. Keep it private.",
                ).into(),
                secret: true,
            },
        };
        self.request(effect, Response::Browser(generation, intent));
    }

    pub(in crate::engine) fn browser_reply(
        &mut self,
        generation: u64,
        intent: Intent,
        reply: Reply,
    ) {
        let Some(browser) = self.accounts.browser.as_mut() else {
            return;
        };
        if !browser.active()
            || browser.generation != generation
            || browser.notice == Notice::Submitted
        {
            return;
        }
        browser.notice = match (intent, reply) {
            (_, Reply::Cancel) => return,
            (Intent::Copy, Reply::Success) => Notice::Copied,
            (Intent::Open, Reply::Success) => Notice::Waiting,
            (Intent::Open, _) => Notice::OpenFailed,
            (Intent::Copy, _) => Notice::CopyFailed,
            (Intent::Return, Reply::Text(value)) if browser.link.return_path(&value).is_some() => {
                if browser.returns.try_send(value).is_ok() {
                    Notice::Submitted
                } else {
                    Notice::Retry
                }
            }
            (Intent::Return, _) => Notice::Mismatch,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::{Memory, paths};
    const RETURN: &str =
        "http://localhost:1455/auth/callback?state=fixture-only-state&code=example";
    fn fixture() -> CodexLogin {
        CodexLogin::from_app_server("https://auth.openai.com/oauth/authorize?response_type=code&code_challenge_method=S256&code_challenge=0123456789012345678901234567890123456789012&state=fixture-only-state&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback").unwrap()
    }

    fn ready(app: &mut App) -> (Ticket, tokio::sync::mpsc::Receiver<String>) {
        app.open_accounts("codex");
        app.accounts.signing_in = true;
        let ticket = app.accounts.job.begin();
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        app.browser_ready(Box::new(Browser::new(
            ticket.clone(),
            fixture(),
            tx,
            Instant::now() + Duration::from_secs(300),
        )));
        (ticket, rx)
    }

    fn select(app: &mut App, name: &str) -> Action {
        app.render()
            .accounts
            .unwrap()
            .rows
            .iter()
            .find_map(|r| match &r.action {
                Some(Action::Command(id)) if id.starts_with(&format!("{name}/")) => {
                    r.action.clone()
                }
                _ => None,
            })
            .expect("visible sign-in control")
    }

    fn reply(app: &mut App, value: Reply) {
        let req = app.render().request.unwrap();
        app.dispatch(Action::Reply(req.serial, value)).unwrap();
    }

    #[test]
    fn copy_return_retry_and_close_are_bound_to_one_visible_sign_in() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(Memory::default());
        let mut app = App::open(
            paths(&dir, Profile::Mac),
            mpsc::channel().0,
            Some(vault.clone()),
            |_| Err(Failure::NeedsAuth),
        )
        .unwrap();
        app.prefs.connect("codex").unwrap();
        app.prefs.save(&app.paths.root).unwrap();
        drop(app);
        let mut app = App::open(
            paths(&dir, Profile::Mac),
            mpsc::channel().0,
            Some(vault),
            |_| Err(Failure::NeedsAuth),
        )
        .unwrap();
        app.prefs.ko = false;
        let (ticket, mut rx) = ready(&mut app);
        assert!(app.render().request.is_none());
        let open = select(&mut app, "account-browser");
        app.dispatch(open).unwrap();
        let first = app.render();
        assert!(matches!(
            first.request.as_ref().unwrap().effect,
            Effect::CodexSignIn { copy: false, .. }
        ));
        assert!(!format!("{first:?}").contains("fixture-only-state"));
        assert!(
            first
                .accounts
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .all(|r| !r.detail.contains("fixture-only-state"))
        );
        reply(&mut app, Reply::Failed);
        let copy = select(&mut app, "account-copy");
        let paste = select(&mut app, "account-return");
        app.dispatch(copy.clone()).unwrap();
        assert!(
            matches!(app.render().request.unwrap().effect,Effect::CodexSignIn {copy:true,ref link} if link.url()==fixture().url())
        );
        reply(&mut app, Reply::Success);
        assert!(
            app.render()
                .accounts
                .unwrap()
                .rows
                .iter()
                .any(|r| r.detail.contains("Link copied"))
        );
        app.dispatch(paste.clone()).unwrap();
        assert!(matches!(
            app.render().request.unwrap().effect,
            Effect::Input { secret: true, .. }
        ));
        reply(
            &mut app,
            Reply::Text(RETURN.replace("fixture-only-state", "different-state")),
        );
        assert!(rx.try_recv().is_err());
        assert!(
            app.render()
                .accounts
                .unwrap()
                .rows
                .iter()
                .any(|r| r.detail.contains("doesn’t match"))
        );
        app.dispatch(paste.clone()).unwrap();
        reply(&mut app, Reply::Text(RETURN.into()));
        assert_eq!(rx.try_recv().unwrap(), RETURN);
        app.dispatch(paste.clone()).unwrap();
        assert!(app.render().request.is_none());
        app.browser_retry(ticket.clone());
        app.dispatch(paste.clone()).unwrap();
        let serial = app.render().request.unwrap().serial;
        app.dispatch(Action::Command("account-close".into()))
            .unwrap();
        assert!(!ticket.active());
        assert!(app.render().request.is_none());
        let (second, mut next) = ready(&mut app);
        assert!(app.render().request.is_none());
        app.dispatch(Action::Reply(serial, Reply::Text(RETURN.into())))
            .unwrap();
        app.dispatch(copy).unwrap();
        app.dispatch(paste).unwrap();
        assert!(next.try_recv().is_err() && app.render().request.is_none());
        let expired = select(&mut app, "account-return");
        app.accounts.browser.as_mut().unwrap().expires = Instant::now();
        app.dispatch(expired).unwrap();
        assert!(app.render().request.is_none());
        assert!(next.try_recv().is_err());
        app.dispatch(Action::Command("account-cancel".into()))
            .unwrap();
        assert!(!second.active());
        assert!(app.stop());
    }
}
