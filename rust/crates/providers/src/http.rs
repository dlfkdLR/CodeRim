//! Shared HTTP boundary. Use a fresh client per refresh. Never follow a
//! redirect, expose raw server errors or persist headers, cookies or bodies.
//! The account service supplies authorization for this one selected provider.
use crate::{Failure, Request, value::failure_code};
use jiff::Timestamp;
use reqwest::{RequestBuilder, Url, header::HeaderMap};
use serde_json::Value;
use std::time::Duration;

const MAX_BODY: usize = 4 * 1024 * 1024;

pub(super) struct Client<'a> {
    pub request: &'a Request,
    pub now: Timestamp,
    inner: reqwest::Client,
    pub ollama_env: Option<String>,
    #[cfg(test)]
    pub script: Option<super::matrix::Script>,
}

pub(super) struct Reply {
    pub bytes: Vec<u8>,
    pub headers: HeaderMap,
    pub status: u16,
}

impl Reply {
    pub fn checked(self) -> Result<Self, Failure> {
        if self.bytes.len() > MAX_BODY {
            return Err(Failure::Invalid);
        }
        match self.status {
            200..=299 => Ok(self),
            300..=399 => Err(Failure::NeedsAuth),
            code => Err(failure_code(code)),
        }
    }

    pub fn json(&self) -> Result<Value, Failure> {
        if self.bytes.is_empty() {
            return Err(Failure::Unavailable);
        }
        if self
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.starts_with("text/html"))
        {
            return Err(Failure::NeedsAuth);
        }
        let body = crate::wire::parse(&self.bytes)?;
        if !body.is_object() && !body.is_array() {
            return Err(Failure::Invalid);
        }
        if let Some(error) = body.get("error").filter(|e| {
            !e.is_null()
                && e.as_bool() != Some(false)
                && e.as_str() != Some("")
                && e.as_i64() != Some(0)
        }) {
            let status = error["code"].as_u64().and_then(|n| u16::try_from(n).ok());
            return Err(status.map(failure_code).unwrap_or(Failure::Invalid));
        }
        Ok(body)
    }
}

fn local(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"))
}

pub(super) fn base_url(raw: &str, require_local: bool) -> Result<Url, Failure> {
    if raw.contains(['\\', '?', '#'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || !raw.split_once("://").is_some_and(|(_, s)| {
            !s.starts_with('/') && !s.split('/').next().unwrap_or_default().contains('@')
        })
    {
        return Err(Failure::Invalid);
    }
    let url = Url::parse(raw).map_err(|_| Failure::Invalid)?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host_str().is_none()
        || require_local && !local(&url)
        || !(url.scheme() == "https" || url.scheme() == "http" && local(&url))
    {
        return Err(Failure::Invalid);
    }
    Ok(url)
}

pub(super) fn key(input: &str) -> Result<&str, Failure> {
    if input.is_empty() || input.len() > 65_536 || input.chars().any(char::is_control) {
        return Err(Failure::NeedsAuth);
    }
    Ok(input)
}

pub(super) fn identifier(input: &str) -> Result<&str, Failure> {
    if input.is_empty()
        || input.len() > 256
        || input == "."
        || input == ".."
        || !input
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
    {
        return Err(Failure::Invalid);
    }
    Ok(input)
}

impl<'a> Client<'a> {
    pub(super) fn new(request: &'a Request) -> Result<Self, Failure> {
        let mut builder = reqwest::Client::builder()
            .user_agent(concat!("CodeRim/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none());
        if matches!(request.id.as_str(), "ollama-local" | "wayfinder")
            || request
                .setting("endpoint")
                .is_some_and(|s| base_url(s, false).is_ok_and(|u| local(&u)))
        {
            builder = builder.no_proxy();
        }
        let inner = builder.build().map_err(|_| Failure::Unavailable)?;
        Ok(Self {
            request,
            inner,
            ollama_env: None,
            now: Timestamp::now(),
            #[cfg(test)]
            script: None,
        })
    }
    pub fn id(&self) -> &str {
        &self.request.id
    }
    pub fn setting(&self, name: &str) -> Option<&str> {
        self.request.setting(name)
    }
    pub fn https_base(&self, default: &str) -> Result<String, Failure> {
        let url = base_url(self.setting("endpoint").unwrap_or(default), false)?;
        if url.scheme() != "https" {
            return Err(Failure::Invalid);
        }
        Ok(url.as_str().trim_end_matches('/').to_owned())
    }
    pub fn required(&self, name: &str) -> Result<&str, Failure> {
        key(self.setting(name).ok_or(Failure::NeedsAuth)?)
    }
    pub fn credential(&self) -> Result<&str, Failure> {
        let value = ["api_key", "token", "credential"]
            .iter()
            .find_map(|k| self.setting(k))
            .ok_or(Failure::NeedsAuth)?;
        key(value)
    }
    pub fn get(&self, url: impl reqwest::IntoUrl) -> RequestBuilder {
        self.inner.get(url)
    }
    pub fn post(&self, url: impl reqwest::IntoUrl) -> RequestBuilder {
        self.inner.post(url)
    }
    pub async fn send(&self, builder: RequestBuilder) -> Result<Reply, Failure> {
        self.request.check()?;
        let req = builder.build().map_err(|_| Failure::Invalid)?;
        let url = req.url();
        if !(url.scheme() == "https" || url.scheme() == "http" && local(url))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(Failure::Invalid);
        }
        #[cfg(test)]
        if let Some(script) = &self.script {
            return script.response(req);
        }
        let mut response = self
            .inner
            .execute(req)
            .await
            .map_err(|_| Failure::Unavailable)?;
        if response
            .content_length()
            .is_some_and(|n| n > MAX_BODY as u64)
        {
            return Err(Failure::Invalid);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Unavailable)? {
            self.request.check()?;
            if bytes.len().saturating_add(chunk.len()) > MAX_BODY {
                return Err(Failure::Invalid);
            }
            bytes.extend_from_slice(&chunk);
        }
        self.request.check()?;
        Ok(Reply {
            bytes,
            headers: response.headers().clone(),
            status: response.status().as_u16(),
        })
    }
    pub async fn json(&self, builder: RequestBuilder) -> Result<Value, Failure> {
        self.send(builder).await?.checked()?.json()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coderim_contracts::Profile;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        path::Path,
    };

    #[test]
    fn configured_destinations_reject_url_credentials_and_remote_cleartext() {
        for url in [
            "https://user@example.invalid",
            "https://example.invalid/?x=secret",
            "https://example.invalid/#fragment",
            "http://example.invalid",
            "file:///a",
        ] {
            assert!(base_url(url, false).is_err(), "{url}");
        }
        assert!(base_url("https://example.invalid", false).is_ok());
        assert!(base_url("https://example.invalid", true).is_err());
        assert!(base_url("http://127.0.0.1:11434", true).is_ok());
        assert!(identifier("../path").is_err());
        assert!(key("key\nsecond").is_err());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn actual_loopback_client_bounds_body_and_never_follows_redirects() {
        for (response, expected) in [
            (
                "200 OK\r\nContent-length: 2\r\n\r\n{}",
                Ok(serde_json::json!({})),
            ),
            (
                "200 OK\r\nContent-length: 4194305\r\n\r\n",
                Err(Failure::Invalid),
            ),
            (
                "302 Found\r\nLocation: https://example.invalid\r\nContent-length: 0\r\n\r\n",
                Err(Failure::NeedsAuth),
            ),
            (
                "200 OK\r\nContent-Type: text/html\r\nContent-length: 5\r\n\r\nlogin",
                Err(Failure::NeedsAuth),
            ),
        ] {
            let server = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/reading", server.local_addr().unwrap());
            let task = std::thread::spawn(move || {
                let (mut socket, _) = server.accept().unwrap();
                let mut buf = [0; 4096];
                let n = socket.read(&mut buf).unwrap();
                let request = std::str::from_utf8(&buf[..n]).unwrap();
                assert!(request.starts_with("GET /reading "));
                assert!(!request.to_ascii_lowercase().contains("authorization"));
                socket
                    .write_all(format!("HTTP/1.1 {response}").as_bytes())
                    .unwrap();
            });
            let req = Request::new("ollama-local", Profile::Mac, Path::new("fixture"));
            let client = Client::new(&req).unwrap();
            assert_eq!(client.json(client.get(&url)).await, expected);
            task.join().unwrap();
        }
    }
}
