//! A saved-profile lookup never joins the scheduled refresh pipeline. Its
//! result belongs to the window which initiated it, including all errors.
use super::*;

pub(in crate::engine) struct Viewed {
    ticket: Ticket,
    key: String,
    original: Monitor,
    reading: std::result::Result<Provider, Failure>,
}

impl App {
    pub(super) fn view_saved_limits(&mut self, original: Monitor, key: String) -> Result<()> {
        if !self.prefs.matches_saved(&self.paths.root)? {
            self.message(
                "설정이 변경됐습니다. 다시 확인하세요.",
                "Settings changed. Check again.",
            );
            return Ok(());
        }
        self.accounts.dismiss_review();
        self.accounts.viewed = None;
        let ticket = self.accounts.job.begin();
        self.accounts.view_lookup = Some(ticket.clone());
        let mut request = providers::Request::new("codex", self.paths.profile, &self.paths.root);
        request.cancelled = ticket.cancelled();
        let vault = self.vault.clone();
        let probe = self.probe;
        let fetch = self.fetch;
        let post = self.post.clone();
        if !self.network.submit(move || {
            if !ticket.active() {
                return;
            }
            let mut one = original.clone();
            one.selected = Some(key.clone());
            one.account_history = false;
            let reading = (|| {
                // No account-history fields, manual API keys or CLI fallback.
                if one.fields.contains("codex_path") {
                    request.config.insert(
                        "codex_path".into(),
                        vault
                            .load("codex", "codex_path")
                            .map_err(|_| Failure::NeedsAuth)?,
                    );
                }
                let mut value =
                    accounts::checked_fetch(&mut request, &one, vault.as_ref(), probe, fetch)?;
                if value.id != "codex" || value.limits.updated_at.is_none() {
                    return Err(Failure::Invalid);
                }
                value.local_usage = None;
                Ok(value)
            })();
            if ticket.active() {
                post.send(Completed::Viewed(Box::new(Viewed {
                    ticket,
                    key,
                    original,
                    reading,
                })));
            }
        }) {
            self.accounts.job.cancel();
            return Err("Could not schedule profile check".into());
        }
        Ok(())
    }
    pub(in crate::engine) fn limits_viewed(&mut self, result: Viewed) -> Result<()> {
        let Viewed {
            ticket,
            key,
            original,
            reading,
        } = result;
        if !self.accounts.job.complete(&ticket)
            || self.prefs.privacy
            || !self.accounts.visible
            || self.accounts.owner.as_deref() != Some("codex")
            || self.prefs.monitors.get("codex") != Some(&original)
            || !self.prefs.allows_limits("codex")
            || !self.accounts.names.contains_key(&key)
            || !self.prefs.matches_saved(&self.paths.root)?
        {
            return Ok(());
        }
        self.accounts.view_lookup = None;
        match reading {
            Ok(value) => self.accounts.viewed = Some((key, value)),
            Err(_) => self.message(
                "저장한 계정과 한도를 확인하지 못했습니다. 로그인 상태를 확인하세요.",
                "No verified reading. Check the saved profile's sign-in.",
            ),
        }
        Ok(())
    }
}
