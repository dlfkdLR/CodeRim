//! Per-account state and optimistic per-phone navigation. Versions for
//! content and navigation are independent, even across desktop removal.
use crate::{
    Error, INTERNAL, Relay, Result, array, field, model, number, picker, remove, string, timestamp,
    yes,
};
use serde_json::{Value, json};

pub enum Context<'a> {
    All,
    Device(&'a str),
    OpenOnly,
}

impl Relay {
    pub fn devices(&self, owner: &str, now: f64) -> Result<Vec<Value>> {
        let mut devices = self.store.devices(owner, now)?;
        for d in &mut devices {
            let stored = number(&d["receivedAt"]);
            if stored > 0.0
                && let Some(&seen) = self.seen.get(string(&d["id"]))
            {
                d["receivedAt"] = timestamp(stored.max(seen.received));
            }
        }
        Ok(devices)
    }
    pub fn with_notice(&self, mut data: Value, now: f64) -> Value {
        if let Some(notice) = self.budget.level(now).notice() {
            data["notice"] = json!(notice);
        }
        data
    }

    pub fn state(&self, owner: &str, hash: &str, devices: &[Value], now: f64) -> Result<Value> {
        let prefs = &self.store.user(owner)?["preferences"];
        let mut state = self
            .store
            .desktop(devices, prefs, &self.store.view(hash)?, now)?;
        state["dataVersion"] = json!(self.store.sequence(owner)?);
        state["evaluatedAt"] = timestamp(now);
        Ok(self.with_notice(state, now))
    }
    pub fn response(&self, owner: &str, hash: &str, now: f64) -> Result<Value> {
        let prefs = &self.store.user(owner)?["preferences"];
        let devices = self.devices(owner, now)?;
        let state = self.state(owner, hash, &devices, now)?;
        let selected = devices
            .iter()
            .find(|d| d["id"] == state["focus"]["deviceID"])
            .unwrap_or(&Value::Null);
        let display = picker::eligible(selected, prefs)
            .into_iter()
            .map(picker::label)
            .collect::<Vec<_>>();
        let mut providers = Vec::<&Value>::new();
        let mut computers = Vec::new();
        for d in &devices {
            for p in array(&d["snapshot"]["providers"]) {
                if let Some(existing) = providers.iter_mut().find(|entry| entry["id"] == p["id"]) {
                    *existing = p;
                } else {
                    providers.push(p);
                }
            }
            computers.push(json!({
                "id":d["id"], "name":d["name"], "platform":d["platform"],
                "online":model::connected(d,now),"lastSeen":d["receivedAt"]
            }));
        }
        let available = self
            .store
            .order(&providers, false)?
            .into_iter()
            .map(picker::label)
            .collect::<Vec<_>>();
        Ok(self.with_notice(json!({
            "state":state, "preferences":prefs,"displayProviders":display,
            "pushConfigured":self.push_configured, "availableProviders":available,"devices":computers
        }),now))
    }

    pub fn settle_views(
        &self,
        owner: &str,
        change: Context<'_>,
        device: Option<&str>,
        now: f64,
    ) -> Result<()> {
        let views = match change {
            Context::OpenOnly => self.store.all(
                "SELECT v.session FROM views v JOIN sessions s ON s.hash=v.session WHERE s.owner=?",
                json!([owner]),
            )?,
            _ => self.store.all(
                "SELECT hash AS session FROM sessions WHERE owner=? AND role='mobile'",
                json!([owner]),
            )?,
        };
        if views.is_empty() {
            return Ok(());
        }
        let devices = self.devices(owner, now)?;
        let prefs = &self.store.user(owner)?["preferences"];
        for row in views {
            let hash = field(&row, "session")?;
            let mut view = self.store.view(&hash)?;
            let state = self.store.desktop(&devices, prefs, &view, now)?;
            let changed = match change {
                Context::All => true,
                Context::Device(id) => state["focus"]["deviceID"] == id,
                Context::OpenOnly => false,
            };
            let picker_changed = yes(&view["pickerOpen"])
                && (device.is_some_and(|id| view["deviceID"] == id)
                    || !yes(&state["providerPicker"]["isOpen"]));
            if changed || picker_changed {
                view["pickerOpen"] = json!(false);
                remove(&mut view, "pickerPage");
                remove(&mut view, "pickerPath");
                view["revision"] = json!(
                    view["revision"]
                        .as_u64()
                        .unwrap_or_default()
                        .checked_add(1)
                        .ok_or(INTERNAL)?
                );
                self.store.save_view(&hash, &view)?;
            }
        }
        Ok(())
    }
    fn paired_device(&self, owner: &str, hash: &str, now: f64) -> Result<Value> {
        self.store
            .devices(owner, now)?
            .into_iter()
            .find(|d| d["session"] == hash)
            .ok_or(Error::new(401, "pairing_required"))
    }

    pub fn rename(&self, owner: &str, hash: &str, body: &Value, now: f64) -> Result<Value> {
        crate::require(!string(&body["name"]).trim().is_empty(), "invalid_request")?;
        let mut device = self.paired_device(owner, hash, now)?;
        let name =
            model::label(&json!({"platform":device["platform"],"name":body["name"]}))?["name"]
                .clone();
        if device["name"] == name {
            return Ok(json!({"body":{"ok":true}}));
        }
        device["name"] = name;
        device["seq"] = json!(self.store.sequence(owner)?.checked_add(1).ok_or(INTERNAL)?);
        self.store.save_device(owner, &device)?;
        self.settle_views(owner, Context::Device(string(&device["id"])), None, now)?;
        Ok(json!({"body":{"ok":true},"tick":owner}))
    }

    pub fn publish(&mut self, owner: &str, hash: &str, body: &Value, now: f64) -> Result<Value> {
        let mut device = self.paired_device(owner, hash, now)?;
        let next = model::sanitize(body, now)?;
        let id = field(&device, "id")?;
        let received = number(&device["receivedAt"]);
        if received == 0.0 {
            self.store.finish_pair(owner, hash)?;
        }
        let interval = self.budget.level(now).heartbeat();
        let window = model::ONLINE_WINDOW.max(interval as f64 + 60.0);
        let current = model::online_window(&device);
        let memory = self.seen.get(&id).copied().unwrap_or_default();
        let last = memory.received.max(received);
        let mut plan = json!({"body":self.with_notice(json!({"ok":true,"interval":interval}),now)});
        let previous = &device["snapshot"];
        let generated = number(&next["generatedAt"]);
        let newest = number(&previous["generatedAt"])
            .max(number(&device["lastGeneratedAt"]))
            .max(memory.generated);
        // v1 timestamps can tie. A delayed older snapshot may not restore
        // removed services, titles or local totals, or extend the online lease.
        if received > 0. && generated < newest {
            plan["body"]["superseded"] = json!(true);
            return Ok(plan);
        }
        if received == 0.
            || previous["providers"] != next["providers"]
            || previous["sessions"] != next["sessions"]
        {
            let catalog_changed = !array(&previous["providers"])
                .iter()
                .map(catalog_entry)
                .eq(array(&next["providers"]).iter().map(catalog_entry));
            let had_catalog = !array(&previous["providers"]).is_empty();
            // A Live Activity cache and late APNs receipts can retain the
            // focused device's previous details even if another title remains.
            let removed_provider = catalog_changed
                && array(&previous["providers"]).iter().any(|old| {
                    !array(&next["providers"])
                        .iter()
                        .any(|new| catalog_entry(new) == catalog_entry(old))
                });
            let removed_title = array(&previous["sessions"]).iter().any(|old| {
                !string(&old["title"]).is_empty()
                    && !array(&next["sessions"]).iter().any(|new| {
                        old["providerID"] == new["providerID"] && old["title"] == new["title"]
                    })
            });
            if removed_provider || removed_title {
                self.store.invalidate_activity_content(owner, &id)?;
            }
            device["seq"] = json!(self.store.sequence(owner)?.checked_add(1).ok_or(INTERNAL)?);
            device["snapshot"] = next;
            device["lastGeneratedAt"] = timestamp(generated);
            device["receivedAt"] = timestamp(now);
            device["onlineWindow"] = timestamp(window);
            self.store.save_device(owner, &device)?;
            if catalog_changed
                || picker::eligible(&device, &self.store.user(owner)?["preferences"]).len() < 2
            {
                let change = if catalog_changed && had_catalog {
                    Context::Device(&id)
                } else {
                    Context::OpenOnly
                };
                self.settle_views(owner, change, Some(&id), now)?;
            }
            plan["tick"] = json!(owner);
        } else {
            // Legacy v1 peers expect zero stored writes for a heartbeat.
            // New senders request a lease checkpoint at the advertised
            // cadence, without incrementing dataVersion or delivering a push.
            let checkpoint =
                yes(&body["durablePresence"]) && now - received >= (interval as f64 - 1.).max(1.);
            if window != current || checkpoint {
                device["lastGeneratedAt"] = timestamp(generated);
                device["onlineWindow"] = timestamp(window);
                device["receivedAt"] = timestamp(now);
                self.store.save_device(owner, &device)?;
            }
            if now >= last + current {
                plan["tick"] = json!(owner);
            }
        }
        self.seen.insert(
            id,
            crate::Presence {
                received: now,
                generated,
            },
        );
        Ok(plan)
    }
}

fn catalog_entry(provider: &Value) -> (&str, &str) {
    (string(&provider["id"]), string(&provider["name"]))
}
