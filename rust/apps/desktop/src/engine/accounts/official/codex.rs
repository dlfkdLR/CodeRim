//! Sign-in is owned by a short-lived, signed Codex app-server. Its browser
//! callback and completion belong to this login only. No exports or tokens.
use super::*;
use crate::engine::accounts::browser::Browser;
use coderim_presentation::CodexLogin;
use serde_json::{Value, json};
use std::net::Ipv4Addr;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    process::Command,
    sync::mpsc,
    time::timeout,
};

const SIGN_IN: Duration = Duration::from_secs(300);
const MAX_OUTPUT: u64 = 2 * 1024 * 1024;

pub(super) fn login(command: std::process::Command, ticket: &Ticket, post: &Post) -> bool {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    runtime.block_on(session(command.into(), ticket, post))
}

async fn session(mut command: Command, ticket: &Ticket, post: &Post) -> bool {
    if !ticket.active() {
        return false;
    }
    let Ok(mut child) = command
        .arg("app-server")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
    else {
        return false;
    };
    let Some(mut input) = child.stdin.take() else {
        return false;
    };
    let Some(output) = child.stdout.take() else {
        return false;
    };
    let mut lines = BufReader::new(output.take(MAX_OUTPUT)).lines();
    let expires = Instant::now() + SIGN_IN;
    let mut login_id = None;
    let cancelled = async {
        while ticket.active() {
            tokio::time::sleep(Duration::from_millis(75)).await;
        }
    };
    let progress = async {
        let (id, link) = timeout(Duration::from_secs(20), begin(&mut input, &mut lines))
            .await
            .ok()??;
        login_id = Some(id.clone());
        if !ticket.active() {
            return None;
        }
        let (tx, mut rx) = mpsc::channel(1);
        let browser = Browser::new(ticket.clone(), link.clone(), tx, expires);
        post.send(Completed::BrowserReady(Box::new(browser)));
        let mut submitted = None;
        loop {
            tokio::select! {
                biased;
                message = lines.next_line() => {
                    let message: Value = serde_json::from_str(&message.ok()??).ok()?;
                    if let Some(ok) = completed(&message, &id) {
                        login_id = None;
                        return Some(ok);
                    }
                }
                value = rx.recv(), if submitted.is_none() => {
                    let value = value?;
                    if !ticket.active() || child.try_wait().ok()?.is_some() {
                        return None;
                    }
                    // Wait for an explicit completion from this tool. A socket
                    // write alone never establishes the account's identity.
                    match timeout(Duration::from_secs(3), deliver(&link, value, ticket)).await {
                        Ok(Some(socket)) => submitted = Some(socket),
                        _ if ticket.active() => post.send(Completed::BrowserRetry(ticket.clone())),
                        _ => return None,
                    }
                }
            }
        }
    };
    let result = tokio::select! {
        biased;
        _ = cancelled => false,
        result = timeout(SIGN_IN, progress) => result.ok().flatten().unwrap_or(false),
    };
    if let Some(id) = login_id {
        let cancel = json!({"id":3,"method":"account/login/cancel","params":{"loginId":id}});
        let _ = timeout(Duration::from_millis(300), write(&mut input, cancel)).await;
    }
    drop(input);
    if timeout(Duration::from_millis(500), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
    result && ticket.active()
}

fn completed(message: &Value, id: &str) -> Option<bool> {
    let params = &message["params"];
    (message["method"] == "account/login/completed" && params["loginId"] == id)
        .then(|| params["success"] == true && params["error"].is_null())
}

async fn write(input: &mut (impl AsyncWriteExt + Unpin), value: Value) -> Option<()> {
    input
        .write_all(format!("{value}\n").as_bytes())
        .await
        .ok()?;
    input.flush().await.ok()
}

async fn begin(
    input: &mut (impl AsyncWriteExt + Unpin),
    lines: &mut tokio::io::Lines<impl AsyncBufReadExt + Unpin>,
) -> Option<(String, CodexLogin)> {
    let hello = json!({"id":1,"method":"initialize","params":{
        "clientInfo":{"name":"coderim","title":"CodeRim","version":env!("CARGO_PKG_VERSION")},
        "capabilities":{"optOutNotificationMethods":["remoteControl/status/changed"]}
    }});
    write(input, hello).await?;
    let mut expected = 1;
    loop {
        let text = lines.next_line().await.ok()??;
        let mut response: Value = serde_json::from_str(&text).ok()?;
        if response["id"] != expected {
            continue;
        }
        if !response["error"].is_null() || !response["result"].is_object() {
            return None;
        }
        if expected == 1 {
            write(input, json!({"method":"initialized","params":{}})).await?;
            let start = json!({
                "id":2, "method":"account/login/start",
                "params":{"type":"chatgpt","useHostedLoginSuccessPage":true}
            });
            write(input, start).await?;
            expected = 2;
            continue;
        }
        let result = response["result"].take();
        let id = result["loginId"].as_str()?;
        if result["type"] != "chatgpt" || id.is_empty() || id.len() > 256 {
            return None;
        }
        return Some((
            id.into(),
            CodexLogin::from_app_server(result["authUrl"].as_str()?)?,
        ));
    }
}

// The caller cannot select a network destination. Recheck the original
// challenge in the worker, use IPv4 loopback, and never follow redirects.
async fn deliver(link: &CodexLogin, value: String, ticket: &Ticket) -> Option<TcpStream> {
    if !ticket.active() {
        return None;
    }
    let path = link.return_path(&value)?;
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, link.port()))
        .await
        .ok()?;
    if !ticket.active() {
        return None;
    }
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        link.authority()
    );
    stream.write_all(request.as_bytes()).await.ok()?;
    Some(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn challenge(port: u16) -> String {
        format!(
            "https://auth.openai.com/oauth/authorize?response_type=code&code_challenge_method=S256&code_challenge=0123456789012345678901234567890123456789012&state=fixture-only-state&redirect_uri=http%3A%2F%2Flocalhost%3A{port}%2Fauth%2Fcallback"
        )
    }

    #[tokio::test]
    async fn starts_a_browser_login_and_only_accepts_its_completion() {
        let init = json!({"id":1,"result":{"userAgent":"fixture"}});
        let extra = json!({"method":"account/updated","params":{}});
        let start =
            json!({"id":2,"result":{"type":"chatgpt","loginId":"one","authUrl":challenge(1455)}});
        let fixture = format!("{init}\n{extra}\n{start}\n");
        let mut input = Vec::new();
        let (id, link) = begin(&mut input, &mut fixture.as_bytes().lines())
            .await
            .unwrap();
        assert_eq!(link.port(), 1455);
        assert_eq!(id, "one");
        let requests = String::from_utf8(input)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0]["method"], "initialize");
        assert_eq!(requests[1]["method"], "initialized");
        assert_eq!(requests[2]["method"], "account/login/start");
        assert_eq!(requests[2]["params"]["type"], "chatgpt");
        assert_eq!(requests[2]["params"]["useHostedLoginSuccessPage"], true);

        let mut done =
            json!({"method":"account/login/completed","params":{"loginId":"one","success":true}});
        assert_eq!(completed(&extra, &id), None);
        assert_eq!(completed(&done, "two"), None);
        assert_eq!(completed(&done, &id), Some(true));
        done["params"]["error"] = json!("denied");
        assert_eq!(completed(&done, &id), Some(false));
        done["params"]["error"] = Value::Null;
        done["params"]["success"] = json!(false);
        assert_eq!(completed(&done, &id), Some(false));
    }

    #[tokio::test]
    async fn delivers_only_the_current_callback_to_the_tools_loopback_port() {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = server.local_addr().unwrap().port();
        let link = CodexLogin::from_app_server(&challenge(port)).unwrap();
        let mut job = Job::default();
        let stale = job.begin();
        let ticket = job.begin();
        let url = format!(
            "http://localhost:{port}/auth/callback?state=fixture-only-state&code=example%2Bvalue&scope=openid"
        );
        assert!(deliver(&link, url.clone(), &stale).await.is_none());
        assert!(
            deliver(&link, url.replace("fixture", "other"), &ticket)
                .await
                .is_none()
        );
        let request = timeout(Duration::from_secs(3), async {
            let mut socket = deliver(&link, url, &ticket).await.unwrap();
            socket.shutdown().await.unwrap();
            let (mut accepted, peer) = server.accept().await.unwrap();
            assert!(peer.ip().is_loopback());
            let mut request = String::new();
            accepted.read_to_string(&mut request).await.unwrap();
            request
        })
        .await
        .unwrap();
        assert_eq!(
            request,
            format!(
                "GET /auth/callback?code=example%2Bvalue&state=fixture-only-state HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n"
            )
        );
    }
}
