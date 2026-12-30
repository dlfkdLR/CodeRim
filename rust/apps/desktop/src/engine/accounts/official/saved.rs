//! Reversible Mac Codex account selection. Settings contain opaque keys,
//! and the vault holds folder references. Only the native transaction
//! handles the two login documents.
use super::*;
use coderim_runtime::settings::valid_id;

pub(in crate::engine) type SwitchResult<T> = std::result::Result<T, SwitchError>;
pub(in crate::engine) type Id = [u8; 32];

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::engine) struct Binding {
    pub previous: Option<Id>,
    pub selected: Id,
}

pub(in crate::engine) struct SavedSwitch<'a> {
    pub current: &'a Path,
    pub target: &'a Path,
    pub backup: Option<&'a Path>,
    pub binding: Binding,
    pub valid: &'a dyn Fn() -> bool,
    pub saved: &'a dyn Fn() -> bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine) enum SwitchError {
    Invalid,
    Changed,
    Backup,
    Unavailable,
    Storage,
    Quit,
    Already,
    Limit,
    #[cfg(target_os = "macos")]
    Unsafe,
    #[cfg(target_os = "macos")]
    Busy,
    #[cfg(target_os = "macos")]
    Policy,
}

impl SwitchError {
    pub(super) fn report(self, app: &mut App) {
        let (ko, en) = match self {
            Self::Invalid => (
                "로그인을 확인하지 못했습니다. 공식 도구에서 로그인한 뒤 다시 시도하세요.",
                "Could not verify a login. Sign in with the official tool and try again.",
            ),
            Self::Changed => (
                "확인하는 동안 계정이나 앱 상태가 바뀌었습니다. 전환할 계정을 다시 선택하세요.",
                "The login or app changed during review. Select the account again.",
            ),
            Self::Backup => (
                "현재 계정을 보관할 수 없어 중단했습니다. 키체인과 프로필 폴더를 확인하세요.",
                "Could not save the current account. Check the login keychain and profile folder.",
            ),
            Self::Unavailable => (
                "공식 앱이나 CLI를 확인할 수 없습니다. 설치 상태를 확인하세요.",
                "Could not verify the official app or CLI. Check the installation.",
            ),
            Self::Storage => (
                "기본 로그인 폴더와 파일 저장 방식을 사용할 때만 전환할 수 있습니다.",
                "Switching requires the default login folder and file storage.",
            ),
            Self::Quit => (
                "Codex가 종료되지 않았습니다. 작업을 저장한 뒤 다시 시도하세요.",
                "Codex did not quit. Save your work and try again.",
            ),
            Self::Already => (
                "이미 이 계정으로 로그인되어 있습니다.",
                "Already signed in to this account.",
            ),
            Self::Limit => (
                "현재 계정을 보관할 자리가 필요합니다. 저장된 계정 12개 중 사용하지 않는 계정을 먼저 목록에서 제거하세요.",
                "Make room to save the current login. Remove an unused profile from the list of 12.",
            ),
            #[cfg(target_os = "macos")]
            Self::Unsafe => (
                "로그인 파일의 소유자 또는 접근 권한을 확인할 수 없습니다.",
                "Could not verify the login file's ownership or permissions.",
            ),
            #[cfg(target_os = "macos")]
            Self::Busy => (
                "로그인 파일을 사용 중입니다. 잠시 후 다시 시도하거나 해당 CLI 또는 편집기를 닫으세요.",
                "The login is in use. Try again shortly or close the CLI or editor using it.",
            ),
            #[cfg(target_os = "macos")]
            Self::Policy => (
                "조직의 Codex 로그인 정책이 이 계정의 전환을 허용하지 않습니다.",
                "Your managed Codex sign-in policy does not allow this account.",
            ),
        };
        app.message(ko, en);
    }
}

fn departing(
    vault: &dyn Vault,
    monitor: &Monitor,
    previous: &Account,
) -> SwitchResult<Option<(String, Account)>> {
    for key in &monitor.accounts {
        let saved = Account::load(vault, "codex", key).map_err(|_| SwitchError::Backup)?;
        if saved.scope == previous.scope {
            return Ok(Some((key.clone(), saved)));
        }
    }
    Ok(None)
}

// Reserve the key before the desktop closes. This also lets the engine persist
// a safe, paused state before a worker can change the default login.
pub(super) fn reserve(
    vault: &dyn Vault,
    monitor: &mut Monitor,
    previous: &Account,
) -> SwitchResult<Option<String>> {
    if departing(vault, monitor, previous)?.is_some() {
        return Ok(None);
    }
    if monitor.accounts.len() >= 12 {
        return Err(SwitchError::Limit);
    }
    previous
        .save(vault, "codex", monitor)
        .map(Some)
        .map_err(|_| SwitchError::Backup)
}

struct Destination {
    key: String,
    before: Account,
    after: Account,
    created: bool,
}

impl Destination {
    fn prepare(check: &Check, previous: &Account) -> SwitchResult<Self> {
        let (key, before) = departing(check.vault.as_ref(), &check.monitor, previous)?
            .ok_or(SwitchError::Backup)?;
        let parent = profile_parent(&check.paths).ok_or(SwitchError::Backup)?;
        // Never write to a folder supplied via "Add signed-in profile".
        // Reuse only a CodeRim-managed slot for the departing account.
        let managed = before.folder.parent() == Some(parent.as_path())
            && before
                .folder
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("codex-"))
                .is_some_and(valid_id)
            && before
                .folder
                .canonicalize()
                .is_ok_and(|p| p == before.folder);
        let mut after = previous.clone();
        after.folder = if managed {
            before.folder.clone()
        } else {
            new_profile_folder(&check.paths, "codex").ok_or(SwitchError::Backup)?
        };
        Ok(Self {
            key,
            before,
            after,
            created: !managed,
        })
    }

    fn update(&self, check: &Check) -> bool {
        let vault = check.vault.as_ref();
        let read = || Account::load(vault, "codex", &self.key);
        if !check.alive() || read().as_ref() != Ok(&self.before) {
            return false;
        }
        if self.before == self.after {
            return true;
        }
        let Ok(value) = serde_json::to_string(&self.after) else {
            return false;
        };
        vault.store("codex", &self.key, &value).is_ok() && read().as_ref() == Ok(&self.after)
    }
}

impl Check {
    pub(super) fn switch_saved(&self, plan: &Plan, binding: Binding) -> SwitchResult<()> {
        let destination = plan
            .previous
            .as_ref()
            .map(|a| Destination::prepare(self, a))
            .transpose()?;
        let valid = || {
            self.alive()
                && self.driver.desktop().is_ok_and(|d| d.is_none())
                && Account::load(self.vault.as_ref(), "codex", &plan.key).as_ref()
                    == Ok(&plan.target)
        };
        let saved = || destination.as_ref().is_some_and(|slot| slot.update(self));
        let result = self.driver.switch_saved(SavedSwitch {
            current: &self.paths.codex,
            target: &plan.target.folder,
            backup: destination.as_ref().map(|d| d.after.folder.as_path()),
            binding,
            valid: &valid,
            saved: &saved,
        });
        if result.is_err()
            && let Some(slot) = destination.filter(|d| d.created)
        {
            // Never remove a login, even if an external change interrupted us.
            let _ = fs::remove_dir(slot.after.folder);
        }
        result
    }
}
