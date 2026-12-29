//! GitHub OAuth App device authorization (RFC 8628).
use super::{Attempt, Endpoint, Error, Prompt, Reply};
use std::time::Duration;
use zeroize::Zeroizing;

pub(super) const VERIFY: &str = "https://github.com/login/device";
pub(super) const SCOPE: &str = "read:user";
const GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

pub(super) fn authorize(
    attempt: &mut Attempt<'_>,
    id: &str,
    progress: &mut impl FnMut(Prompt),
) -> Result<Zeroizing<String>, Error> {
    let started = attempt.exchange.now();
    let (device, code, expires, mut interval) = match attempt.post(
        Endpoint::GitHubDevice,
        &[("client_id", id), ("scope", SCOPE)],
    )? {
        Reply::Device {
            device,
            code,
            expires,
            interval,
        } => (device, code, expires, interval),
        Reply::RetryAfter(_) => return Err(Error::Unavailable),
        _ => return Err(Error::Invalid),
    };
    attempt.deadline = attempt.deadline.min(started + Duration::from_secs(expires));
    attempt.remaining()?;
    progress(Prompt {
        url: VERIFY.to_owned(),
        code: Some(code),
        expires_in: expires.saturating_sub((attempt.exchange.now() - started).as_secs()),
    });

    let fields = [
        ("client_id", id),
        ("device_code", device.as_str()),
        ("grant_type", GRANT),
    ];
    let mut failures = 0;
    let mut delay = interval;
    loop {
        // The initial request is also subject to the server's minimum interval.
        attempt.wait(Duration::from_secs(delay))?;
        let reply = match attempt.post(Endpoint::GitHubPoll, &fields) {
            Err(Error::Unavailable) => Reply::RetryAfter(0),
            result => result?,
        };
        match reply {
            Reply::Token(token) => return Ok(token),
            Reply::Device { .. } => return Err(Error::Invalid),
            Reply::Pending => {}
            Reply::SlowDown(seconds) => interval = interval.saturating_add(5).max(seconds),
            Reply::RetryAfter(_) if failures >= 2 => return Err(Error::Unavailable),
            Reply::RetryAfter(seconds) => {
                failures += 1;
                delay = delay.saturating_mul(2).max(seconds);
                continue;
            }
        }
        failures = 0;
        delay = interval;
    }
}
