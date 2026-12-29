//! Bounded JSONL adapter for synthetic compatibility fixtures. No network or
//! persistence. Supply only dummy QR fields, never a real pairing offer.
use coderim_contracts::{Profile, Snapshot as Companion};
use coderim_mobile::{Error, PairingLink, Result, Session, Snapshot, SnapshotResponse};
use jiff::{Timestamp, tz::TimeZone};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum Input {
    Snapshot {
        profile: String,
        source: Value,
        now: f64,
        zone: String,
        #[serde(default)]
        sessions: Vec<Session>,
        #[serde(default)]
        share_titles: bool,
    },
    Response {
        source: Value,
    },
    Qr {
        relay: String,
        id: String,
        secret: String,
    },
}
fn process(line: &[u8]) -> Result<Value> {
    let input: Input = serde_json::from_slice(line).map_err(|_| Error::Invalid)?;
    match input {
        Input::Snapshot {
            profile,
            source,
            now,
            zone,
            sessions,
            share_titles,
        } => {
            let profile = match profile.as_str() {
                "mac" | "macos" => Profile::Mac,
                "windows" => Profile::Windows,
                _ => return Err(Error::Invalid),
            };
            let content = serde_json::to_vec(&source).map_err(|_| Error::Invalid)?;
            let companion = Companion::decode(&content, profile).map_err(|_| Error::Invalid)?;
            let now = Timestamp::from_nanosecond((now * 1e9).round() as i128)
                .map_err(|_| Error::Invalid)?;
            let zone = TimeZone::get(&zone).map_err(|_| Error::Invalid)?;
            Ok(json!(Snapshot::project(
                &companion,
                profile,
                &sessions,
                share_titles,
                now,
                &zone
            )))
        }
        Input::Response { source } => {
            let content = serde_json::to_vec(&source).map_err(|_| Error::Invalid)?;
            Ok(json!(SnapshotResponse::parse(&content)?))
        }
        Input::Qr { relay, id, secret } => Ok(json!(
            PairingLink::parse(&format!("CODERIM-PAIR-1\n{relay}\n{id}\n{secret}"))?.payload()
        )),
    }
}
fn main() -> io::Result<()> {
    const MAX_LINE: u64 = 10 * 1024 * 1024;
    let mut reader = io::stdin().lock();
    let mut writer = io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        let bytes = reader
            .by_ref()
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)?;
        if bytes == 0 {
            return Ok(());
        }
        if bytes as u64 > MAX_LINE {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let response = process(&line).unwrap_or_else(|error| json!({"error":error.to_string()}));
        writeln!(writer, "{response}")?;
    }
}
