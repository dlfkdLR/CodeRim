//! The UI and headless commands review and activate exactly the same
//! candidate. Existing databases never become converter destinations.
use super::*;
use coderim_domain::periods::{Bounds, WeekStart};
use coderim_migration::{
    Input, Preview, Report, Stage,
    exchange::{self, Kept, Selection},
};
use coderim_runtime::legacy::Choices;
use std::{fs, sync::Arc};

pub(crate) struct Request {
    pub lock: Arc<DirectoryLock>,
    pub profile: Profile,
    pub before: Settings,
    pub now: Timestamp,
    pub zone: TimeZone,
    pub week: Option<WeekStart>,
}

enum Candidate {
    First(Box<Preview>),
    Switch(Box<exchange::Review>),
}

pub(crate) struct Review {
    candidate: Candidate,
    pub choices: Option<Choices>,
    pub before: Settings,
    pub next: Settings,
}

fn selection(prefs: &Settings) -> Selection {
    Selection {
        ordered: prefs.ordered.clone(),
        muted: prefs
            .monitors
            .iter()
            .filter_map(|(id, m)| m.muted.then_some(id.clone()))
            .collect(),
        week: prefs.week,
        limits_disabled: prefs.limits_disabled.clone(),
        collection_disabled: prefs.collection_disabled.clone(),
    }
}

fn pause(prefs: &mut Settings) -> Result<()> {
    prefs.mobile_paired = false;
    prefs.mobile_titles = false;
    prefs.completion = false;
    prefs.completion_banners = false;
    prefs.thresholds = false;
    for monitor in prefs.monitors.values_mut() {
        // Notification subscriptions and queued requests are scoped to a
        // monitor generation. A retained history never re-arms them.
        monitor.revision = coderim_runtime::settings::opaque_id().map_err(|_| Error::Invalid)?;
        monitor.paused = true;
        monitor.account_history = false;
        monitor.profile_binding = None;
    }
    Ok(())
}
impl Request {
    fn bounds(&self, next: &mut Settings) -> Result<Bounds> {
        if let Some(week) = self.week {
            next.week = week;
        }
        Bounds::at(self.now.as_millisecond(), self.zone.clone(), next.week)
            .map_err(|_| Error::Invalid)
    }
    pub fn prepare(
        self,
        dir: &Path,
        home: &Path,
        signal: impl FnMut(Stage) -> Result<()>,
    ) -> Result<Review> {
        if !dir.is_absolute()
            || !fs::symlink_metadata(dir)?.is_dir()
            || self.lock.root().starts_with(dir.canonicalize()?)
            || dir.canonicalize()?.starts_with(self.lock.root())
        {
            return Err(Error::Invalid);
        }
        let inputs = Input::from_directory(dir)?;
        let win = matches!(inputs.first(), Some(Input::Windows(_)));
        let ids = inputs
            .iter()
            .flat_map(|input| match input {
                Input::Mac { source, .. } => vec![source.as_str().to_owned()],
                Input::Windows(_) => vec!["codex".to_owned(), "claude".to_owned()],
            })
            .collect();
        let active = self.lock.root().join(migration::ACTIVE);
        let occupied = active.try_exists()? || !self.before.ordered.is_empty();
        if occupied && (self.profile != Profile::Mac || win) {
            return Err(Error::Occupied);
        }
        let mut base = self.before.clone();
        if occupied {
            base.ordered.clear();
        }
        let mut choices = Choices::load(dir, home, win, &base, ids).map_err(|_| Error::Invalid)?;
        let bounds = self.bounds(&mut choices.next)?;
        let candidate = if occupied {
            pause(&mut choices.next)?;
            Candidate::Switch(Box::new(exchange::prepare(
                &inputs,
                self.lock,
                bounds,
                u64::MAX,
                signal,
            )?))
        } else {
            Candidate::First(Box::new(migration::prepare_locked(
                &inputs,
                self.lock,
                bounds,
                u64::MAX,
                signal,
            )?))
        };
        if !choices.unchanged() {
            return Err(Error::Changed);
        }
        Ok(Review {
            candidate,
            before: self.before,
            next: choices.next.clone(),
            choices: Some(choices),
        })
    }
    pub fn restore(self, item: &Kept, signal: impl FnMut(Stage) -> Result<()>) -> Result<Review> {
        if self.profile != Profile::Mac {
            return Err(Error::Invalid);
        }
        let mut next = self.before.clone();
        next.ordered.clear();
        let selection = &item.selection;
        next.week = selection.week;
        next.limits_disabled.clone_from(&selection.limits_disabled);
        next.collection_disabled
            .clone_from(&selection.collection_disabled);
        for id in &selection.ordered {
            next.connect(id).map_err(|_| Error::Invalid)?;
            next.monitor(id).map_err(|_| Error::Invalid)?.muted = selection.muted.contains(id);
        }
        pause(&mut next)?;
        let bounds = self.bounds(&mut next)?;
        let review = exchange::restore(self.lock, item, bounds, u64::MAX, signal)?;
        Ok(Review {
            candidate: Candidate::Switch(Box::new(review)),
            before: self.before,
            next,
            choices: None,
        })
    }
}

impl Review {
    pub fn report(&self) -> &Report {
        match &self.candidate {
            Candidate::First(preview) => preview.report(),
            Candidate::Switch(review) => review.report(),
        }
    }
    pub fn exchange(&self) -> Option<&exchange::Review> {
        match &self.candidate {
            Candidate::First(_) => None,
            Candidate::Switch(review) => Some(review),
        }
    }
    pub fn confirmation(&self) -> Result<String> {
        let source = match &self.candidate {
            Candidate::First(preview) => preview.confirmation(),
            Candidate::Switch(review) => review.confirmation()?,
        };
        match &self.choices {
            Some(settings) => settings.confirmation(&source, &self.before),
            None => legacy::restore_confirmation(&source, &self.before, self.next.week),
        }
        .map_err(|_| Error::Invalid)
    }
    pub fn cancel(self) -> Result<()> {
        match self.candidate {
            Candidate::First(preview) => preview.cancel(),
            Candidate::Switch(review) => review.cancel(),
        }
    }
    pub fn commit(
        self,
        lock: &DirectoryLock,
        snapshot: &Path,
        profile: Profile,
        now: Timestamp,
        zone: &TimeZone,
    ) -> Result<Vec<coderim_contracts::Provider>> {
        let validate = || {
            if !self
                .before
                .matches_saved(lock.root())
                .map_err(|_| Error::Changed)?
                || self.choices.as_ref().is_some_and(|v| !v.unchanged())
            {
                return Err(Error::Changed);
            }
            Ok(())
        };
        let handoff = legacy::handoff(&self.before, &self.next).map_err(|_| Error::Invalid)?;
        match self.candidate {
            Candidate::First(preview) => {
                preview.stage_settings(&handoff)?;
                preview.activate_with(|_| validate())?;
            }
            Candidate::Switch(review) => {
                review.commit(selection(&self.before), &handoff, validate)?;
                return finish_switch(lock, snapshot, profile, now, zone)
                    .map_err(|e| Error::SwitchCommitted(Box::new(e)));
            }
        }
        Ok(Vec::new())
    }
}
