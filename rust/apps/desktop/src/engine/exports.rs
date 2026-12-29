use super::*;

/// Keep intent, never a frozen reading. Retries observe later revocations.
#[derive(Default)]
pub(super) struct PendingWrites {
    snapshot: Option<Projection>,
    alerts: bool,
}

#[derive(Clone, Copy)]
enum Projection {
    Reconcile,
    Live,
}

impl PendingWrites {
    pub(super) fn any(&self) -> bool {
        self.snapshot.is_some() || self.alerts
    }
    pub(super) fn snapshot(&self) -> bool {
        self.snapshot.is_some()
    }
}

impl App {
    pub(super) fn restore_exports(&mut self) {
        if self.reconcile_snapshot().is_err() {
            self.pending_writes.snapshot = Some(Projection::Reconcile);
        }
    }

    /// Preferences can commit just before an interrupted CLI/widget export.
    /// Preserve unaffected cached readings without using them as live desktop
    /// or phone data. Never overwrite an unreadable file on startup.
    fn reconcile_snapshot(&mut self) -> Result<()> {
        let stored = match contract::read_snapshot(&self.paths.snapshot, self.paths.profile) {
            Ok(stored) => stored,
            Err(contract::Error::Missing) if self.pending_writes.snapshot() => {
                return self.publish();
            }
            Err(contract::Error::Missing | contract::Error::Invalid)
                if !self.pending_writes.snapshot() =>
            {
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        let mut repair = false;
        let mut retained = BTreeMap::new();
        for mut row in stored.providers.into_iter().filter(|p| p.enabled) {
            let Some(service) = self.services.get(&row.id) else {
                repair = true;
                continue;
            };
            if !self.prefs.allows_limits(&row.id) || self.prefs.monitors[&row.id].paused {
                // Preserve the device totals and their original clocks. Compare
                // all other fields, including plan and errors without windows.
                let local_usage = row.local_usage.take();
                let history = row.history.take();
                repair |= row != service.provider;
                row = Provider {
                    local_usage,
                    history,
                    ..service.provider.clone()
                };
            }
            retained.insert(row.id.clone(), row);
        }
        if repair {
            let rows = self
                .prefs
                .ordered
                .iter()
                .map(|id| {
                    retained
                        .remove(id)
                        .unwrap_or_else(|| self.services[id].provider.clone())
                })
                .collect();
            self.write_snapshot(rows, true, Projection::Reconcile)?;
        }
        self.pending_writes.snapshot = None;
        Ok(())
    }

    pub(super) fn publish(&mut self) -> Result<()> {
        self.publish_update(true)
    }

    pub(super) fn publish_update(&mut self, invalidate: bool) -> Result<()> {
        let values = self
            .prefs
            .ordered
            .iter()
            .filter_map(|id| self.services.get(id).map(|s| s.provider.clone()))
            .collect();
        self.write_snapshot(values, invalidate, Projection::Live)
    }

    fn write_snapshot(
        &mut self,
        rows: Vec<Provider>,
        invalidate: bool,
        source: Projection,
    ) -> Result<()> {
        let now = Timestamp::now();
        if let Err(error) = history::publish(&self.paths.snapshot, self.paths.profile, rows, now) {
            self.pending_writes.snapshot = Some(source);
            self.diagnose(diagnostics::Event::SnapshotUnavailable, None);
            return Err(error.into());
        }
        self.published = Some(now);
        let revision = &mut self.widget_revision;
        revision.publication = revision.publication.wrapping_add(1);
        if self.pending_writes.snapshot.take().is_some() || invalidate {
            revision.invalidation = revision.publication;
        }
        Ok(())
    }

    pub(super) fn remember(&mut self) -> Result<()> {
        let result = write_atomic(
            &self.paths.root.join("notifications.json"),
            &serde_json::to_vec(&self.alerts)?,
        );
        self.pending_writes.alerts = result.is_err();
        result.map_err(Into::into)
    }

    /// Never advertise or retry a new alert request we rolled back.
    pub(super) fn remember_or_revert(&mut self, before: Alerts) -> Result<()> {
        let pending = self.pending_writes.alerts;
        if let Err(error) = self.remember() {
            self.alerts = before;
            self.pending_writes.alerts = pending;
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn save_outputs(&mut self, invalidate: bool) -> Result<()> {
        let alerts = self.remember();
        let snapshot = self.publish_update(invalidate);
        alerts.and(snapshot)
    }

    pub(super) fn retry_writes(&mut self) -> Result<()> {
        let alerts = if self.pending_writes.alerts {
            self.remember()
        } else {
            Ok(())
        };
        let snapshot = match self.pending_writes.snapshot {
            None => Ok(()),
            Some(Projection::Live) => self.publish(),
            Some(Projection::Reconcile) => self.reconcile_snapshot(),
        };
        alerts.and(snapshot)
    }
}
