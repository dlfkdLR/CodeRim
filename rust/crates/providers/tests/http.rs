//! Exercise the public API, including client creation and cancellation,
//! against an isolated loopback server. No registered service is contacted.
use coderim_contracts::{Profile, State};
use coderim_providers::{Failure, Request, fetch_async};
use std::{path::Path, sync::atomic::Ordering, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::timeout,
};

async fn start(profile: Profile) -> (TcpListener, Request) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut request = Request::new("wayfinder", profile, Path::new("fixture"));
    request.config.insert(
        "endpoint".to_owned(),
        format!("http://{}", listener.local_addr().unwrap()),
    );
    (listener, request)
}

async fn accept(listener: &TcpListener, path: &str) -> TcpStream {
    let (stream, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert_eq!(line, format!("GET {path} HTTP/1.1\r\n"));
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        assert!(!line.to_lowercase().starts_with("authorization:"));
        assert!(!line.to_lowercase().starts_with("cookie:"));
    }
    reader.into_inner()
}

#[tokio::test(flavor = "current_thread")]
async fn native_http_client_projects_the_gateway_in_both_profiles() {
    for profile in [Profile::Mac, Profile::Windows] {
        let (listener, request) = start(profile).await;
        let server = async {
            for (path, body) in [
                ("/healthz", r#"{"status":"ok"}"#),
                ("/router/models", r#"{"dry_run":true}"#),
                ("/v1/savings?period=30d", r#"{"requests":15,"tokens":317}"#),
            ] {
                let mut stream = accept(&listener, path).await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        };
        let (_, result) = timeout(Duration::from_secs(5), async {
            tokio::join!(server, fetch_async(&request))
        })
        .await
        .unwrap();
        let row = result.unwrap();
        assert_eq!(row.id, "wayfinder");
        assert_eq!(row.limits.state, State::Ready);
        assert_eq!(row.plan.as_deref(), Some("Dry run"));
        assert_eq!(row.limits.windows[1].used_count, Some(15));
        assert_eq!(row.limits.windows[2].used_count, Some(317));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn cancelling_with_an_incomplete_body_closes_the_connection() {
    let (listener, request) = start(Profile::native()).await;
    let server = async {
        let mut stream = accept(&listener, "/healthz").await;
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1024\r\n\r\n{")
            .await
            .unwrap();
        request.cancelled.store(true, Ordering::Release);
        // Platforms differ on whether cancelling a partial response ends the
        // stream cleanly or resets it. In either case the client must leave.
        assert!(matches!(stream.read(&mut [0; 32]).await, Ok(0) | Err(_)));
    };
    let (_, result) = timeout(Duration::from_secs(5), async {
        tokio::join!(server, fetch_async(&request))
    })
    .await
    .unwrap();
    assert_eq!(result, Err(Failure::Cancelled));
}
