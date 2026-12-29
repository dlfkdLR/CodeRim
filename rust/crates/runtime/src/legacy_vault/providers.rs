use super::*;
use coderim_providers::connection;

// Use only CodeRim's own per-provider settings, never a user's process
// environment, browsers, other apps' vaults or executable/file overrides.
#[derive(Deserialize)]
struct Connection {
    provider: Provider,
    #[serde(default)]
    environment: BTreeMap<String, Zeroizing<String>>,
}
#[derive(Deserialize)]
struct Provider {
    id: String,
    #[serde(rename = "apiKey")]
    api_key: Option<Zeroizing<String>>,
    #[serde(rename = "workspaceID")]
    workspace: Option<Zeroizing<String>>,
    region: Option<Zeroizing<String>>,
}

fn aliases(id: &str, key: &str) -> &'static [&'static str] {
    match (id, key) {
        ("alibaba", "api_key") => &[
            "ALIBABA_CODING_PLAN_API_KEY",
            "ALIBABA_QWEN_API_KEY",
            "DASHSCOPE_API_KEY",
        ],
        ("azureopenai", "api_key") => &["AZURE_OPENAI_API_KEY"],
        ("azureopenai", "endpoint") => &["AZURE_OPENAI_ENDPOINT"],
        ("azureopenai", "deployment") => &["AZURE_OPENAI_DEPLOYMENT_NAME"],
        ("azureopenai", "api_version") => &["AZURE_OPENAI_API_VERSION"],
        ("amp", "token") => &["AMP_API_KEY"],
        ("codebuff", "token") => &["CODEBUFF_API_KEY"],
        ("crof", "api_key") => &["CROFAI_API_KEY"],
        ("deepgram", "endpoint") => &["DEEPGRAM_API_URL"],
        ("deepseek", "api_key") => &["DEEPSEEK_KEY"],
        ("devin", "organization_id") => &["DEVIN_ORGANIZATION"],
        ("elevenlabs", "api_key") => &["XI_API_KEY"],
        ("fireworks", "api_key") => &["FIREWORKS_KEY"],
        ("fireworks", "account_id") => &["FIREWORKS_ACCOUNT_SLUG"],
        ("glm", "api_key") => &[
            "BIGMODEL_API_KEY",
            "ZHIPUAI_API_KEY",
            "ZHIPU_API_KEY",
            "Z_AI_API_KEY",
        ],
        ("ibmbob", "api_key") => &["BOBSHELL_API_KEY"],
        ("kilo", "token") => &["KILO_API_KEY"],
        ("kimi", "endpoint") => &["KIMI_CODE_BASE_URL"],
        ("kimi", "api_key") => &["KIMI_CODE_API_KEY"],
        ("llmproxy", "api_key") => &["LLM_PROXY_API_KEY"],
        ("llmproxy", "endpoint") => &["LLM_PROXY_BASE_URL"],
        ("litellm", "endpoint") => &["LITELLM_BASE_URL"],
        ("minimax", "api_key") => &["MINIMAX_CODING_API_KEY"],
        ("moonshot", "api_key") => &["MOONSHOT_KEY"],
        ("openai", "admin_key") => &["OPENAI_ADMIN_KEY"],
        ("openrouter", "endpoint") => &["OPENROUTER_API_URL"],
        ("openrouter", "management_key") => &["OPENROUTER_MANAGEMENT_API_KEY"],
        ("vertexai", "project_id") => &[
            "GOOGLE_CLOUD_PROJECT",
            "CLOUDSDK_CORE_PROJECT",
            "GCLOUD_PROJECT",
        ],
        ("warp", "token") => &["WARP_API_KEY"],
        ("xai", "api_key") => &["XAI_MANAGEMENT_API_KEY"],
        ("zenmux", "api_key") => &["ZENMUX_MANAGEMENT_API_KEY"],
        ("clawrouter", "endpoint") => &["CLAWROUTER_BASE_URL"],
        ("chutes", "endpoint") => &["CHUTES_API_URL"],
        ("neuralwatt", "endpoint") => &["NEURALWATT_API_URL"],
        ("sub2api", "endpoint") => &["SUB2API_BASE_URL"],
        _ => &[],
    }
}

fn has_api_token(id: &str) -> bool {
    matches!(
        id,
        "amp" | "codebuff" | "warp" | "kilo" | "copilot" | "devin"
    )
}

pub(super) fn supports(id: &str) -> bool {
    provider(id).is_some_and(|schema| {
        schema.fields.iter().any(|key| match key.as_str() {
            "api_key" | "management_key" | "admin_key" => true,
            "token" => has_api_token(id),
            _ => false,
        })
    })
}

pub(super) fn settings(id: &str, raw: &[u8]) -> Result<BTreeMap<String, Zeroizing<String>>, Error> {
    let mut fields = BTreeMap::new();
    if id == "ollama" {
        let value = std::str::from_utf8(raw).map_err(|_| Error::Invalid)?.trim();
        if !connection::accepts(id, "api_key", value) {
            return Err(Error::Invalid);
        }
        fields.insert("api_key".to_owned(), Zeroizing::new(value.to_owned()));
        return Ok(fields);
    }
    let previous: Connection = serde_json::from_slice(raw).map_err(|_| Error::Invalid)?;
    if previous.provider.id != Item::for_provider(id)?.address()?.1 {
        return Err(Error::Invalid);
    }
    let schema = provider(id).ok_or(Error::Invalid)?;
    for field in &schema.fields {
        let key = field.as_str();
        let property = match key {
            "api_key" => previous.provider.api_key.as_ref(),
            "token" if has_api_token(id) => previous.provider.api_key.as_ref(),
            "region" => previous.provider.region.as_ref(),
            "workspace_id" => previous.provider.workspace.as_ref(),
            _ => None,
        };
        let namespaced = format!("{}_{}", id.replace('-', "_"), key).to_ascii_uppercase();
        let environment = aliases(id, key)
            .iter()
            .filter_map(|name| previous.environment.get(*name))
            .chain(previous.environment.get(&namespaced).filter(|_| {
                matches!(
                    key,
                    "api_key"
                        | "api_version"
                        | "project_id"
                        | "account_id"
                        | "team_id"
                        | "region"
                        | "workspace_id"
                        | "organization_id"
                )
            }));
        for value in property.into_iter().chain(environment) {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            if !connection::accepts(id, key, value)
                || fields.get(key).is_some_and(|v| v.as_str() != value)
            {
                return Err(Error::Invalid);
            }
            fields.insert(key.to_owned(), Zeroizing::new(value.to_owned()));
        }
    }
    // An unsupported route must not silently send a key to a default server.
    if previous.environment.iter().any(|(name, val)| {
        !val.is_empty()
            && [
                "_API_URL",
                "_BASE_URL",
                "_ENDPOINT",
                "_API_HOST",
                "_QUOTA_URL",
            ]
            .iter()
            .any(|suffix| name.ends_with(suffix))
            && !aliases(id, "endpoint").contains(&name.as_str())
    }) {
        return Err(Error::Invalid);
    }
    if !fields.keys().any(|k| {
        matches!(
            k.as_str(),
            "api_key" | "management_key" | "admin_key" | "token"
        )
    }) {
        return Err(Error::Invalid);
    }
    Ok(fields)
}
