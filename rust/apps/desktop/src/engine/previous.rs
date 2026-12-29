//! Explicit, per-service Keychain migration from CodeRim for macOS 2.1.
use super::*;
use coderim_runtime::legacy_vault::{self, Error, Item, Review};

impl App {
    pub(super) fn previous_button(&self, rows: &mut view::Rows, id: &str) {
        if self.paths.profile != Profile::Mac || !Item::supports(id) {
            return;
        }
        let Some(provider) = contract::provider(id) else {
            return;
        };
        let (ko, en) = match id {
            "codex" => ("Codex 저장 계정 연결", "Link saved Codex accounts"),
            "claude" => (
                "Claude Code 저장 계정 연결",
                "Link saved Claude Code accounts",
            ),
            _ => ("이전 연결 설정 가져오기", "Import previous connection"),
        };
        rows.cmd(
            ko,
            en,
            format!("CodeRim 2.1 · {}", provider.display_name()),
            format!("previous/{id}"),
        );
    }

    pub(super) fn request_previous(&mut self, id: &str) {
        if self.paths.profile != Profile::Mac
            || self.transfer.showing()
            || self.pending.is_some()
            || self.accounts.job.busy()
            || self.login_cleanup.busy()
            || !Item::supports(id)
        {
            return;
        }
        let general = self.section == Section::General && matches!(id, "codex" | "claude");
        let provider = self.section == Section::Providers && self.selected.as_deref() == Some(id);
        let account = self.accounts.visible && self.accounts.owner.as_deref() == Some(id);
        if general || provider || account {
            self.pending = Some(Pending::ReadPrevious(id.to_owned()));
        }
    }

    pub(super) fn read_previous(&mut self, id: &str) {
        if self.paths.profile != Profile::Mac || self.transfer.showing() {
            return;
        }
        match legacy_vault::review(self.vault.as_ref(), id, &self.paths.root, &self.prefs) {
            Ok(Some(review)) if review.count() > 0 => {
                self.pending = Some(Pending::ApplyPrevious(Box::new(review)))
            }
            Ok(Some(_)) => self.message(
                "이미 연결되어 있거나 저장된 설정이 있어 건너뛰었습니다.",
                "Already linked or configured. No changes were made.",
            ),
            Ok(None) => self.message(
                "키체인에서 이전 CodeRim의 저장 항목을 찾지 못했습니다.",
                "No saved CodeRim entry was found in Keychain.",
            ),
            Err(e) => self.previous_error(e),
        }
    }

    pub(super) fn previous_rows(&self, rows: &mut view::Rows, pending: &Pending) {
        let id = match pending {
            Pending::ReadPrevious(id) => id.as_str(),
            Pending::ApplyPrevious(review) => review.provider(),
            _ => return,
        };
        let Some(provider) = contract::provider(id) else {
            return;
        };
        rows.info("이전 CodeRim", "Previous CodeRim", provider.display_name());
        if let Pending::ApplyPrevious(review) = pending {
            for label in &review.labels {
                rows.info("연결할 계정", "Account to link", label);
            }
            if !review.fields.is_empty() {
                rows.info(
                    "가져올 설정",
                    "Settings to import",
                    review.fields.join(" · "),
                );
            }
            if review.skipped > 0 {
                rows.info("이미 연결됨", "Already linked", review.skipped.to_string());
            }
        }
    }
    pub(super) fn apply_previous(&mut self, review: &Review) -> Result<()> {
        if self.paths.profile != Profile::Mac || self.transfer.showing() {
            return Ok(());
        }
        let id = review.provider();
        let next =
            match legacy_vault::apply(self.vault.as_ref(), review, &self.paths.root, &self.prefs) {
                Ok(settings) => settings,
                Err(e) => {
                    self.previous_error(e);
                    return Ok(());
                }
            };
        self.prefs = next;
        if !review.labels.is_empty() {
            if self.accounts.owner.as_deref() == Some(id) {
                self.open_accounts(id);
            }
            let n = review.labels.len();
            let connected = self.services.contains_key(id);
            self.banner = match (self.prefs.ko, connected) {
                (true, true) => format!("계정 {n}개를 연결했습니다. 계정 관리에서 확인하세요."),
                (true, false) => format!(
                    "계정 {n}개를 연결했습니다. 제공업체에서 서비스를 연결하면 계정 관리에 표시됩니다."
                ),
                (false, true) => format!("Linked {n} accounts. Open Manage accounts to review."),
                (false, false) => {
                    format!("Linked {n} accounts. Connect this provider to manage them.")
                }
            };
        } else {
            if let Some(service) = self.services.get_mut(id) {
                service.cancel();
                service.invalidate(&self.prefs.monitors[id].scope(), &mut self.alerts);
                self.publish()?;
                self.remember()?;
            }
            self.message(
                "설정을 가져왔습니다. 연결 대상을 확인한 뒤 조회를 재개하세요.",
                "Settings imported. Review the destination before resuming monitoring.",
            );
        }
        Ok(())
    }
    fn previous_error(&mut self, error: Error) {
        let (ko, en) = match error {
            Error::Locked => (
                "키체인 접근을 허용한 뒤 다시 시도하세요.",
                "Allow Keychain access and try again.",
            ),
            Error::Invalid => (
                "호환되는 계정이나 설정이 없습니다. 원본은 변경하지 않았습니다.",
                "No compatible accounts or settings. The original was left intact.",
            ),
            Error::Full => (
                "서비스당 최대 12개까지 저장할 수 있습니다.",
                "Each service can have up to 12 saved accounts.",
            ),
            Error::Changed => (
                "계정이나 설정이 변경됐습니다. 다시 확인하세요.",
                "The accounts or settings changed. Review them again.",
            ),
            Error::Commit => (
                "저장하지 못했습니다. 원본은 그대로 유지됩니다.",
                "Unable to save. The original data is intact.",
            ),
            Error::Rollback => (
                "저장에 실패했습니다. 키체인에 일부 새 항목이 남아 있을 수 있습니다.",
                "Could not save. Some new Keychain items may remain.",
            ),
        };
        self.message(ko, en)
    }
}
