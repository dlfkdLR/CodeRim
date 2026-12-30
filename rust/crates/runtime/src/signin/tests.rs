//! Local loopback and a scripted transport only. No browser, vault, user
//! profile, DNS lookup, remote HTTP call or production client is involved.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    sync::mpsc,
    time::Instant,
};
use url::Url;

const GH: &str = "fixture-client";
const GOOGLE: &str = "fixture-client.apps.googleusercontent.com";
const SECRET: &str = "synthetic-secret";
const DEVICE: &str = r#"{"device_code":"synthetic-device","user_code":"ABCD-1234","verification_uri":"https://github.com/login/device","expires_in":900,"interval":5}"#;
const SUCCESS: &str =
    r#"{"access_token":"synthetic-result","token_type":"bearer","scope":"read:user"}"#;
const GOOGLE_RESULT: &str = r#"{"access_token":"synthetic-result","token_type":"Bearer","scope":"https://www.googleapis.com/auth/cloud-platform","expires_in":3599,"id_token":"unused-id","refresh_token":"unused-refresh"}"#;
type Fields = BTreeMap<String, String>;
type Step<'a> = (u16, &'a str);

struct Call {
    at: u64,
    endpoint: Endpoint,
    fields: Fields,
    timeout: Duration,
}

struct Mock<'a> {
    script: &'a [Step<'a>],
    calls: RefCell<Vec<Call>>,
    elapsed: Cell<Duration>,
    loopback_start: Option<Instant>,
    cancel_after: Option<(usize, &'a AtomicBool)>,
}

impl<'a> Mock<'a> {
    fn new(script: &'a [Step<'a>]) -> Self {
        Self {
            script,
            calls: RefCell::default(),
            elapsed: Cell::default(),
            loopback_start: None,
            cancel_after: None,
        }
    }

    // A real TCP socket can still be waiting for the kernel after write_all
    // returns. Advancing a virtual clock on WouldBlock can exhaust the entire
    // sign-in deadline before the first request arrives on a busy runner.
    fn loopback(script: &'a [Step<'a>]) -> Self {
        Self {
            loopback_start: Some(Instant::now()),
            ..Self::new(script)
        }
    }

    fn github(&self) -> Result<String, Error> {
        Client::configured("copilot", GH, None)?.run(self, &AtomicBool::new(false), |_| {})
    }
}

impl Exchange for Mock<'_> {
    fn now(&self) -> Duration {
        self.loopback_start
            .map_or_else(|| self.elapsed.get(), |start| start.elapsed())
    }
    fn sleep(&self, delay: Duration) {
        if self.loopback_start.is_some() {
            std::thread::sleep(delay);
        } else {
            self.elapsed.set(self.now() + delay);
        }
    }
    fn post(
        &self,
        endpoint: Endpoint,
        fields: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<Reply, Error> {
        let mut calls = self.calls.borrow_mut();
        let (status, body) = self.script[calls.len()];
        calls.push(Call {
            at: self.now().as_secs(),
            endpoint,
            timeout,
            fields: fields
                .iter()
                .map(|&(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
        });
        if let Some((n, flag)) = self.cancel_after
            && n == calls.len()
        {
            flag.store(true, Ordering::Release);
        }
        if status == 0 {
            return Err(Error::Unavailable);
        }
        Reply::read(
            endpoint,
            status,
            (status == 429).then_some(40),
            body.as_bytes(),
        )
    }
}

#[test]
fn rejected_configuration_and_pre_cancel_never_start_an_attempt() {
    for (id, client, secret) in [
        ("unknown", GH, None),
        ("copilot", "", None),
        ("copilot", "not a client", None),
        ("copilot", GH, Some(SECRET)),
        ("gemini", GH, None),
        ("gemini", ".apps.googleusercontent.com", None),
        ("gemini-cli", "a.apps.googleusercontent.com.invalid", None),
        ("gemini", GOOGLE, Some("not\r\nvalid")),
        ("gemini-cli", "a/c.apps.googleusercontent.com", None),
    ] {
        assert!(matches!(
            Client::configured(id, client, secret),
            Err(Error::Configuration)
        ));
    }
    assert_eq!(
        sign_in(
            "copilot",
            GH,
            None,
            Arc::new(AtomicBool::new(true)),
            |_| unreachable!()
        ),
        Err(Error::Cancelled)
    );
}

#[test]
fn github_honors_intervals_slow_down_and_transient_backoff() {
    let script = [
        (200, DEVICE),
        (400, r#"{"error":"authorization_pending"}"#),
        (200, r#"{"error":"slow_down","interval":12}"#),
        (200, r#"{"error":"slow_down"}"#),
        (429, ""),
        (503, ""),
        (200, SUCCESS),
    ];
    let mock = Mock::new(&script);
    let mut prompts = 0;
    let token = Client::configured("copilot", GH, None)
        .unwrap()
        .run(&mock, &AtomicBool::new(false), |p| {
            prompts += 1;
            assert_eq!(p.url, github::VERIFY);
            assert!(coderim_presentation::sign_in_destination(&p.url));
            assert_eq!(p.code.as_deref(), Some("ABCD-1234"));
            assert_eq!(p.expires_in, 900);
            assert!(!format!("{p:?}").contains("ABCD"));
        })
        .unwrap();
    assert_eq!(prompts, 1);
    assert_eq!(token, "synthetic-result");
    let calls = mock.calls.borrow();
    assert_eq!(
        calls.iter().map(|c| c.at).collect::<Vec<_>>(),
        [0, 5, 10, 22, 39, 79, 159]
    );
    assert_eq!(calls[0].endpoint, Endpoint::GitHubDevice);
    assert_eq!(calls[0].fields["scope"], "read:user");
    assert_eq!(calls[0].fields.len(), 2);
    for call in &calls[1..] {
        assert_eq!(call.endpoint, Endpoint::GitHubPoll);
        assert_eq!(call.fields["client_id"], GH);
        assert_eq!(
            call.fields["grant_type"],
            "urn:ietf:params:oauth:grant-type:device_code"
        );
        assert_eq!(call.fields["device_code"], "synthetic-device");
        assert_eq!(call.fields.len(), 3);
    }
}

#[test]
fn github_expiry_clips_poll_requests_and_retries_are_finite() {
    let device = DEVICE
        .replace("900", "7")
        .replace("\"interval\":5", "\"interval\":1");
    let script = [
        (200, device.as_str()),
        (400, r#"{"error":"authorization_pending"}"#),
    ];
    let mock = Mock::new(&script);
    assert_eq!(mock.github(), Err(Error::Expired));
    assert_eq!(mock.now(), Duration::from_secs(7));
    assert_eq!(mock.calls.borrow()[1].timeout, Duration::from_secs(2));
    let timeout = Mock::new(&[(200, DEVICE), (0, ""), (0, ""), (0, "")]);
    assert_eq!(timeout.github(), Err(Error::Unavailable));
    assert_eq!(timeout.now(), Duration::from_secs(35));
    assert_eq!(Mock::new(&[(429, "")]).github(), Err(Error::Unavailable));
    let limited = Mock::new(&[
        (200, DEVICE),
        (429, r#"{"error":"slow_down","interval":57}"#),
        (200, SUCCESS),
    ]);
    assert!(limited.github().is_ok());
    assert_eq!(limited.now(), Duration::from_secs(62));
}

#[test]
fn github_rejection_and_configuration_errors_are_terminal_and_redacted() {
    for (name, expected) in [
        ("access_denied", Error::Declined),
        ("expired_token", Error::Expired),
        ("device_flow_disabled", Error::Configuration),
        ("incorrect_client_credentials", Error::Configuration),
        ("synthetic-private-error", Error::Invalid),
    ] {
        let body = format!(r#"{{"error":"{name}","error_description":"synthetic-private-data"}}"#);
        let err = Mock::new(&[(200, DEVICE), (400, &body)])
            .github()
            .unwrap_err();
        assert_eq!(err, expected);
        assert!(!format!("{err:?} {err}").contains("synthetic"));
    }
}

#[test]
fn github_invalid_device_response_never_reaches_the_ui() {
    for bad in [
        DEVICE.replace("github.com", "example.invalid"),
        DEVICE.replace("login/device", "login/device?value=unexpected"),
        DEVICE.replace("ABCD-1234", "evil code"),
        DEVICE.replace("synthetic-device", ""),
        DEVICE.replace("synthetic-device", "ABCD-1234"),
        DEVICE.replace("900", "901"),
        DEVICE.replace("device_code", "missing"),
    ] {
        let script = [(200, bad.as_str())];
        let result = Client::GitHub(GH).run(
            &Mock::new(&script),
            &AtomicBool::new(false),
            |_| unreachable!(),
        );
        assert_eq!(result, Err(Error::Invalid));
    }
}

#[test]
fn both_protocols_reject_ambiguous_malformed_or_oversized_tokens() {
    for endpoint in [Endpoint::GoogleToken, Endpoint::GitHubPoll] {
        let success =
            r#"{"access_token":"synthetic-result","token_type":"Bearer","expires_in":55}"#;
        for (status, body) in [
            (200, "broken".to_owned()),
            (200, "{}".to_owned()),
            (200, " ".repeat(32 * 1024 + 1)),
            (302, success.to_owned()),
            (400, success.to_owned()),
            (200, success.replace("Bearer", "Basic")),
            (200, success.replace("synthetic-result", "malformed value")),
            (200, success.replace("synthetic-result", "")),
            (200, success.replace('{', r#"{"error":"access_denied","#)),
            (200, success.replace('{', r#"{"access_token":"duplicate","#)),
            (
                200,
                success.replace('{', r#"{"scope":"wider-than-requested","#),
            ),
        ] {
            assert!(matches!(
                Reply::read(endpoint, status, None, body.as_bytes()),
                Err(Error::Invalid)
            ));
        }
        assert!(matches!(
            Reply::read(endpoint, 200, None, success.replace("55", "0").as_bytes()),
            Err(Error::Expired)
        ));
    }
}

#[test]
fn cancelling_at_prompt_or_during_exchange_cannot_return_a_token() {
    for client in [Client::GitHub(GH), Client::Google(GOOGLE, None)] {
        let stopped = AtomicBool::new(false);
        let mock = Mock::new(&[(200, DEVICE)]);
        assert_eq!(
            client.run(&mock, &stopped, |_| stopped.store(true, Ordering::Release)),
            Err(Error::Cancelled)
        );
    }
    let stopped = AtomicBool::new(false);
    let mock = Mock {
        cancel_after: Some((2, &stopped)),
        ..Mock::new(&[(200, DEVICE), (200, SUCCESS)])
    };
    assert_eq!(
        Client::GitHub(GH).run(&mock, &stopped, |_| {}),
        Err(Error::Cancelled)
    );
}

fn google_page(prompt: Prompt) -> Fields {
    assert!(coderim_presentation::sign_in_destination(&prompt.url));
    assert!(!prompt.url.contains(SECRET));
    assert_eq!(prompt.code, None);
    assert_eq!(prompt.expires_in, 300);
    let parsed = Url::parse(&prompt.url).unwrap();
    let fields: Fields = parsed.query_pairs().into_owned().collect();
    assert_eq!(fields.len(), 9);
    assert_eq!(fields["client_id"], GOOGLE);
    assert_eq!(fields["response_type"], "code");
    assert_eq!(fields["code_challenge_method"], "S256");
    assert_eq!(fields["scope"], google::SCOPE);
    assert_eq!(fields["access_type"], "online");
    assert_eq!(fields["prompt"], "select_account consent");
    let debug = format!("{prompt:?}");
    for key in ["state", "code_challenge"] {
        assert_eq!(fields[key].len(), 43);
        assert!(!debug.contains(&fields[key]));
    }
    fields
}

fn browser(fields: &Fields, request: &str) -> TcpStream {
    let redirect = Url::parse(&fields["redirect_uri"]).unwrap();
    assert_eq!(redirect.path(), "/callback");
    assert_eq!(redirect.host_str(), Some("127.0.0.1"));
    let address = SocketAddr::from(([127, 0, 0, 1], redirect.port().unwrap()));
    let mut browser = TcpStream::connect_timeout(&address, Duration::from_secs(3)).unwrap();
    browser
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let text = request
        .replace("{host}", &address.to_string())
        .replace("{state}", &fields["state"]);
    browser.write_all(text.as_bytes()).unwrap();
    browser
}

const APPROVE: &str = "GET /callback?state={state}&code=4%2Fsynthetic&iss=https%3A%2F%2Faccounts.google.com HTTP/1.1\r\nHost: {host}\r\n\r\n";

#[test]
fn both_google_clients_bind_the_verifier_redirect_and_optional_secret_to_one_request() {
    for (id, secret) in [("gemini", Some(SECRET)), ("gemini-cli", None)] {
        let mock = Mock::loopback(&[(200, GOOGLE_RESULT)]);
        let mut page = Fields::new();
        let mut browser_socket = None;
        let token = Client::configured(id, GOOGLE, secret)
            .unwrap()
            .run(&mock, &AtomicBool::new(false), |prompt| {
                page = google_page(prompt);
                browser_socket = Some(browser(&page, APPROVE));
            })
            .unwrap();
        assert_eq!(token, "synthetic-result");
        let calls = mock.calls.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].endpoint, Endpoint::GoogleToken);
        let body = &calls[0].fields;
        assert_eq!(body["client_id"], GOOGLE);
        assert_eq!(body["code"], "4/synthetic");
        assert_eq!(body["grant_type"], "authorization_code");
        assert_eq!(body["redirect_uri"], page["redirect_uri"]);
        assert_eq!(body.get("client_secret").map(String::as_str), secret);
        let verifier = &body["code_verifier"];
        assert_eq!(verifier.len(), 43);
        assert_ne!(page["state"], *verifier);
        assert_eq!(
            URL_SAFE_NO_PAD.encode(Sha256::digest(verifier)),
            page["code_challenge"]
        );
        assert!(!page.values().any(|field| field.contains(verifier)));
        let mut reply = String::new();
        browser_socket.unwrap().read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 200"));
        assert!(reply.contains("Cache-Control: no-store"));
        for private in ["synthetic", &page["state"], verifier, &token] {
            assert!(!reply.contains(private));
        }
    }
}

#[test]
fn google_waits_for_a_delayed_loopback_callback() {
    let mock = Mock::loopback(&[(200, GOOGLE_RESULT)]);
    let mut pending = None;
    let result = Client::Google(GOOGLE, None).run(&mock, &AtomicBool::new(false), |prompt| {
        let fields = google_page(prompt);
        pending = Some(std::thread::spawn(move || {
            // Let the real nonblocking listener enter its polling loop.
            std::thread::sleep(Duration::from_millis(35));
            browser(&fields, APPROVE)
        }));
    });
    let _socket = pending.unwrap().join().unwrap();
    assert_eq!(result, Ok("synthetic-result".to_owned()));
    assert_eq!(mock.calls.borrow().len(), 1);
}

#[test]
fn google_denial_and_invalid_callbacks_never_exchange_the_code() {
    for (request, expected) in [
        (
            APPROVE.replace("code=4%2Fsynthetic", "error=access_denied"),
            Error::Declined,
        ),
        (APPROVE.replace("{state}", "different"), Error::Invalid),
        (
            APPROVE.replace("state={state}", "state={state}&%73tate=duplicate"),
            Error::Invalid,
        ),
        (APPROVE.replace("state={state}&", ""), Error::Invalid),
        (APPROVE.replace("{host}", "localhost"), Error::Invalid),
        (
            APPROVE.replace("{host}", "{host}\r\nHost: {host}"),
            Error::Invalid,
        ),
        (APPROVE.replace("GET ", "POST "), Error::Invalid),
        (APPROVE.replace("/callback?", "/invalid?"), Error::Invalid),
        (
            APPROVE.replace("accounts.google.com", "example.invalid"),
            Error::Invalid,
        ),
        (
            APPROVE.replace("&code", "&error=access_denied&code"),
            Error::Invalid,
        ),
        (
            APPROVE.replace("&code", "&access_token=untrusted&code"),
            Error::Invalid,
        ),
        (APPROVE.replace("&code", "&code=first&code"), Error::Invalid),
        (APPROVE.replace("4%2Fsynthetic", "4%ZZ"), Error::Invalid),
        (APPROVE.replace("4%2Fsynthetic", ""), Error::Invalid),
        (APPROVE.replace("4%2Fsynthetic", "code%0A"), Error::Invalid),
    ] {
        let mock = Mock::loopback(&[]);
        let mut local = None;
        let outcome = Client::Google(GOOGLE, None).run(&mock, &AtomicBool::new(false), |p| {
            local = Some(browser(&google_page(p), &request));
        });
        assert_eq!(outcome, Err(expected));
        assert!(mock.calls.borrow().is_empty());
    }
}

#[test]
fn google_expiry_and_a_cancelled_late_token_are_never_successful() {
    let mock = Mock::new(&[]);
    let expired = Client::Google(GOOGLE, None).run(&mock, &AtomicBool::new(false), |_| {
        mock.elapsed.set(Duration::from_secs(300));
    });
    assert_eq!(expired, Err(Error::Expired));
    let stopped = AtomicBool::new(false);
    let late = Mock {
        cancel_after: Some((1, &stopped)),
        ..Mock::loopback(&[(200, GOOGLE_RESULT)])
    };
    let mut local = None;
    let result = Client::Google(GOOGLE, None).run(&late, &stopped, |p| {
        local = Some(browser(&google_page(p), APPROVE));
    });
    assert_eq!(result, Err(Error::Cancelled));
}

#[test]
fn google_failed_single_use_exchange_is_not_replayed_and_retry_has_fresh_state_and_pkce() {
    let mut previous = None;
    for (status, body, expected) in [
        (503, "", Err(Error::Unavailable)),
        (400, r#"{"error":"invalid_grant"}"#, Err(Error::Expired)),
        (
            400,
            r#"{"error":"invalid_client"}"#,
            Err(Error::Configuration),
        ),
        (200, GOOGLE_RESULT, Ok("synthetic-result".to_owned())),
    ] {
        let script = [(status, body)];
        let mock = Mock::loopback(&script);
        let mut local = None;
        let result = Client::Google(GOOGLE, None).run(&mock, &AtomicBool::new(false), |p| {
            let page = google_page(p);
            if let Some((state, challenge)) = previous.take() {
                assert_ne!(page["state"], state);
                assert_ne!(page["code_challenge"], challenge);
            }
            previous = Some((page["state"].clone(), page["code_challenge"].clone()));
            local = Some(browser(&page, APPROVE));
        });
        assert_eq!(mock.calls.borrow().len(), 1);
        assert_eq!(result, expected);
    }
}

#[test]
fn concurrent_google_prompts_have_distinct_listeners_and_cannot_swap_state() {
    let (tx, rx) = mpsc::channel();
    let workers: Vec<_> = (0..2)
        .map(|index| {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mock = Mock::loopback(&[(200, GOOGLE_RESULT)]);
                Client::Google(GOOGLE, None).run(&mock, &AtomicBool::new(false), |p| {
                    let (release, wait) = mpsc::channel::<()>();
                    tx.send((index, google_page(p), release)).unwrap();
                    wait.recv_timeout(Duration::from_secs(5)).unwrap();
                })
            })
        })
        .collect();
    let mut prompts: Vec<_> = (0..2)
        .map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap())
        .collect();
    prompts.sort_by_key(|p| p.0);
    let a = &prompts[0].1;
    let b = &prompts[1].1;
    for key in ["state", "code_challenge", "redirect_uri"] {
        assert_ne!(a[key], b[key]);
    }
    let _first = browser(a, &APPROVE.replace("{state}", &b["state"]));
    let _second = browser(b, APPROVE);
    for (_, _, release) in prompts {
        release.send(()).unwrap();
    }
    let results: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
    assert_eq!(
        results,
        [Err(Error::Invalid), Ok("synthetic-result".to_owned())]
    );
}

#[test]
fn unsigned_requests_only_put_synthetic_values_in_url_encoded_post_bodies() {
    let flag = AtomicBool::new(false);
    let network = Network::new(&flag).unwrap();
    for (endpoint, url) in [
        (
            Endpoint::GitHubDevice,
            "https://github.com/login/device/code",
        ),
        (
            Endpoint::GitHubPoll,
            "https://github.com/login/oauth/access_token",
        ),
        (Endpoint::GoogleToken, "https://oauth2.googleapis.com/token"),
    ] {
        let req = network
            .prepare(endpoint, &[("example", "synthetic+/=")])
            .build()
            .unwrap();
        assert_eq!(req.method(), reqwest::Method::POST);
        assert_eq!(req.url().as_str(), url);
        assert_eq!(req.headers()["accept"], "application/json");
        assert_eq!(
            req.headers()["content-type"],
            "application/x-www-form-urlencoded"
        );
        assert_eq!(
            req.body().unwrap().as_bytes().unwrap(),
            b"example=synthetic%2B%2F%3D"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn pending_transport_is_interrupted_on_cancel_or_deadline() {
    let flag = AtomicBool::new(false);
    let request = async {
        flag.store(true, Ordering::Release);
        std::future::pending::<Result<(), Error>>().await
    };
    let result = transport::interruptible(&flag, Duration::from_secs(1), request).await;
    assert_eq!(result, Err(Error::Cancelled));
    let result = transport::interruptible(
        &AtomicBool::new(false),
        Duration::from_millis(1),
        std::future::pending::<Result<(), Error>>(),
    )
    .await;
    assert_eq!(result, Err(Error::Unavailable));
}
