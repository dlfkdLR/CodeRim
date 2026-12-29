//! Read-only provider adapters for the desktop worker. The caller owns account
//! selection, secret storage, scheduling, cache invalidation and publication.
#![forbid(unsafe_code)]

mod accounts;
mod activity;
mod allowances;
mod bedrock;
mod billing;
mod chutes;
mod claude;
mod cloud;
mod codex;
pub mod connection;
mod doubao;
mod editors;
mod google;
mod http;
mod jetbrains;
#[cfg(test)]
mod matrix;
mod plans;
mod privacy;
mod proxies;
mod quotas;
mod reports;
mod signed;
mod statements;
mod subscriptions;
mod supplement;
mod tools;
mod value;
mod windsurf;
mod wire;
mod zen;
use coderim_contracts::{Profile, Provider, Snapshot};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// A single request bound to the account selected by the app. Deliberately
/// has no Debug or Serialize implementation. It may contain a private key.
pub struct Request {
    pub id: String,
    pub profile: Profile,
    pub data_root: PathBuf,
    pub config: BTreeMap<String, String>,
    pub allow_paid: bool,
    /// An imported CodeRim login needs an authoritative workspace ID.
    /// A plan or a display name cannot stand in for this identifier.
    pub require_codex_account_id: bool,
    pub cancelled: Arc<AtomicBool>,
    // A private, per-request side channel. Never put account identifiers in
    // Provider, which is also exported to the CLI, widgets and mobile.
    measured_account: Option<OnceLock<MeasuredAccount>>,
}

/// Only a verified scope can establish continuity between quota readings.
/// Other adapters may report useful limits without establishing identity.
#[derive(Clone, Default, Eq, PartialEq)]
pub enum MeasuredAccount {
    #[default]
    Unreported,
    Unknown,
    Verified(String),
}

impl Request {
    pub fn new(id: &str, profile: Profile, data_root: &Path) -> Self {
        Self {
            id: id.to_owned(),
            profile,
            data_root: data_root.to_owned(),
            config: BTreeMap::new(),
            allow_paid: false,
            require_codex_account_id: false,
            cancelled: Arc::new(AtomicBool::new(false)),
            measured_account: None,
        }
    }

    /// Opt in only for a connected tool's quota measurement. This neither
    /// reads profile history nor refreshes a login.
    pub fn capture_account(&mut self) {
        self.measured_account = Some(OnceLock::new());
    }

    pub fn measured_account(&self) -> MeasuredAccount {
        self.measured_account
            .as_ref()
            .and_then(OnceLock::get)
            .cloned()
            .unwrap_or_default()
    }

    fn record_account(&self, scope: Option<String>) -> Result<(), Failure> {
        if let Some(output) = &self.measured_account {
            output
                .set(scope.map_or(MeasuredAccount::Unknown, MeasuredAccount::Verified))
                .map_err(|_| Failure::Invalid)?;
        }
        Ok(())
    }

    /// Only pass response-verified user and workspace identifiers here.
    /// Component boundaries, including optional identifiers, are significant.
    /// Neither the input nor the derived value belongs in a public snapshot.
    fn record_principal(&self, fields: &[&str]) -> Result<(), Failure> {
        use sha2::{Digest, Sha256};
        if self.measured_account.is_none() {
            return Ok(());
        }
        if fields.is_empty() || fields[0].trim().is_empty() {
            return self.record_account(None);
        }
        let mut digest = Sha256::new();
        for field in std::iter::once(&self.id[..]).chain(fields.iter().copied()) {
            if field.len() > 2048 || field.chars().any(char::is_control) {
                return self.record_account(None);
            }
            digest.update((field.len() as u64).to_be_bytes());
            digest.update(field.as_bytes());
        }
        self.record_account(Some(format!("{:x}", digest.finalize())))
    }

    fn check(&self) -> Result<(), Failure> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(Failure::Cancelled);
        }
        Ok(())
    }

    fn setting(&self, key: &str) -> Option<&str> {
        self.config
            .get(key)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
    }
}

/// Closed error taxonomy. Network bodies, server messages, local paths, CLI
/// arguments, identity values and credentials must never be used as UI text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Unavailable,
    NeedsAuth,
    AccessDenied,
    Unsupported,
    RateLimited,
    PaidConsent,
    Waiting,
    Invalid,
    Cancelled,
}

pub fn fetch(request: &Request) -> Result<Provider, Failure> {
    request.check()?;
    if tokio::runtime::Handle::try_current().is_ok() {
        return Err(Failure::Unavailable);
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Failure::Unavailable)?;
    let result = runtime.block_on(fetch_async(request));
    runtime.shutdown_timeout(Duration::from_millis(100));
    result
}

pub async fn fetch_async(request: &Request) -> Result<Provider, Failure> {
    request.check()?;
    let result = {
        let until_cancelled = async {
            loop {
                tokio::time::sleep(Duration::from_millis(40)).await;
                if request.check().is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            biased;
            _ = until_cancelled => Err(Failure::Cancelled),
            _ = tokio::time::sleep(Duration::from_secs(20)) => Err(Failure::Unavailable),
            result = collect(request) => result,
        }
    };
    request.check()?;
    checked(request, result?)
}

fn checked(request: &Request, row: Provider) -> Result<Provider, Failure> {
    request.check()?;
    let candidate = Snapshot {
        generated_at: row.limits.updated_at.unwrap_or_default(),
        providers: vec![row],
    };
    candidate
        .validate(request.profile)
        .map_err(|_| Failure::Invalid)?;
    candidate
        .providers
        .into_iter()
        .next()
        .ok_or(Failure::Invalid)
}

async fn collect(request: &Request) -> Result<Provider, Failure> {
    match request.id.as_str() {
        "codex" => codex::fetch(request).await,
        "claude" => claude::fetch(request),
        "jetbrains" => jetbrains::fetch(request),
        _ => {
            preflight(request)?;
            let mut client = http::Client::new(request)?;
            if request.id == "ollama" {
                client.ollama_env = std::env::var("OLLAMA_API_KEY").ok();
            }
            query(&client).await
        }
    }
}

fn preflight(request: &Request) -> Result<(), Failure> {
    request.check()?;
    let descriptor = coderim_contracts::provider(&request.id).ok_or(Failure::Unsupported)?;
    if descriptor.paid && !request.allow_paid {
        return Err(Failure::PaidConsent);
    }
    Ok(())
}

async fn query(client: &http::Client<'_>) -> Result<Provider, Failure> {
    preflight(client.request)?;
    if reports::enabled(client) {
        return privacy::guard(client, reports::read(client).await?);
    }
    let rows = match client.id() {
        "ollama-local" | "ollama" | "opencode" | "copilot" | "cursor" | "grok" | "commandcode"
        | "glm" | "gemini" | "gemini-cli" => tools::read(client).await?,
        "fireworks" | "deepinfra" | "ibmbob" | "moonshot" | "elevenlabs" | "aiand"
        | "neuralwatt" | "zenmux" => billing::read(client).await?,
        "llmproxy" | "litellm" => proxies::read(client).await?,
        "chutes" => chutes::read(client).await?,
        "t3chat" | "perplexity" | "qoder" | "manus" => accounts::read(client).await?,
        "wayfinder" | "warp" | "amp" | "kiro" | "kilo" | "zed" | "codebuff" | "augment" => {
            editors::read(client).await?
        }
        "deepseek" | "groq" | "minimax" | "kimi" | "devin" | "factory" => {
            subscriptions::read(client).await?
        }
        "alibaba" | "alibabatokenplan" | "qwencloud" => plans::read(client).await?,
        "zoommate" | "abacus" | "stepfun" | "longcat" | "notion" | "mimo" => {
            allowances::read(client).await?
        }
        "sakana" | "mistral" => statements::read(client).await?,
        "azureopenai" | "vertexai" => cloud::read(client).await?,
        "bedrock" => bedrock::read(client).await?,
        "doubao" => doubao::read(client).await?,
        "windsurf" => windsurf::read(client).await?,
        "opencode-zen" => zen::read(client).await?,
        "openai" | "openrouter" | "poe" | "xai" => activity::read(client).await?,
        "clawrouter" | "clinepass" | "crof" | "deepgram" | "sub2api" | "synthetic" | "venice" => {
            quotas::read(client).await?
        }
        _ => return Err(Failure::Unsupported),
    };
    privacy::guard(client, rows.finish(client.request, client.now)?)
}

/// Account preview only. Never published to companion, widget or relay.
#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    pub label: String,
    pub workspace: String,
    pub scope: String,
}

/// Resolve the same tool used by the account verification worker. No profile
/// contents are copied to the process command line.
pub fn codex_program(request: &Request) -> Result<PathBuf, Failure> {
    if request.id != "codex" || tokio::runtime::Handle::try_current().is_ok() {
        return Err(Failure::Invalid);
    }
    request.check()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Failure::Unavailable)?;
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(10), codex::resolve(request))
            .await
            .map_err(|_| Failure::Unavailable)?
    })
}

/// Explicit profile selection reads account information from the official
/// app-server or Claude's non-secret profile metadata. No login files copied.
pub fn identity(request: &Request) -> Result<Identity, Failure> {
    request.check()?;
    let value = match request.id.as_str() {
        "codex" => {
            if tokio::runtime::Handle::try_current().is_ok() {
                return Err(Failure::Unavailable);
            }
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| Failure::Unavailable)?;
            rt.block_on(async {
                tokio::time::timeout(Duration::from_secs(15), codex::identity(request))
                    .await
                    .map_err(|_| Failure::Unavailable)?
            })?
        }
        "claude" => {
            let scope = claude::scope(request).ok_or(Failure::NeedsAuth)?;
            let path = request.setting("claude_profile").ok_or(Failure::Invalid)?;
            let bytes = coderim_contracts::read_bounded(Path::new(path), 262144)
                .map_err(|_| Failure::NeedsAuth)?;
            let profile = wire::parse(&bytes)?;
            let acct = &profile["oauthAccount"];
            let text = |key: &str| {
                acct[key]
                    .as_str()
                    .filter(|s| {
                        !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
                    })
                    .map(str::to_owned)
            };
            if claude::scope(request).as_ref() != Some(&scope) {
                return Err(Failure::NeedsAuth);
            }
            Identity {
                label: text("emailAddress")
                    .or_else(|| text("displayName"))
                    .unwrap_or_else(|| format!("Claude · {}", &scope[..8])),
                workspace: text("organizationName")
                    .or_else(|| text("organizationUuid"))
                    .unwrap_or_else(|| "Claude".into()),
                scope,
            }
        }
        _ => return Err(Failure::Unsupported),
    };
    request.check()?;
    Ok(value)
}
