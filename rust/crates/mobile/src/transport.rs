use std::fmt;

use jiff::Timestamp;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;

use crate::{
    Credential, Endpoint, Error, Offer, PairingLink, REQUEST_LIMIT, RESPONSE_LIMIT, Result,
    Snapshot, decode, envelope::RawOffer,
};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Post,
    Put,
    Delete,
}

/// A prepared, origin-bound request. Contains secrets, so its Debug output is
/// redacted. Serialize only when handing off directly to a native HTTPS adapter.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Call {
    pub method: Method,
    url: String,
    bearer: Option<String>,
    body: Option<String>,
    pub timeout: u32,
}

impl fmt::Debug for Call {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Call")
            .field("method", &self.method)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}
impl Call {
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn bearer(&self) -> Option<&str> {
        self.bearer.as_deref()
    }
    pub fn body(&self) -> Option<&str> {
        self.body.as_deref()
    }

    pub(crate) fn new<T: Serialize>(
        endpoint: &Endpoint,
        account: Option<&Credential>,
        method: Method,
        route: &str,
        payload: T,
    ) -> Result<Self> {
        if account.is_some_and(|c| c.endpoint() != endpoint)
            || !route.starts_with("/v1/")
            || !route
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'/' | b'-' | b'_'))
        {
            return Err(Error::Origin);
        }
        let body = if method == Method::Get {
            None
        } else {
            let data = serde_json::to_string(&payload).map_err(|_| Error::Invalid)?;
            if data.len() > REQUEST_LIMIT {
                return Err(Error::TooLarge);
            }
            Some(data)
        };
        Ok(Self {
            method,
            url: format!("{}{route}", endpoint.as_str()),
            bearer: account.map(|c| c.token.clone()),
            body,
            timeout: if route == "/v1/pairing/poll" { 30 } else { 15 },
        })
    }

    pub(crate) fn authorized<T: Serialize>(
        account: &Credential,
        method: Method,
        route: &str,
        payload: T,
    ) -> Result<Self> {
        Self::new(account.endpoint(), Some(account), method, route, payload)
    }
}

/// Implementations must refuse redirects, avoid caching and cookies, and bound
/// the body *while reading*. Never include bodies, URLs or tokens in errors.
pub trait Transport {
    fn execute(&self, call: &Call) -> Result<(u16, Vec<u8>)>;
}
impl<T: Transport + ?Sized> Transport for &T {
    fn execute(&self, call: &Call) -> Result<(u16, Vec<u8>)> {
        (**self).execute(call)
    }
}

pub(crate) fn success(status: u16, body: &[u8]) -> Result<()> {
    match status {
        200 if body.len() > RESPONSE_LIMIT => Err(Error::TooLarge),
        200 => Ok(()),
        401 => Err(Error::Expired),
        code => Err(Error::Rejected(code)),
    }
}

#[cfg(all(
    feature = "http",
    any(target_os = "macos", windows, target_os = "linux")
))]
mod http {
    use super::*;
    use reqwest::{blocking::Client, header::CONTENT_TYPE, redirect::Policy};
    use std::{io::Read, time::Duration};
    #[derive(Clone)]
    pub struct Https(Client);
    impl Https {
        pub fn new() -> Result<Self> {
            Client::builder()
                .https_only(true)
                .redirect(Policy::none())
                .referer(false)
                .connect_timeout(Duration::from_secs(15))
                .build()
                .map(Self)
                .map_err(|_| Error::Offline)
        }
    }
    impl Transport for Https {
        fn execute(&self, call: &Call) -> Result<(u16, Vec<u8>)> {
            let method = match call.method {
                Method::Get => reqwest::Method::GET,
                Method::Post => reqwest::Method::POST,
                Method::Put => reqwest::Method::PUT,
                Method::Delete => reqwest::Method::DELETE,
            };
            let mut request = self
                .0
                .request(method, call.url())
                .timeout(Duration::from_secs(u64::from(call.timeout) + 5))
                .header(CONTENT_TYPE, "application/json");
            if let Some(token) = call.bearer() {
                request = request.bearer_auth(token);
            }
            if let Some(body) = call.body() {
                request = request.body(body.to_string());
            }
            let response = request.send().map_err(|_| Error::Offline)?;
            let status = response.status().as_u16();
            if status != 200 {
                return Ok((status, Vec::new()));
            }
            if response
                .content_length()
                .is_some_and(|v| v > RESPONSE_LIMIT as u64)
            {
                return Err(Error::TooLarge);
            }
            let mut body = Vec::new();
            response
                .take(RESPONSE_LIMIT as u64 + 1)
                .read_to_end(&mut body)
                .map_err(|_| Error::Offline)?;
            success(status, &body)?;
            Ok((status, body))
        }
    }
}
#[cfg(all(
    feature = "http",
    any(target_os = "macos", windows, target_os = "linux")
))]
pub use http::Https;

pub struct Relay<T>(pub T);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Grant {
    pub(crate) token: String,
    pub(crate) expires_at: f64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Poll {
    Active(Grant),
    Waiting { pending: bool },
}

#[derive(Deserialize)]
pub(crate) struct Acknowledgement {
    ok: bool,
    #[serde(default)]
    superseded: bool,
    pub(crate) interval: Option<f64>,
    pub(crate) notice: Option<String>,
}
impl Acknowledgement {
    pub(crate) fn check(self) -> Result<Self> {
        if self.superseded {
            return Err(Error::Cancelled);
        }
        if !self.ok {
            return Err(Error::Invalid);
        }
        Ok(self)
    }
}

#[derive(Clone, Serialize)]
pub(crate) struct Label {
    pub(crate) name: String,
    pub(crate) platform: &'static str,
}

impl<T: Transport> Relay<T> {
    pub fn new(transport: T) -> Self {
        Self(transport)
    }
    fn read<O: DeserializeOwned>(&self, call: Call) -> Result<O> {
        let (code, body) = self.0.execute(&call)?;
        success(code, &body)?;
        decode(&body)
    }
    pub(crate) fn start(&self, endpoint: Endpoint, label: Label, now: Timestamp) -> Result<Offer> {
        let response: RawOffer = self.read(Call::new(
            &endpoint,
            None,
            Method::Post,
            "/v1/pairing/start",
            label,
        )?)?;
        Offer::from_wire(endpoint, response, now)
    }
    pub(crate) fn poll(&self, link: PairingLink) -> Result<Option<Credential>> {
        let response: Poll = self.read(Call::new(
            &link.endpoint,
            None,
            Method::Post,
            "/v1/pairing/poll",
            json!({"id":link.id,"secret":link.secret}),
        )?)?;
        match response {
            Poll::Waiting { pending: true } => Ok(None),
            Poll::Waiting { pending: false } => Err(Error::Invalid),
            Poll::Active(grant) => {
                Credential::new(link.endpoint, grant.token, grant.expires_at).map(Some)
            }
        }
    }
    pub(crate) fn publish(&self, account: &Credential, body: &Snapshot) -> Result<Acknowledgement> {
        // Optional v1 request flag. The original relay ignores this field.
        // New relays checkpoint presence once per advertised heartbeat.
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Publication<'a> {
            #[serde(flatten)]
            snapshot: &'a Snapshot,
            durable_presence: bool,
        }
        self.read::<Acknowledgement>(Call::authorized(
            account,
            Method::Post,
            "/v1/snapshot",
            Publication {
                snapshot: body,
                durable_presence: true,
            },
        )?)?
        .check()
    }
    pub(crate) fn rename(&self, account: &Credential, label: &Label) -> Result<()> {
        self.read::<Acknowledgement>(Call::authorized(account, Method::Put, "/v1/device", label)?)?
            .check()
            .map(drop)
    }
    pub(crate) fn revoke(&self, account: &Credential) -> Result<()> {
        self.read::<Acknowledgement>(Call::authorized(
            account,
            Method::Delete,
            "/v1/session",
            json!({}),
        )?)?
        .check()
        .map(drop)
    }
}
