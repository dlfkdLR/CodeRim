use super::*;
use coderim_contracts::Profile;
use serde_json::json;
use std::{
    fs,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Default)]
struct Fixture {
    old: Mutex<Vec<u8>>,
    entries: Mutex<BTreeMap<(String, String), String>>,
    reject: Mutex<String>,
    denied: bool,
    changes_on: usize,
    reads: AtomicUsize,
}
impl Fixture {
    fn previous_data(&self, raw: impl AsRef<[u8]>) {
        *self.old.lock().unwrap() = raw.as_ref().to_owned();
    }
}
impl Vault for Fixture {
    fn previous(&self, item: Item<'_>) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        item.address()?;
        if self.denied {
            return Err(VaultError::Unavailable);
        }
        let mut bytes = self.old.lock().unwrap().clone();
        if bytes.is_empty() {
            return Err(VaultError::Missing);
        }
        if self.reads.fetch_add(1, Ordering::Relaxed) + 1 == self.changes_on {
            bytes.push(b' ');
        }
        Ok(Zeroizing::new(bytes))
    }
    fn load(&self, id: &str, f: &str) -> Result<String, VaultError> {
        self.entries
            .lock()
            .unwrap()
            .get(&(id.to_owned(), f.to_owned()))
            .cloned()
            .ok_or(VaultError::Missing)
    }
    fn store(&self, id: &str, f: &str, s: &str) -> Result<(), VaultError> {
        if f == *self.reject.lock().unwrap() {
            return Err(VaultError::Unavailable);
        }
        self.entries
            .lock()
            .unwrap()
            .insert((id.to_owned(), f.to_owned()), s.to_owned());
        Ok(())
    }
    fn remove(&self, id: &str, f: &str) -> Result<(), VaultError> {
        self.entries
            .lock()
            .unwrap()
            .remove(&(id.to_owned(), f.to_owned()));
        Ok(())
    }
}

fn fixture() -> (tempfile::TempDir, Settings) {
    let tmp = tempfile::tempdir().unwrap();
    let settings = Settings::load_for(tmp.path(), Profile::Mac).unwrap().0;
    (tmp, settings)
}
fn codex(n: usize) -> String {
    let accounts = (0..n)
        .map(|i| {
            let workspace = format!("workspace-{i}");
            json!({"workspaceID":workspace,"email":"shared@example.invalid",
        "id":format!("{}:{workspace}user-{i}",workspace.len()),"loginData":"c3ludGhldGlj"})
        })
        .collect::<Vec<_>>();
    serde_json::to_string(&accounts).unwrap()
}

#[test]
fn names_are_references_only_and_repeated_import_skips_no_longer_unique_items() {
    let (d, p) = fixture();
    let v = Fixture::default();
    v.previous_data(codex(2));
    let req = review(&v, "codex", d.path(), &p).unwrap().unwrap();
    assert_eq!(req.count(), 2);
    assert_ne!(req.labels[0], req.labels[1]);
    assert!(v.entries.lock().unwrap().is_empty());
    let next = apply(&v, &req, d.path(), &p).unwrap();
    assert_eq!(next.ordered, p.ordered);
    let mon = &next.monitors["codex"];
    assert_eq!(mon.accounts.len(), 2);
    assert!(mon.selected.is_none());
    let a = Account::load(&v, "codex", &mon.accounts[0]).unwrap();
    assert!(resolve(&v, "codex", &a).is_ok());
    assert!(!a.folder.exists());
    let stored = fs::read_to_string(d.path().join("preferences.json")).unwrap();
    for pattern in [
        "workspace-",
        "shared@example",
        "user-",
        "c3ludGhldGlj",
        "loginData",
        "LinkedAccounts",
    ] {
        assert!(!stored.contains(pattern));
    }
    assert!(
        v.entries
            .lock()
            .unwrap()
            .values()
            .all(|s| !s.contains("loginData") && !s.contains("c3ludGhldGlj"))
    );
    let current = Settings::existing(d.path()).unwrap();
    let repeated = review(&v, "codex", d.path(), &current).unwrap().unwrap();
    assert_eq!(repeated.count(), 0);
    assert_eq!(repeated.skipped, 2);
    v.previous_data(codex(3));
    let third = review(&v, "codex", d.path(), &current).unwrap().unwrap();
    assert_eq!(third.count(), 1);
    let current = apply(&v, &third, d.path(), &current).unwrap();
    assert_eq!(current.monitors["codex"].accounts.len(), 3);
    v.previous_data("[]");
    assert!(resolve(&v, "codex", &a).is_err());
}

#[test]
fn different_unicode_length_conventions_match_the_claude_status_line() {
    let (d, p) = fixture();
    let v = Fixture::default();
    let org = "조직";
    let id = format!("{:x}", Sha256::digest(format!("{}:{org}user", org.len())));
    let old = json!([{"id":id,"email":"c@example.invalid","organizationID":org,"accountID":"user",
        "oauthData":"YXNk","profileData":"YWJj"}])
    .to_string();
    v.previous_data(&old);
    let req = review(&v, "claude", d.path(), &p).unwrap().unwrap();
    let next = apply(&v, &req, d.path(), &p).unwrap();
    let a = Account::load(&v, "claude", &next.monitors["claude"].accounts[0]).unwrap();
    assert_eq!(a.scope, format!("{:X}", Sha256::digest("2:조직user")));
    let mut r = coderim_providers::Request::new("claude", Profile::Mac, d.path());
    a.link_request(&v, &mut r).unwrap();
    assert_eq!(r.config["account_scope"], a.scope);
    assert!(!r.config.contains_key("claude_profile"));
    v.previous_data(old.replace("조직", "other"));
    assert!(matches!(
        review(&v, "claude", d.path(), &next),
        Err(Error::Invalid)
    ));
    assert!(a.link_request(&v, &mut r).is_err());
}

#[test]
fn stale_review_source_and_settings_abort_with_no_residue() {
    let (d, p) = fixture();
    let v = Fixture {
        changes_on: 3,
        ..Default::default()
    };
    v.previous_data(codex(2));
    let req = review(&v, "codex", d.path(), &p).unwrap().unwrap();
    assert_eq!(apply(&v, &req, d.path(), &p), Err(Error::Changed));
    assert!(v.entries.lock().unwrap().is_empty());
    assert_eq!(Settings::existing(d.path()).unwrap(), p);
    v.previous_data(codex(1));
    assert_eq!(apply(&v, &req, d.path(), &p), Err(Error::Changed));
    let mut updated = p.clone();
    updated.ko = !p.ko;
    updated.save(d.path()).unwrap();
    v.previous_data(codex(2));
    assert_eq!(apply(&v, &req, d.path(), &p), Err(Error::Changed));
    assert_eq!(Settings::existing(d.path()).unwrap(), updated);
    assert!(v.entries.lock().unwrap().is_empty());
}

#[test]
fn invalid_duplicate_missing_full_and_locked_sources_fail_without_altering_preferences() {
    let (d, p) = fixture();
    let v = Fixture::default();
    assert!(review(&v, "codex", d.path(), &p).unwrap().is_none());
    let row = codex(1);
    let inner = &row[1..row.len() - 1];
    for malformed in [
        "{}".to_owned(),
        format!("[{inner},{inner}]"),
        row.replace("11:", "1:"),
        codex(13),
    ] {
        v.previous_data(malformed);
        assert!(review(&v, "codex", d.path(), &p).is_err());
    }
    let locked = Fixture {
        denied: true,
        ..Default::default()
    };
    assert!(matches!(
        review(&locked, "codex", d.path(), &p),
        Err(Error::Locked)
    ));
    assert!(Item::Provider("codex").address().is_err());
    assert!(Item::for_provider("unknown").is_err());
    assert_eq!(Settings::existing(d.path()).unwrap(), p);
}

#[test]
fn connection_uses_matching_source_only_keeps_requests_paused_and_never_overwrites() {
    let (d, p) = fixture();
    let v = Fixture::default();
    let old = json!({"provider":{"id":"openrouter","apiKey":"fixture-key"},
        "environment":{"OPENROUTER_API_URL":"https://example.invalid/api","UNRELATED":"no"},
        "allowBillableRequests":true})
    .to_string();
    v.previous_data(&old);
    let req = review(&v, "openrouter", d.path(), &p).unwrap().unwrap();
    assert_eq!(req.fields, vec!["api_key", "endpoint"]);
    *v.reject.lock().unwrap() = "endpoint".into();
    assert!(apply(&v, &req, d.path(), &p).is_err());
    assert!(v.entries.lock().unwrap().is_empty());
    v.reject.lock().unwrap().clear();
    let next = apply(&v, &req, d.path(), &p).unwrap();
    let m = &next.monitors["openrouter"];
    assert!(m.paused);
    assert!(!m.account_history);
    assert_eq!(v.load("openrouter", "api_key").unwrap(), "fixture-key");
    assert_eq!(v.entries.lock().unwrap().len(), 2);
    let text = fs::read_to_string(d.path().join("preferences.json")).unwrap();
    assert!(!text.contains("fixture-key") && !text.contains("example.invalid"));
    v.previous_data(old.replace("fixture-key", "other"));
    let conflict = review(&v, "openrouter", d.path(), &next).unwrap().unwrap();
    assert_eq!(conflict.count(), 0);
    assert_eq!(v.load("openrouter", "api_key").unwrap(), "fixture-key");
}

#[test]
fn provider_aliases_are_isolated_and_incompatible_routes_are_rejected() {
    assert_eq!(
        Item::for_provider("opencode").unwrap().address().unwrap().1,
        "opencodego"
    );
    assert_eq!(
        Item::for_provider("opencode-zen")
            .unwrap()
            .address()
            .unwrap()
            .1,
        "opencode"
    );
    assert_eq!(
        Item::for_provider("gemini-cli")
            .unwrap()
            .address()
            .unwrap()
            .1,
        "gemini"
    );
    assert_eq!(
        Item::for_provider("gemini").unwrap().address().unwrap().1,
        "antigravity"
    );
    assert_eq!(
        providers::settings("ollama", b"ollama-fixture").unwrap()["api_key"].as_str(),
        "ollama-fixture"
    );
    assert!(
        providers::settings("openai", br#"{"provider":{"id":"wrong","apiKey":"demo"}}"#).is_err()
    );
    assert!(
        providers::settings(
            "glm",
            br#"{"provider":{"id":"zai"},"environment":{"GLM_API_KEY":"demo"}}"#
        )
        .is_ok()
    );
    assert!(providers::settings("openrouter", br#"{"provider":{"id":"openrouter","apiKey":"demo"},"environment":{"OPENROUTER_API_URL":"bad url"}}"#).is_err());
    assert!(providers::settings("openai", br#"{"provider":{"id":"openai","apiKey":"demo"},"environment":{"OPENAI_API_URL":"https://example.invalid"}}"#).is_err());
}

#[test]
fn unsupported_logins_never_prompt_or_fall_back_to_another_host() {
    for id in ["codex", "claude", "ollama", "openai", "amp", "glm"] {
        assert!(Item::supports(id));
    }
    for id in ["cursor", "gemini", "kiro", "ollama-local", "unknown"] {
        assert!(!Item::supports(id));
    }
    for name in ["GLM_API_HOST", "GLM_QUOTA_URL", "GLM_ENDPOINT"] {
        let raw = serde_json::json!({"provider":{"id":"zai","apiKey":"test"},
            "environment":{name: "https://example.invalid"}});
        assert!(providers::settings("glm", raw.to_string().as_bytes()).is_err());
    }
}

#[test]
fn a_link_does_not_accept_an_unattributed_reading_or_repeat_the_quota_probe() {
    use coderim_providers::{Failure, Request};
    let (d, p) = fixture();
    let v = Fixture::default();
    v.previous_data(codex(1));
    let req = review(&v, "codex", d.path(), &p).unwrap().unwrap();
    let next = apply(&v, &req, d.path(), &p).unwrap();
    let mut m = next.monitors["codex"].clone();
    m.selected = Some(m.accounts[0].clone());
    let mut r = Request::new("codex", Profile::Mac, d.path());
    let value = crate::accounts::checked_fetch(
        &mut r,
        &m,
        &v,
        |_| panic!("extra identity probe"),
        |r| {
            assert!(r.require_codex_account_id);
            Err(Failure::Unavailable)
        },
    );
    assert_eq!(value.err(), Some(Failure::NeedsAuth));
}
