//! Dispatch runs to completion in one storage transaction. Only after
//! commit may the Worker wake waiters, send APNs, or set an alarm.
use crate::{
    Error, Relay, Result, account::Context, budget, field, model, pairing, picker, string,
};
use serde_json::{Value, json};

impl Relay {
    pub fn enter(&mut self, args: &Value, now: f64) -> Result<()> {
        self.budget.count(&self.store, now, true, 0)?;
        let bucket = if args["method"] == "GET" && args["path"] == "/health" {
            "health"
        } else {
            "ip"
        };
        self.budget
            .limit(format!("{}:{}", bucket, string(&args["ip"])), 180, 60., now)
    }

    pub fn dispatch(&mut self, args: &Value, now: f64) -> Result<Value> {
        let method = string(&args["method"]);
        let path = string(&args["path"]);
        let ip = string(&args["ip"]);
        let body = &args["body"];
        let level = self.budget.level(now);
        match (method, path) {
            ("GET", "/health") => {
                return Ok(
                    json!({"body":{"status":"ok","level":level,"push":self.push_configured}}),
                );
            }
            ("POST", "/v1/accounts") => {
                budget::durable(&self.store, &format!("account:{ip}"), 5, 3600., now)?;
                level.accept()?;
                let owner = pairing::secret(self.store.0.as_ref())?;
                self.store.save_user(&owner, &self.store.user(&owner)?)?;
                let result = self.store.issue(&owner, "mobile", now)?;
                return Ok(json!({"body":result,"schedule":self.store.next_expiry()?}));
            }
            ("POST", "/v1/pairing/start") => {
                budget::durable(&self.store, &format!("pair:{ip}"), 5, 300., now)?;
                level.accept()?;
                let result = self.store.offer(body, now)?;
                return Ok(json!({"body":result,"schedule":self.store.next_expiry()?}));
            }
            ("POST", "/v1/pairing/poll") => {
                self.budget.limit(format!("poll:{ip}"), 40, 300., now)?;
                let pair = self.store.pair(body, now)?;
                return if pair["owner"].is_null() {
                    Ok(json!({"wait":pair["id"]}))
                } else {
                    Ok(json!({"body":self.store.poll(body,now)?}))
                };
            }
            _ => {}
        }

        let desktop = matches!(
            (method, path),
            ("POST", "/v1/snapshot") | ("PUT", "/v1/device")
        );
        let role = (!desktop && path != "/v1/session").then_some("mobile");
        let session = self.store.auth(&args["token"], role, now)?;
        let owner = field(&session, "owner")?;
        let hash = field(&session, "hash")?;
        self.budget
            .limit(format!("session:{hash}"), 120, 60., now)?;
        if desktop && session["role"] != "desktop" {
            return Err(Error::new(403, "wrong_device_role"));
        }
        let changed = || json!({"body":{"ok":true},"tick":owner});
        let missing = Error::new(404, "not_found");
        match (method, path) {
            ("POST", "/v1/pairing/claim") => {
                self.budget.limit(format!("claim:{hash}"), 10, 300., now)?;
                Ok(json!({"body":self.store.claim(&owner,body,now)?,"wake":body["id"]}))
            }
            ("DELETE", "/v1/session") => {
                self.end_activities(&owner, Some(&hash))?;
                self.store.revoke(&hash)?;
                let context = if session["role"] == "desktop" {
                    Context::All
                } else {
                    Context::OpenOnly
                };
                self.settle_views(&owner, context, None, now)?;
                Ok(changed())
            }
            ("DELETE", "/v1/account") => {
                self.end_activities(&owner, None)?;
                for row in self
                    .store
                    .all("SELECT hash FROM sessions WHERE owner=?", json!([owner]))?
                {
                    self.store.revoke(&field(&row, "hash")?)?;
                }
                self.store
                    .run("DELETE FROM users WHERE id=?", json!([owner]))?;
                Ok(changed())
            }
            ("GET", "/v1/snapshot") => Ok(json!({"body":self.response(&owner,&hash,now)?})),
            ("POST", "/v1/view") => {
                let prefs = &self.store.user(&owner)?["preferences"];
                let next = picker::navigate(
                    &self.store,
                    &self.devices(&owner, now)?,
                    prefs,
                    &self.store.view(&hash)?,
                    body,
                    now,
                )?;
                let mut plan = json!({});
                if let Some(view) = next {
                    self.store.save_view(&hash, &view)?;
                    plan["tick"] = json!(owner);
                }
                plan["body"] = self.response(&owner, &hash, now)?;
                Ok(plan)
            }
            ("DELETE", p) if p.starts_with("/v1/devices/") => {
                let id = p.trim_start_matches("/v1/devices/");
                let device = self
                    .store
                    .devices(&owner, now)?
                    .into_iter()
                    .find(|d| d["id"] == id)
                    .ok_or(missing)?;
                self.store.revoke(&field(&device, "session")?)?;
                self.seen.remove(id);
                self.settle_views(&owner, Context::All, None, now)?;
                Ok(changed())
            }
            ("PUT", "/v1/preferences") => {
                let mut user = self.store.user(&owner)?;
                user["preferences"] = model::preferences(body)?;
                self.store.save_user(&owner, &user)?;
                self.settle_views(&owner, Context::All, None, now)?;
                Ok(changed())
            }
            ("PUT", "/v1/device") => self.rename(&owner, &hash, body, now),
            ("POST", "/v1/snapshot") => self.publish(&owner, &hash, body, now),
            (_, "/v1/activities" | "/v1/activities/resume" | "/v1/push-to-start") => {
                self.registration(&owner, &hash, method, path, body, now)
            }
            _ => Err(missing),
        }
    }
}
