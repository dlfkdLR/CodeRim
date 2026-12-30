//! A short-lived browser challenge issued by the user's Codex app-server.
//! No serialization, persistence or debug output of authorization URLs.
use url::{Url, form_urlencoded};

#[derive(Clone, Eq, PartialEq)]
pub struct CodexLogin {
    url: String,
    redirect: String,
    state: String,
    port: u16,
}

fn unique(url: &Url, field: &str) -> Option<String> {
    let mut values = url.query_pairs().filter(|(key, _)| key == field);
    let value = values.next()?.1;
    (values.next().is_none() && !value.is_empty() && !value.chars().any(char::is_control))
        .then(|| value.into_owned())
}

fn clean(value: &str) -> bool {
    value.len() <= 16 * 1024 && value.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
}

impl CodexLogin {
    /// Only the signed tool supplies this URL. Keep its callback endpoint
    /// separate from any text the user later pastes.
    pub fn from_app_server(value: &str) -> Option<Self> {
        if !clean(value) {
            return None;
        }
        let url = Url::parse(value).ok()?;
        if url.scheme() != "https"
            || !matches!(url.host_str(), Some("auth.openai.com" | "chatgpt.com"))
            || !matches!(url.path(), "/oauth/authorize" | "/auth/login")
            || unique(&url, "response_type")? != "code"
            || unique(&url, "code_challenge_method")? != "S256"
            || unique(&url, "code_challenge")?.len() < 43
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || url.fragment().is_some()
            || !value.starts_with(&format!("https://{}/", url.host_str()?))
        {
            return None;
        }
        let redirect = unique(&url, "redirect_uri")?;
        let target = Url::parse(&redirect).ok()?;
        let port = target.port().filter(|p| *p >= 1024)?;
        let host = target.host_str()?;
        if !matches!(host, "localhost" | "127.0.0.1")
            || redirect != format!("http://{host}:{port}/auth/callback")
        {
            return None;
        }
        let state = unique(&url, "state")?;
        if !(16..=512).contains(&state.len()) {
            return None;
        }
        Some(Self {
            url: value.to_owned(),
            redirect,
            state,
            port,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn authority(&self) -> &str {
        &self.redirect["http://".len()..self.redirect.len() - "/auth/callback".len()]
    }

    /// Only a successful reply for the original redirect and state can be
    /// submitted. Build a fresh request target instead of following a URL.
    pub fn return_path(&self, input: &str) -> Option<String> {
        let value = input.trim();
        if !clean(value) || !value.strip_prefix(&self.redirect)?.starts_with('?') {
            return None;
        }
        let url = Url::parse(value).ok()?;
        if url.fragment().is_some()
            || url.query_pairs().any(|(k, _)| {
                matches!(
                    k.as_ref(),
                    "error" | "access_token" | "id_token" | "refresh_token"
                )
            })
            || unique(&url, "state")? != self.state
        {
            return None;
        }
        let code = unique(&url, "code")?;
        if code.len() > 8192 || !code.bytes().all(|b| b.is_ascii_graphic()) {
            return None;
        }
        let query = form_urlencoded::Serializer::new(String::new())
            .append_pair("code", &code)
            .append_pair("state", &self.state)
            .finish();
        Some(format!("/auth/callback?{query}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Effect, Reply};
    const START: &str = "https://auth.openai.com/oauth/authorize?response_type=code&code_challenge_method=S256&code_challenge=0123456789012345678901234567890123456789012&state=example-only-state&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback";
    const END: &str =
        "http://localhost:1455/auth/callback?state=example-only-state&code=example%2Bvalue";

    #[test]
    fn accepts_only_the_active_loopback_return_and_keeps_the_link_private() {
        let login = CodexLogin::from_app_server(START).unwrap();
        assert_eq!(login.url(), START);
        assert_eq!(login.authority(), "localhost:1455");
        assert_eq!(login.port(), 1455);
        assert_eq!(
            login
                .return_path(&format!(" {END}&scope=openid+profile\n"))
                .as_deref(),
            Some("/auth/callback?code=example%2Bvalue&state=example-only-state")
        );
        for copy in [true, false] {
            let effect = Effect::CodexSignIn {
                link: login.clone(),
                copy,
            };
            assert!(!format!("{effect:?}").contains("example-only-state"));
        }
        assert!(!format!("{:?}", Reply::Text(END.to_owned())).contains("example"));
    }

    #[test]
    fn refuses_wrong_state_modified_hosts_and_ambiguous_addresses() {
        let login = CodexLogin::from_app_server(START).unwrap();
        for invalid in [
            END.replace("1455", "1456"),
            END.replace("localhost", "localhost.example.invalid"),
            END.replace("localhost", "localhost@127.0.0.1"),
            END.replace("localhost", "127.0.0.1"),
            END.replace("http:", "https:"),
            END.replace("auth/callback", "login/../auth/callback"),
            END.replace("example-only-state", "different-state"),
            END.replace("state=", "missing="),
            END.replace("example%2Bvalue", ""),
            END.replace("example%2Bvalue", "bad%0D%0Avalue"),
            format!("{END}&code=another"),
            format!("{END}&%73tate=example-only-state"),
            format!("{END}&error=cancelled"),
            format!("{END}&access_token=ignored"),
            format!("{END}#fragment"),
            format!("{END}{}", "x".repeat(16384)),
            START.into(),
        ] {
            assert!(login.return_path(&invalid).is_none());
        }
        for invalid in [
            START.replace("https:", "http:"),
            START.replace("auth.openai.com", "auth.openai.com.example.invalid"),
            START.replace("/oauth/authorize", "/other"),
            START.replace("S256", "plain"),
            START.replace("localhost", "example.invalid"),
            START.replace("1455", "80"),
            START.replace("auth%2Fcallback", "other"),
            START.replace("state=", "missing="),
            format!("{START}&redirect_uri=another"),
        ] {
            assert!(CodexLogin::from_app_server(&invalid).is_none());
        }
    }
}
