//! Interactive OAuth for CodeRim's own registered clients. This module never
//! reads browser state, another application's configuration or a credential store.
//! See ../SIGNIN.md for registration, permissions and lifetime constraints.
use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

mod github;
mod google;
#[cfg(test)]
mod tests;
mod transport;
use transport::{Endpoint, Exchange, Network, Reply};

/// Ephemeral UI only. The Google authorization URL contains the state and
/// challenge. Neither the URL nor the GitHub user code belongs in a log.
#[derive(Clone)]
pub struct Prompt {
    pub url: String,
    pub code: Option<String>,
    pub expires_in: u64,
}

impl fmt::Debug for Prompt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Prompt")
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

/// Static errors only. In particular, never propagate a server-supplied
/// description, the callback URI, request body or a transport error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("sign-in cancelled")]
    Cancelled,
    #[error("authorization declined")]
    Declined,
    #[error("authorization expired")]
    Expired,
    #[error("check the registered CodeRim OAuth application")]
    Configuration,
    #[error("authorization service unavailable")]
    Unavailable,
    #[error("invalid authorization response")]
    Invalid,
}

impl Error {
    fn oauth(code: &str) -> Self {
        match code {
            "access_denied" | "admin_policy_enforced" | "org_internal" => Self::Declined,
            "expired_token" | "invalid_grant" => Self::Expired,
            "invalid_client"
            | "incorrect_client_credentials"
            | "unauthorized_client"
            | "device_flow_disabled"
            | "unsupported_grant_type"
            | "redirect_uri_mismatch"
            | "invalid_scope"
            | "invalid_request" => Self::Configuration,
            "temporarily_unavailable" | "server_error" => Self::Unavailable,
            _ => Self::Invalid,
        }
    }
}

enum Client<'a> {
    GitHub(&'a str),
    Google(&'a str, Option<&'a str>),
}

impl<'a> Client<'a> {
    fn configured(id: &str, client_id: &'a str, secret: Option<&'a str>) -> Result<Self, Error> {
        let slug = |s: &str| {
            (1..=256).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        };
        let secret = secret.filter(|value| !value.is_empty());
        match id {
            "copilot" if slug(client_id) && secret.is_none() => Ok(Self::GitHub(client_id)),
            "gemini" | "gemini-cli"
                if client_id
                    .strip_suffix(".apps.googleusercontent.com")
                    .is_some_and(slug)
                    && secret.is_none_or(|s| {
                        s.len() <= 1024 && s.bytes().all(|b| b.is_ascii_graphic())
                    }) =>
            {
                Ok(Self::Google(client_id, secret))
            }
            _ => Err(Error::Configuration),
        }
    }

    fn run(
        self,
        exchange: &dyn Exchange,
        cancelled: &AtomicBool,
        mut progress: impl FnMut(Prompt),
    ) -> Result<String, Error> {
        let mut attempt = Attempt {
            exchange,
            cancelled,
            deadline: exchange.now()
                + Duration::from_secs(match self {
                    Self::GitHub(_) => 900,
                    Self::Google(..) => 300,
                }),
        };
        attempt.remaining()?;
        let mut token = match self {
            Self::GitHub(id) => github::authorize(&mut attempt, id, &mut progress),
            Self::Google(id, secret) => google::authorize(&attempt, id, secret, &mut progress),
        }?;
        // A cancellation during the final network call must not update the vault.
        attempt.remaining()?;
        Ok(std::mem::take(&mut *token))
    }
}

/// Run on a worker thread, once for a user-initiated attempt. The caller supplies
/// the registered CodeRim client, presents the prompt in the system browser and
/// stores only the successful access token in the selected account's OS vault.
/// A retry starts a new attempt with a fresh cancellation flag.
pub fn sign_in(
    id: &str,
    client_id: &str,
    client_secret: Option<&str>,
    cancelled: Arc<AtomicBool>,
    progress: impl FnMut(Prompt),
) -> Result<String, Error> {
    if cancelled.load(Ordering::Acquire) {
        return Err(Error::Cancelled);
    }
    let client = Client::configured(id, client_id, client_secret)?;
    client.run(&Network::new(&cancelled)?, &cancelled, progress)
}

/// No global callback path, cancellation flag, HTTP client or prompt channel
/// is shared between attempts.
struct Attempt<'a> {
    exchange: &'a dyn Exchange,
    cancelled: &'a AtomicBool,
    deadline: Duration,
}

impl Attempt<'_> {
    fn remaining(&self) -> Result<Duration, Error> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        self.deadline
            .checked_sub(self.exchange.now())
            .filter(|left| !left.is_zero())
            .ok_or(Error::Expired)
    }

    fn wait(&self, delay: Duration) -> Result<(), Error> {
        let end = self.exchange.now() + delay.min(self.remaining()?);
        while let Some(left) = end
            .checked_sub(self.exchange.now())
            .filter(|t| !t.is_zero())
        {
            self.remaining()?;
            self.exchange.sleep(left.min(Duration::from_millis(50)));
        }
        self.remaining().map(|_| ())
    }

    fn post(&self, endpoint: Endpoint, fields: &[(&str, &str)]) -> Result<Reply, Error> {
        let timeout = self.remaining()?.min(Duration::from_secs(6));
        let reply = self.exchange.post(endpoint, fields, timeout);
        self.remaining()?;
        reply
    }
}
