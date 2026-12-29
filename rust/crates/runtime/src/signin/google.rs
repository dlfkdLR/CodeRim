//! Google desktop authorization code flow with S256 PKCE (RFCs 7636, 8252).
use super::{Attempt, Endpoint, Error, Prompt, Reply, transport::opaque};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    time::Duration,
};
use subtle::ConstantTimeEq;
use url::{Url, form_urlencoded};
use zeroize::Zeroizing;

pub(super) const SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";
const AUTH: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const ISSUER: &str = "https://accounts.google.com";

fn random() -> Result<Zeroizing<String>, Error> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *bytes).map_err(|_| Error::Unavailable)?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes.as_slice())))
}

pub(super) fn authorize(
    attempt: &Attempt<'_>,
    id: &str,
    secret: Option<&str>,
    progress: &mut impl FnMut(Prompt),
) -> Result<Zeroizing<String>, Error> {
    let state = random()?;
    let verifier = random()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| Error::Unavailable)?;
    listener
        .set_nonblocking(true)
        .map_err(|_| Error::Unavailable)?;
    let host = listener
        .local_addr()
        .map_err(|_| Error::Unavailable)?
        .to_string();
    let redirect = format!("http://{host}/callback");
    let auth = Url::parse_with_params(
        AUTH,
        [
            ("client_id", id),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("access_type", "online"),
            ("prompt", "select_account consent"),
            ("state", state.as_str()),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ],
    )
    .map_err(|_| Error::Configuration)?;
    let remaining = attempt.remaining()?;
    progress(Prompt {
        url: auth.into(),
        code: None,
        expires_in: remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0),
    });
    // The listener is owned by receive and closed before exchanging the code.
    let code = receive(attempt, listener, &host, &state)?;
    let mut fields = vec![
        ("client_id", id),
        ("code", code.as_str()),
        ("code_verifier", verifier.as_str()),
        ("grant_type", "authorization_code"),
        ("redirect_uri", redirect.as_str()),
    ];
    if let Some(secret) = secret {
        fields.push(("client_secret", secret));
    }
    // Authorization codes are single use. Even an ambiguous network failure
    // requires a fresh user-initiated attempt, never an automatic replay.
    match attempt.post(Endpoint::GoogleToken, &fields)? {
        Reply::Token(token) => Ok(token),
        Reply::RetryAfter(_) => Err(Error::Unavailable),
        _ => Err(Error::Invalid),
    }
}

fn receive(
    attempt: &Attempt<'_>,
    listener: TcpListener,
    host: &str,
    state: &str,
) -> Result<Zeroizing<String>, Error> {
    loop {
        attempt.remaining()?;
        let (mut stream, peer) = match listener.accept() {
            Ok(pair) => pair,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                attempt.wait(Duration::from_millis(25))?;
                continue;
            }
            Err(_) => return Err(Error::Unavailable),
        };
        if peer.ip() != Ipv4Addr::LOCALHOST {
            continue;
        }
        let result = read_request(attempt, &mut stream, host, state);
        // Browsers may preconnect to a loopback server or request a favicon.
        if matches!(result, Ok(None)) {
            continue;
        }
        let status = if result.is_ok() || matches!(result, Err(Error::Declined)) {
            "200 OK"
        } else {
            "400 Bad Request"
        };
        let text = "Return to CodeRim to check sign-in.";
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
             Content-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n{text}",
            text.len()
        );
        // A closed browser tab must not invalidate a complete response.
        let _ = stream.write_all(response.as_bytes());
        return result?.ok_or(Error::Invalid);
    }
}

fn read_request(
    attempt: &Attempt<'_>,
    stream: &mut TcpStream,
    host: &str,
    state: &str,
) -> Result<Option<Zeroizing<String>>, Error> {
    stream
        .set_nonblocking(true)
        .map_err(|_| Error::Unavailable)?;
    let mut bytes = Zeroizing::new([0u8; 16 * 1024]);
    let mut used = 0;
    let cutoff = attempt.exchange.now() + Duration::from_secs(2);
    loop {
        attempt.remaining()?;
        if attempt.exchange.now() >= cutoff {
            return Ok(None);
        }
        match stream.read(&mut bytes[used..]) {
            Ok(0) => return Ok(None),
            Ok(count) => used += count,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                attempt.wait(Duration::from_millis(10))?;
                continue;
            }
            Err(_) => return Ok(None),
        }
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut req = httparse::Request::new(&mut headers);
        match req.parse(&bytes[..used]).map_err(|_| Error::Invalid)? {
            httparse::Status::Complete(size) if size == used => return callback(&req, host, state),
            httparse::Status::Partial if used < bytes.len() => {}
            _ => return Err(Error::Invalid),
        }
    }
}

fn callback(
    request: &httparse::Request<'_, '_>,
    host: &str,
    state: &str,
) -> Result<Option<Zeroizing<String>>, Error> {
    let mut hosts = request
        .headers
        .iter()
        .filter(|h| h.name.eq_ignore_ascii_case("host"));
    if request.method != Some("GET")
        || request.version != Some(1)
        || hosts.next().is_none_or(|h| h.value != host.as_bytes())
        || hosts.next().is_some()
        || request.headers.iter().any(|h| {
            h.name.eq_ignore_ascii_case("transfer-encoding")
                || (h.name.eq_ignore_ascii_case("content-length") && h.value != b"0")
        })
    {
        return Err(Error::Invalid);
    }
    let target = request.path.ok_or(Error::Invalid)?;
    if target == "/favicon.ico" {
        return Ok(None);
    }
    let query = target.strip_prefix("/callback?").ok_or(Error::Invalid)?;
    if query.contains('#')
        || query.split('%').skip(1).any(|s| {
            !s.as_bytes()
                .get(..2)
                .is_some_and(|bytes| bytes.iter().all(u8::is_ascii_hexdigit))
        })
    {
        return Err(Error::Invalid);
    }
    let (mut matched, mut code, mut error) = (false, None, None);
    let mut seen = BTreeSet::new();
    for (name, value) in form_urlencoded::parse(query.as_bytes()) {
        if !seen.insert(name.clone()) {
            return Err(Error::Invalid);
        }
        match name.as_ref() {
            "state" => matched = bool::from(value.as_bytes().ct_eq(state.as_bytes())),
            "code" if opaque(&value) => code = Some(Zeroizing::new(value.into_owned())),
            "error" => error = Some(Error::oauth(&value)),
            "iss" if value == ISSUER => {}
            "scope" if value == SCOPE => {}
            "iss" | "scope" | "code" | "access_token" | "id_token" | "refresh_token"
            | "client_secret" => {
                return Err(Error::Invalid);
            }
            _ => {}
        }
    }
    match (matched, code, error) {
        (true, Some(code), None) => Ok(Some(code)),
        (true, None, Some(error)) => Err(error),
        _ => Err(Error::Invalid),
    }
}
