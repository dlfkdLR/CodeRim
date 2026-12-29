//! In-process synthetic desktop and phone. Requests are piped to the local
//! Node fixture host, never dispatched to an HTTP provider. Do not supply
//! user data, production credentials or real pairing offers.
use coderim_contracts::{Profile, Snapshot};
use coderim_mobile::{
    Call, Command, Credential, Desktop, Endpoint, Error, Event, Phase, Relay, Reply, Result,
    Session, Transport,
};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

const ORIGIN: &str = "https://relay.test";
const FIXED: i64 = 1768478400;
const CAP: u64 = 1024 * 1024;

fn read() -> Result<Option<Value>> {
    let mut data = Vec::new();
    io::stdin()
        .lock()
        .take(CAP)
        .read_until(b'\n', &mut data)
        .map_err(|_| Error::Offline)?;
    if data.is_empty() {
        return Ok(None);
    }
    if data.len() >= CAP as usize {
        return Err(Error::Invalid);
    }
    serde_json::from_slice(&data)
        .map(Some)
        .map_err(|_| Error::Invalid)
}
fn write(data: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{data}")
        .and_then(|_| out.flush())
        .map_err(|_| Error::Offline)
}

struct Local;
impl Transport for Local {
    fn execute(&self, call: &Call) -> Result<(u16, Vec<u8>)> {
        if !call.url().starts_with("https://relay.test/v1/") {
            return Err(Error::Invalid);
        }
        write(json!({"call":call}))?;
        let reply = read()?.ok_or(Error::Offline)?;
        let status = reply["status"]
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .ok_or(Error::Invalid)?;
        let data = serde_json::to_vec(&reply["body"]).map_err(|_| Error::Invalid)?;
        Ok((status, data))
    }
}

fn main() -> Result<()> {
    let (profile, bytes) = match std::env::args().nth(1).as_deref() {
        Some("macos") => (
            Profile::Mac,
            include_bytes!("../../../compat/baseline/macos/snapshot.json").as_slice(),
        ),
        Some("windows") => (
            Profile::Windows,
            include_bytes!("../../../compat/baseline/windows/snapshot.json").as_slice(),
        ),
        _ => return Err(Error::Invalid),
    };
    let snapshot = Snapshot::decode(bytes, profile).map_err(|_| Error::Invalid)?;
    let sessions = [Session {
        provider_id: "codex".into(),
        phase: Phase::Working,
        title: "Synthetic task".into(),
        since: Some((FIXED - 20) as f64),
    }];
    let mut desktop = Desktop::new(profile, "Fixture");
    let mut phone = None;
    let relay = Relay::new(Local);
    while let Some(input) = read()? {
        let result = if let Some(value) = input.get("phone") {
            let command: Command =
                serde_json::from_value(value.clone()).map_err(|_| Error::Invalid)?;
            match command.send(&relay, phone.as_ref())? {
                Reply::Created { stored } => {
                    phone = Some(Credential::from_storage(&stored)?);
                    json!({"kind":"created"})
                }
                reply => json!(reply),
            }
        } else {
            match input["desktop"].as_str() {
                Some("start") => desktop.start(Endpoint::parse(ORIGIN)?)?,
                Some("step") => {}
                Some("disconnect") => desktop.disconnect(),
                Some("cancel") => desktop.cancel(),
                _ => return Err(Error::Invalid),
            }
            let now = Timestamp::from_second(input["now"].as_i64().unwrap_or(FIXED))
                .map_err(|_| Error::Invalid)?;
            let share = input["titles"].as_bool().unwrap_or_default();
            let event = if let Some(job) =
                desktop.next(now, Some(&snapshot), &sessions, share, &TimeZone::UTC)
            {
                desktop.complete(job.run(&relay), now)
            } else {
                Event::None
            };
            if let Event::Failed(error) = event {
                return Err(error);
            }
            json!({"event":format!("{event:?}"),"payload":desktop.offer().map(|o|o.link.payload())})
        };
        write(json!({"result":result}))?;
    }
    Ok(())
}
