//! Registration and revocation keep a bounded set of pending ends and a
//! single automatic starter per phone. Push secrets never leave this layer
//! except as the destination of an explicit APNs delivery.
use crate::{Error, INVALID, Relay, Result, number, remove, string, timestamp, yes};
use serde_json::{Value, json};

pub const LIFETIME: f64 = 8. * 3600.;
pub const END_AFTER: f64 = LIFETIME - 360.;
pub const START_COOLDOWN: f64 = 300.;
pub const RETRY: f64 = 60.;
const MAX_ACTIVITIES: usize = 16;

fn push_token(body: &Value) -> Result<&str> {
    body["pushToken"]
        .as_str()
        .filter(|s| {
            (64..=512).contains(&s.len())
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
        .ok_or(INVALID)
}

impl Relay {
    fn end(&self, mut row: Value) -> Result<()> {
        row["data"]["ending"] = json!(true);
        remove(&mut row["data"], "sentKey");
        self.store.save_activity(&row)
    }

    pub fn end_activities(&self, owner: &str, session: Option<&str>) -> Result<()> {
        for row in self.store.activities(Some(owner))? {
            if session.is_none_or(|s| row["session"] == s) {
                self.end(row)?;
            }
        }
        Ok(())
    }

    fn register_activity(&self, owner: &str, hash: &str, body: &Value, now: f64) -> Result<()> {
        let part = body["activityID"]
            .as_str()
            .filter(|s| {
                (1..=128).contains(&s.len())
                    && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
            .ok_or(INVALID)?;
        let token = push_token(body)?;
        let id = format!("{hash}:{part}");
        let rows = self
            .store
            .activities(Some(owner))?
            .into_iter()
            .filter(|a| a["session"] == hash)
            .collect::<Vec<_>>();
        let existing = rows.iter().find(|a| a["id"] == id);
        if existing.is_some_and(|a| yes(&a["data"]["ending"])) {
            return Err(Error::new(409, "activity_ended"));
        }
        if existing.is_none() && rows.len() >= MAX_ACTIVITIES {
            return Err(Error::new(429, "activity_limit"));
        }
        let mut data = existing
            .map(|a| a["data"].clone())
            .unwrap_or_else(|| json!({"createdAt":timestamp(now),"sentAt":0,"sentKey":""}));
        for row in rows {
            if row["id"] != id && !yes(&row["data"]["ending"]) {
                self.end(row)?;
            }
        }
        let mut starter = self.store.starter(hash)?.unwrap_or_default();
        data["token"] = json!(token);
        data["ending"] = json!(yes(&starter["data"]["suppressed"]));
        data["needsPush"] = json!(true);
        if data["manualUntil"].is_null() && number(&starter["data"]["manualUntil"]) > now {
            data["manualUntil"] = starter["data"]["manualUntil"].clone();
        }
        self.store
            .save_activity(&json!({"id":id,"owner":owner,"session":hash,"data":data}))?;
        if !starter["data"]["manualUntil"].is_null() {
            remove(&mut starter["data"], "manualUntil");
            self.store.save_starter(&starter)?;
        }
        Ok(())
    }

    pub fn registration(
        &self,
        owner: &str,
        hash: &str,
        method: &str,
        path: &str,
        body: &Value,
        now: f64,
    ) -> Result<Value> {
        let mut plan = json!({"body":{"ok":true}});
        let starter = || -> Result<Value> {
            Ok(self
                .store
                .starter(hash)?
                .unwrap_or_else(|| json!({"owner":owner,"session":hash,"data":{}})))
        };
        match (method, path) {
            ("POST", "/v1/activities/resume") => {
                if !self.push_configured {
                    return Ok(plan);
                }
                let mut s = starter()?;
                let until = now + END_AFTER;
                remove(&mut s["data"], "suppressed");
                s["data"]["manualUntil"] = timestamp(until);
                self.store.save_starter(&s)?;
                for mut a in self.store.activities(Some(owner))? {
                    if a["session"] == hash && !yes(&a["data"]["ending"]) {
                        a["data"]["manualUntil"] =
                            timestamp(until.min(number(&a["data"]["createdAt"]) + END_AFTER));
                        remove(&mut a["data"], "idleSince");
                        self.store.save_activity(&a)?;
                    }
                }
            }
            ("POST", "/v1/activities") => {
                if !self.push_configured {
                    return Ok(plan);
                }
                self.register_activity(owner, hash, body, now)?;
                plan["tick"] = json!(owner);
            }
            ("DELETE", "/v1/activities") => {
                if self.push_configured {
                    let mut s = starter()?;
                    remove(&mut s["data"], "manualUntil");
                    s["data"]["suppressed"] = json!(true);
                    self.store.save_starter(&s)?;
                }
                for row in self.store.activities(Some(owner))? {
                    if row["session"] == hash && !yes(&row["data"]["ending"]) {
                        self.end(row)?;
                    }
                }
                plan["tick"] = json!(owner);
            }
            ("POST", "/v1/push-to-start") => {
                if !self.push_configured {
                    return Ok(plan);
                }
                let token = push_token(body)?;
                let mut s = starter()?;
                if string(&s["data"]["token"]) != token {
                    if let Some(last) = s["data"]["startedAt"].as_f64() {
                        s["data"]["startedAt"] = timestamp(last.min(now - START_COOLDOWN + RETRY));
                    }
                    s["data"]["token"] = json!(token);
                    self.store.save_starter(&s)?;
                    plan["tick"] = json!(owner);
                }
            }
            ("DELETE", "/v1/push-to-start") => self.store.delete_starter(hash)?,
            _ => return Err(Error::new(404, "not_found")),
        }
        Ok(plan)
    }
}
