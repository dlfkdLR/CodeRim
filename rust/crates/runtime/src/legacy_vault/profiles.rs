use super::*;
use coderim_providers::{Failure, Identity};

// Swift Codable stores Data fields as base64. Do not deserialize loginData,
// oauthData or profileData into the Rust account/settings model.
#[derive(Deserialize)]
struct Saved {
    id: String,
    email: String,
    #[serde(rename = "workspaceID")]
    workspace: Option<String>,
    #[serde(rename = "organizationID")]
    organization: Option<String>,
    #[serde(rename = "accountID")]
    account: Option<String>,
}

fn label(text: &str) -> Result<&str, Error> {
    if text.is_empty()
        || text.trim() != text
        || text.len() > 256
        || text.chars().any(char::is_control)
    {
        return Err(Error::Invalid);
    }
    Ok(text)
}

pub(super) fn accounts(id: &str, raw: &[u8], root: &Path) -> Result<Vec<Account>, Error> {
    let saved: Vec<Saved> = serde_json::from_slice(raw).map_err(|_| Error::Invalid)?;
    if saved.len() > 12 {
        return Err(Error::Full);
    }
    let mut seen = BTreeSet::new();
    let mut scopes = BTreeSet::new();
    let mut result = Vec::new();
    for entry in saved {
        let email = label(&entry.email)?;
        let (workspace, scope) = match id {
            "codex" => {
                let workspace = label(entry.workspace.as_deref().ok_or(Error::Invalid)?)?;
                let prefix = format!("{}:{workspace}", workspace.len());
                let subject = entry.id.strip_prefix(&prefix).ok_or(Error::Invalid)?;
                label(subject)?;
                (
                    workspace,
                    format!("{:x}", Sha256::digest(format!("{email}\0{workspace}"))),
                )
            }
            "claude" => {
                let org = label(entry.organization.as_deref().ok_or(Error::Invalid)?)?;
                let principal = label(entry.account.as_deref().ok_or(Error::Invalid)?)?;
                // Swift vault IDs count UTF-8 bytes. The status helper uses
                // UTF-16 units and uppercase hex, including for non-ASCII IDs.
                let swift = format!("{}:{org}{principal}", org.len());
                if entry.id != format!("{:x}", Sha256::digest(swift)) {
                    return Err(Error::Invalid);
                }
                let helper = format!("{}:{org}{principal}", org.encode_utf16().count());
                (org, format!("{:X}", Sha256::digest(helper)))
            }
            _ => return Err(Error::Invalid),
        };
        let binding = format!("{:x}", Sha256::digest(format!("{id}\0{}", entry.id)));
        if !seen.insert(binding.clone()) || !scopes.insert(scope.clone()) {
            return Err(Error::Invalid);
        }
        // A logical location for the activity model, never an active CLI
        // directory. A previous profile must not inherit another user's logs.
        let folder = root.join("LinkedAccounts").join(&binding);
        let mut account = Account::new(
            Identity {
                label: email.to_owned(),
                workspace: workspace.to_owned(),
                scope,
            },
            folder,
            false,
        )
        .map_err(|_| Error::Invalid)?;
        account.previous = Some(binding);
        result.push(account);
    }
    Ok(result)
}

/// The source can change after preview or removal. Re-read its exact item and
/// verify the principal. Neither the email nor a list index is a lookup key.
pub fn resolve(vault: &dyn Vault, id: &str, account: &Account) -> Result<Account, Failure> {
    let source = account.previous.as_deref().ok_or(Failure::Invalid)?;
    let item = match id {
        "codex" => Item::Codex,
        "claude" => Item::Claude,
        _ => return Err(Failure::Unsupported),
    };
    let bytes = vault.previous(item).map_err(|_| Failure::NeedsAuth)?;
    if bytes.len() > 4_194_304 {
        return Err(Failure::Invalid);
    }
    let root = account
        .folder
        .parent()
        .and_then(Path::parent)
        .ok_or(Failure::Invalid)?;
    accounts(id, &bytes, root)
        .map_err(|_| Failure::Invalid)?
        .into_iter()
        .find(|a| a.previous.as_deref() == Some(source) && a == account)
        .ok_or(Failure::NeedsAuth)
}
