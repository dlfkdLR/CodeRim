//! A provider picker's public state. No connection values reach the native sheet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ready,
    Setup,
    Checking,
    Registered,
    Failed,
    SaveFailed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub status: Status,
    pub detail: String,
    /// An opaque, account-bound action, absent while busy, paused or billable.
    pub retry: Option<String>,
}

impl Choice {
    pub fn is_added(&self) -> bool {
        matches!(
            self.status,
            Status::Checking | Status::Registered | Status::Failed
        )
    }
}

/// The sheet and filtered list must agree about which rows can move.
/// Only public catalog text participates, never an account name or status.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Match {
    Exact,
    Prefix,
    Name,
    Alias,
    Guide,
}

pub fn search_rank(query: &str, id: &str, name: &str, guides: [&str; 2]) -> Option<Match> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Some(Match::Exact);
    }
    let name = name.to_lowercase();
    let compact = |s: &str| s.replace([' ', '-', '_', '.'], "");
    let key = compact(&needle);
    let names = [compact(id), compact(&name)];
    if !key.is_empty() {
        if names.contains(&key) {
            return Some(Match::Exact);
        }
        if names.iter().any(|n| n.starts_with(&key)) {
            return Some(Match::Prefix);
        }
        if names.iter().any(|n| n.contains(&key)) {
            return Some(Match::Name);
        }
        let aliases: &[&str] = match id {
            "codex" => &["openaichatgpt", "openaicodex", "코덱스", "챗지피티"],
            "claude" => &["anthropicclaudecode", "클로드코드", "앤트로픽"],
            "copilot" => &["깃허브코파일럿"],
            "cursor" => &["커서"],
            "gemini" => &["googleantigravitygemini", "안티그래비티"],
            "gemini-cli" => &["googlegeminicli", "제미나이"],
            "glm" => &["zai"],
            "factory" => &["팩토리", "드로이드"],
            "bedrock" => &["awsamazon", "amazonbedrock"],
            "azureopenai" => &["microsoftazureopenai"],
            "ollama" => &["올라마클라우드"],
            "ollama-local" => &["올라마로컬"],
            "openai" => &["오픈에이아이"],
            "opencode" => &["오픈코드고"],
            "opencode-zen" => &["오픈코드젠"],
            _ => &[],
        };
        if aliases.iter().any(|alias| alias.contains(&key)) {
            return Some(Match::Alias);
        }
    }
    guides
        .iter()
        .any(|guide| guide.to_lowercase().contains(&needle))
        .then_some(Match::Guide)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_search_prefers_public_names_to_aliases_and_setup_guides() {
        let find = |query, id, name| {
            search_rank(
                query,
                id,
                name,
                ["Using an OpenAI API key", "관리자 키 입력"],
            )
        };
        assert_eq!(find(" Open AI ", "openai", "OpenAI"), Some(Match::Exact));
        assert_eq!(find("openai", "codex", "Codex"), Some(Match::Alias));
        assert_eq!(find("openai", "other", "Other"), Some(Match::Guide));
        assert_eq!(find("관리자", "openai", "OpenAI"), Some(Match::Guide));
        assert_eq!(find("Z.ai", "glm", "GLM"), Some(Match::Alias));
        assert_eq!(
            find("클로드 코드", "claude", "Claude Code"),
            Some(Match::Alias)
        );
        assert_eq!(find("골프", "claude", "Claude Code"), None);
        assert_eq!(find("---", "codex", "Codex"), None);
        assert_eq!(find(" ", "codex", "Codex"), Some(Match::Exact));
    }
}
