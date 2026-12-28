use super::{Error, github, google};
use reqwest::{Client, header, redirect, retry};
use serde::Deserialize;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const LIMIT: usize = 32 * 1024;

/// An authorization response can never choose the destination of a POST.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Endpoint {
    GitHubDevice,
    GitHubPoll,
    GoogleToken,
}

impl Endpoint {
    fn url(self) -> &'static str {
        match self {
            Self::GitHubDevice => "https://github.com/login/device/code",
            Self::GitHubPoll => "https://github.com/login/oauth/access_token",
            Self::GoogleToken => "https://oauth2.googleapis.com/token",
        }
    }
}

pub(super) trait Exchange {
    fn now(&self) -> Duration;

    fn sleep(&self, delay: Duration) {
        std::thread::sleep(delay);
    }

    fn post(
        &self,
        endpoint: Endpoint,
        fields: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<Reply, Error>;
}

pub(super) struct Network<'a> {
    http: Client,
    runtime: tokio::runtime::Runtime,
    cancelled: &'a AtomicBool,
    start: Instant,
}

impl<'a> Network<'a> {
    pub(super) fn new(cancelled: &'a AtomicBool) -> Result<Self, Error> {
        // The caller is already a worker thread. No executor thread or detached
        // sign-in task survives cancellation or account changes.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| Error::Unavailable)?;
        let http = Client::builder()
            .user_agent("CodeRim/desktop-oauth")
            .https_only(true)
            .redirect(redirect::Policy::none())
            .retry(retry::never())
            .no_proxy()
            .connect_timeout(Duration::from_secs(3))
            .build()
            .map_err(|_| Error::Unavailable)?;
        Ok(Self {
            http,
            runtime,
            cancelled,
            start: Instant::now(),
        })
    }

    pub(super) fn prepare(
        &self,
        endpoint: Endpoint,
        fields: &[(&str, &str)],
    ) -> reqwest::RequestBuilder {
        self.http
            .post(endpoint.url())
            .header(header::ACCEPT, "application/json")
            .form(fields)
    }
}

pub(super) async fn interruptible<T>(
    cancelled: &AtomicBool,
    timeout: Duration,
    request: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    let stop = async {
        while !cancelled.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::select! {
        biased;
        _ = stop => Err(Error::Cancelled),
        result = tokio::time::timeout(timeout, request) => result.map_err(|_| Error::Unavailable)?,
    }
}

impl Exchange for Network<'_> {
    fn now(&self) -> Duration {
        self.start.elapsed()
    }

    fn post(
        &self,
        endpoint: Endpoint,
        fields: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<Reply, Error> {
        let request = self.prepare(endpoint, fields);
        self.runtime
            .block_on(interruptible(self.cancelled, timeout, async {
                let mut response = request.send().await.map_err(|_| Error::Unavailable)?;
                let status = response.status().as_u16();
                let retry_after = response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|h| h.to_str().ok())
                    .and_then(|s| s.parse().ok());
                let mut bytes = Zeroizing::new(Vec::with_capacity(LIMIT));
                if matches!(status, 200 | 400 | 401 | 403 | 429) {
                    while let Some(chunk) =
                        response.chunk().await.map_err(|_| Error::Unavailable)?
                    {
                        if chunk.len() > LIMIT - bytes.len() {
                            return Err(Error::Invalid);
                        }
                        bytes.extend_from_slice(&chunk);
                    }
                }
                Reply::read(endpoint, status, retry_after, &bytes)
            }))
    }
}

/// Serde rejects duplicate named fields. Unused fields, including descriptions
/// and any unsolicited refresh or ID tokens, never become application state.
#[derive(Deserialize)]
struct Payload {
    error: Option<String>,
    interval: Option<u64>,
    expires_in: Option<u64>,
    verification_uri: Option<String>,
    user_code: Option<String>,
    device_code: Option<Zeroizing<String>>,
    token_type: Option<String>,
    scope: Option<String>,
    access_token: Option<Zeroizing<String>>,
}

pub(super) enum Reply {
    Device {
        device: Zeroizing<String>,
        code: String,
        expires: u64,
        interval: u64,
    },
    Pending,
    SlowDown(u64),
    RetryAfter(u64),
    Token(Zeroizing<String>),
}

impl Reply {
    pub(super) fn read(
        endpoint: Endpoint,
        status: u16,
        retry_after: Option<u64>,
        bytes: &[u8],
    ) -> Result<Self, Error> {
        if bytes.len() > LIMIT {
            return Err(Error::Invalid);
        }
        match status {
            429 if endpoint == Endpoint::GitHubPoll
                && let Ok(payload) = serde_json::from_slice::<Payload>(bytes)
                && payload.error.as_deref() == Some("slow_down") =>
            {
                return Ok(Self::SlowDown(
                    payload.interval.max(retry_after).unwrap_or(0),
                ));
            }
            408 | 429 | 500..=599 => return Ok(Self::RetryAfter(retry_after.unwrap_or(0))),
            200 | 400 | 401 | 403 => {}
            _ => return Err(Error::Invalid),
        }
        let data: Payload = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
        let has_device = data.device_code.is_some()
            || data.user_code.is_some()
            || data.verification_uri.is_some();
        if let Some(error) = data.error {
            if has_device || data.access_token.is_some() {
                return Err(Error::Invalid);
            }
            return match (endpoint, error.as_str()) {
                (Endpoint::GitHubPoll, "authorization_pending") => Ok(Self::Pending),
                (Endpoint::GitHubPoll, "slow_down") => {
                    Ok(Self::SlowDown(data.interval.unwrap_or(0)))
                }
                _ => Err(Error::oauth(&error)),
            };
        }
        if status != 200 {
            return Err(Error::Invalid);
        }
        if endpoint == Endpoint::GitHubDevice {
            let device = data.device_code.ok_or(Error::Invalid)?;
            let code = data.user_code.ok_or(Error::Invalid)?;
            let expires = data.expires_in.ok_or(Error::Invalid)?;
            let interval = data.interval.unwrap_or(5);
            if data.access_token.is_some()
                || data.verification_uri.as_deref() != Some(github::VERIFY)
                || !opaque(&device)
                || device.as_str() == code
                || code.len() != 9
                || !code.bytes().enumerate().all(|(idx, b)| {
                    if idx == 4 {
                        b == b'-'
                    } else {
                        b.is_ascii_uppercase() || b.is_ascii_digit()
                    }
                })
                || interval > 900
                || expires > 900
            {
                return Err(Error::Invalid);
            }
            if expires == 0 {
                return Err(Error::Expired);
            }
            return Ok(Self::Device {
                device,
                code,
                expires,
                interval: interval.max(5),
            });
        }

        let token = data.access_token.ok_or(Error::Invalid)?;
        let scope = if endpoint == Endpoint::GoogleToken {
            data.expires_in.ok_or(Error::Invalid)?;
            google::SCOPE
        } else {
            github::SCOPE
        };
        let value = token.trim_end_matches('=');
        if has_device
            || !opaque(&token)
            || value.is_empty()
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b))
            || !data
                .token_type
                .is_some_and(|t| t.eq_ignore_ascii_case("bearer"))
            || data.scope.is_some_and(|s| s != scope)
        {
            return Err(Error::Invalid);
        }
        if data.expires_in == Some(0) {
            return Err(Error::Expired);
        }
        Ok(Self::Token(token))
    }
}

pub(super) fn opaque(value: &str) -> bool {
    (1..=8192).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_graphic())
}
