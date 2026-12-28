//! Compatibility with UsageStorageIdentity / SourceImportSession and the
//! Windows UsageLogSession. These IDs survive moves and reformatting. They
//! deliberately omit cache-write metadata added after event-v2 shipped.

use crate::{Observation, Platform};
use coderim_domain::Usage;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::fmt::Write;

pub(crate) fn hex(bytes: &[u8], platform: Platform) -> String {
    let alphabet = match platform {
        Platform::Mac => b"0123456789abcdef",
        Platform::Windows => b"0123456789ABCDEF",
    };
    let mut text = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        text.push(alphabet[(byte >> 4) as usize] as char);
        text.push(alphabet[(byte & 15) as usize] as char);
    }
    text
}

pub(crate) fn digest(value: &str, platform: Platform) -> String {
    hex(&Sha256::digest(value.as_bytes()), platform)
}

pub(crate) fn stem(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    name.strip_suffix(".jsonl").unwrap_or(name)
}

pub(crate) fn filename_session(path: &str, platform: Platform) -> Option<String> {
    let stem = stem(path);
    if let Some(uuid) = stem.len().checked_sub(36).and_then(|at| stem.get(at..))
        && uuid.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Some(digest(&uuid.to_ascii_lowercase(), platform));
    }
    (platform == Platform::Windows).then(|| digest(path, platform))
}

fn write_usage(text: &mut String, usage: Option<Usage>) {
    if let Some(u) = usage {
        write!(text, "{},{},{}", u.input, u.cached, u.output).unwrap();
    } else {
        text.push_str("none");
    }
}

fn time_id(sample: &Observation, platform: Platform) -> u64 {
    let seconds = sample.occurred_ms.div_euclid(1000);
    let ns = sample.occurred_ms.rem_euclid(1000) * 1_000_000 + i64::from(sample.sub_ms_ns);
    match platform {
        // Swift parses the fractional part relative to 2001-01-01. Adding
        // before subtracting this epoch changes the last bits of many dates.
        Platform::Mac => ((seconds - 978_307_200) as f64 + ns as f64 / 1e9).to_bits(),
        Platform::Windows => ((seconds + 62_135_596_800) * 10_000_000 + ns / 100) as u64,
    }
}

pub(crate) fn codex_event(
    session: Option<&str>,
    sample: &Observation,
    platform: Platform,
) -> String {
    let mut material = String::with_capacity(224);
    write!(
        material,
        "event-v2|session:{}|time:{}|ordinal:",
        session.unwrap_or("unknown"),
        time_id(sample, platform),
    )
    .unwrap();
    if let Some(ordinal) = sample.ordinal {
        write!(material, "{ordinal}").unwrap();
    } else {
        material.push_str("none");
    }
    material.push_str("|last:");
    write_usage(&mut material, sample.last);
    material.push_str("|cumulative:");
    write_usage(&mut material, sample.cumulative);
    digest(&material, platform)
}

pub(crate) fn claude_message(id: &str, platform: Platform) -> String {
    match platform {
        Platform::Mac => digest(&format!("claude-message|{id}"), platform),
        Platform::Windows => digest(id, platform),
    }
}

pub(crate) fn claude_owner(
    session: &str,
    agent: Option<&str>,
    platform: Platform,
) -> (String, Option<String>) {
    let parent = match platform {
        Platform::Mac => digest(&format!("claude-session|{session}"), platform),
        Platform::Windows => digest(session, platform),
    };
    if let Some(agent) = agent {
        let name = agent.strip_prefix("agent-").unwrap_or(agent);
        let id = digest(&format!("claude-agent|{session}|agent-{name}"), platform);
        (id, Some(parent))
    } else {
        (parent, None)
    }
}

/// Project names are display metadata. The path material is transient. An
/// absent installation key never falls back to an unsalted path hash.
pub(crate) fn project(path: &str, key: &[u8], platform: Platform) -> Option<(String, String)> {
    if key.is_empty() || path.is_empty() || path.len() > 4096 || path.chars().any(char::is_control)
    {
        return None;
    }
    let normalized = match platform {
        Platform::Windows => path.replace('\\', "/").trim_end_matches('/').to_owned(),
        Platform::Mac => {
            let mut clean = Vec::new();
            for part in path.split('/') {
                match part {
                    "" | "." => (),
                    ".." => {
                        clean.pop();
                    }
                    other => clean.push(other),
                }
            }
            format!("/{}", clean.join("/"))
        }
    };
    let name = normalized.rsplit('/').next()?;
    if name.is_empty() || matches!(name, "." | "..") || name.len() > 128 || name.contains('\\') {
        return None;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(key).ok()?;
    if platform == Platform::Mac {
        mac.update(b"CodexMeter.project.v1|");
    }
    mac.update(normalized.as_bytes());
    let bytes = mac.finalize().into_bytes();
    let id = hex(&bytes, platform);
    Some((id, name.to_owned()))
}
