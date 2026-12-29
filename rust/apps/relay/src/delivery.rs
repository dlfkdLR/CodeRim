//! APNs deliveries use a reservation before network I/O, followed by a
//! fresh lookup when the result arrives. Never restore revoked state on
//! delayed success or remove the replacement of a refused push token.
use crate::{
    Relay, Result,
    activities::{END_AFTER, LIFETIME, RETRY, START_COOLDOWN},
    array,
    budget::day,
    field, model, number, remove, string, timestamp, yes,
};
use serde_json::{Value, json};

const IDLE_END: f64 = 120.;
const RATE_SECONDS: f64 = 15.;

fn due(when: f64) -> Value {
    json!({"due":timestamp(when)})
}
fn refused(status: u64, reason: &str) -> bool {
    status == 410
        || (status == 400 && matches!(reason, "BadDeviceToken" | "DeviceTokenNotForTopic"))
}

fn content_key(state: &Value) -> Value {
    let mut key = state.clone();
    for field in ["updatedAt", "staleAt", "dataVersion", "evaluatedAt"] {
        key[field] = json!(0);
    }
    key
}

impl Relay {
    pub fn pass(&mut self, owner: Option<&str>, now: f64) -> Result<Value> {
        if owner.is_none() {
            self.store.prune(now)?;
            self.seen.retain(|_, seen| seen.received + 1860. > now);
        }
        let rows = self.store.activities(owner)?;
        let updates = rows
            .iter()
            .map(|row| json!({"id":row["id"],"session":row["session"]}))
            .collect::<Vec<_>>();
        let mut next = f64::INFINITY;
        let mut starts = Vec::new();
        for mut starter in self.store.starters(owner)? {
            let session = field(&starter, "session")?;
            let owner = field(&starter, "owner")?;
            if self.store.session(&session)?.is_none_or(|s| {
                s["owner"] != owner || s["role"] != "mobile" || number(&s["expires"]) <= now
            }) {
                self.store.delete_starter(&session)?;
                continue;
            }
            let state = self.state(&owner, &session, &self.devices(&owner, now)?, now)?;
            if state["connection"] != "connected" {
                continue;
            }
            if yes(&starter["data"]["suppressed"]) {
                if !model::working(&state) {
                    remove(&mut starter["data"], "suppressed");
                    self.store.save_starter(&starter)?;
                }
                continue;
            }
            if string(&starter["data"]["token"]).is_empty()
                || !model::working(&state)
                || rows
                    .iter()
                    .any(|a| a["session"] == session && !yes(&a["data"]["ending"]))
            {
                continue;
            }
            let available = number(&starter["data"]["startedAt"]) + START_COOLDOWN;
            if now < available {
                next = next.min(available);
                continue;
            }
            let provider = &state["sessions"][0]["providerID"];
            let name = array(&state["providers"])
                .iter()
                .find(|p| p["id"] == *provider)
                .map(|p| string(&p["name"]))
                .unwrap_or("CodeRim");
            let alert = if number(&state["waitingCount"]) > 0.0 {
                "Needs your input"
            } else {
                "Working on your computer"
            };
            let payload = model::payload(
                &state,
                now,
                "start",
                &json!({
                    "attributes":{"connectionID":session,"displayName":"CodeRim"},
                    "alert":{"title":name,"body":alert}
                }),
            )?;
            starter["data"]["startedAt"] = timestamp(now);
            self.store.save_starter(&starter)?;
            next = next.min(now + START_COOLDOWN);
            starts.push(json!({
                "token":starter["data"]["token"],"payload":payload,"priority":10,
                "receipt":{"kind":"start","session":session,"at":timestamp(now),"reserved":starter["data"]}
            }));
        }
        Ok(json!({"updates":updates,"starts":starts,"due":timestamp(next)}))
    }

    pub fn prepare_activity(&self, id: &str, now: f64) -> Result<Value> {
        let Some(mut row) = self.store.activity(id)? else {
            return Ok(due(f64::INFINITY));
        };
        let hash = field(&row, "session")?;
        let owner = field(&row, "owner")?;
        let created = number(&row["data"]["createdAt"]);
        if now - created >= LIFETIME {
            self.store.delete_activity(id)?;
            return Ok(due(f64::INFINITY));
        }
        let state = self.state(&owner, &hash, &self.devices(&owner, now)?, now)?;
        let mut data = row["data"].clone();
        if self.store.session(&hash)?.is_none_or(|s| {
            number(&s["expires"]) <= now || s["role"] != "mobile" || s["owner"] != owner
        }) || now >= created + END_AFTER
        {
            data["ending"] = json!(true);
        }
        let manual = number(&data["manualUntil"]);
        if !yes(&data["ending"]) {
            if model::working(&state) || manual > now {
                remove(&mut data, "idleSince");
            } else if let Some(start) = data["idleSince"].as_f64() {
                if now >= start + IDLE_END {
                    data["ending"] = json!(true);
                }
            } else {
                data["idleSince"] = timestamp(now);
            }
        }
        let ending = yes(&data["ending"]);
        if ending {
            remove(&mut data, "sentKey");
        }
        let key = content_key(&state);
        let navigated = data
            .get("sentRevision")
            .is_some_and(|v| v != &state["viewRevision"]);
        let send = yes(&data["needsPush"]);
        let changed = ending
            || send
            || navigated
            || serde_json::from_str::<Value>(string(&data["sentKey"]))
                .ok()
                .as_ref()
                != Some(&key);
        let idle = if ending {
            f64::INFINITY
        } else if manual > now {
            manual
        } else if let Some(since) = data["idleSince"].as_f64() {
            since + IDLE_END
        } else if model::working(&state) {
            number(&state["staleAt"])
        } else {
            f64::INFINITY
        };
        let next = idle
            .min(model::fresh_until(&state, now))
            .min(created + END_AFTER);
        let sent = number(&data["sentAt"]);
        let queued = data["lastEnqueuedAt"].as_f64().unwrap_or(sent);
        let retry = number(&data["retryAfter"]);
        let defer = if !changed {
            Some(next)
        } else if !ending && !send && !navigated && now - sent < RATE_SECONDS {
            Some(sent + RATE_SECONDS)
        } else if queued.floor() >= now.floor() {
            Some(now + 1.)
        } else if now < retry {
            Some(retry)
        } else {
            None
        };
        if let Some(at) = defer {
            if data != row["data"] {
                row["data"] = data;
                self.store.save_activity(&row)?;
            }
            return Ok(due(at));
        }

        let alert = state["notice"].is_string() && data["noticeDay"] != day(now);
        let options = if alert {
            json!({"alert":{"title":"CodeRim","body":state["notice"]}})
        } else {
            json!({})
        };
        let payload = model::payload(&state, now, if ending { "end" } else { "update" }, &options)?;
        let priority = if alert || number(&state["waitingCount"]) > 0.0 {
            10
        } else {
            5
        };
        data["lastEnqueuedAt"] = timestamp(now);
        row["data"] = data;
        self.store.save_activity(&row)?;
        Ok(json!({
            "token":row["data"]["token"],"payload":payload,"priority":priority,
            "receipt":{"kind":"activity","id":id,"at":timestamp(now),"revision":state["viewRevision"],
                "generation":row["data"]["deliveryGeneration"],
                "key":key.to_string(),"ending":ending,"alert":alert,"due":timestamp(next)}
        }))
    }

    pub fn finish(&self, result: &Value) -> Result<Value> {
        let receipt = &result["receipt"];
        let status = result["status"].as_u64().unwrap_or_default();
        let refused = refused(status, string(&result["reason"]));
        let token = &result["token"];
        let now = number(&receipt["at"]);
        if receipt["kind"] == "start" {
            let session = field(receipt, "session")?;
            if status == 200 {
                return Ok(Value::Null);
            }
            let Some(mut row) = self.store.starter(&session)? else {
                return Ok(Value::Null);
            };
            if row["data"]["token"] != *token {
                return Ok(timestamp(
                    (now + 1.).max(number(&row["data"]["startedAt"]) + START_COOLDOWN),
                ));
            }
            if refused {
                if row["data"] == receipt["reserved"] {
                    self.store.delete_starter(&session)?;
                }
                return Ok(Value::Null);
            }
            if number(&row["data"]["startedAt"]) != now {
                return Ok(Value::Null);
            }
            row["data"]["startedAt"] = timestamp(now - START_COOLDOWN + RETRY);
            self.store.save_starter(&row)?;
            return Ok(timestamp(now + RETRY));
        }

        let id = field(receipt, "id")?;
        let Some(mut row) = self.store.activity(&id)? else {
            return Ok(Value::Null);
        };
        if row["data"]["token"] != *token || row["data"]["lastEnqueuedAt"] != receipt["at"] {
            return Ok(Value::Null);
        }
        if refused || (status == 200 && yes(&receipt["ending"])) {
            self.store.delete_activity(&id)?;
            return Ok(Value::Null);
        }
        if row["data"]["deliveryGeneration"] != receipt["generation"] {
            return Ok(timestamp(now + 1.));
        }
        if status != 200 {
            row["data"]["retryAfter"] = timestamp(now + RETRY);
            self.store.save_activity(&row)?;
            return Ok(timestamp(now + RETRY));
        }
        let data = &mut row["data"];
        data["sentAt"] = timestamp(now);
        data["sentRevision"] = receipt["revision"].clone();
        data["retryAfter"] = json!(0);
        data["needsPush"] = json!(false);
        if yes(&receipt["alert"]) {
            data["noticeDay"] = json!(day(now));
        }
        if yes(&data["ending"]) {
            remove(data, "sentKey");
        } else {
            data["sentKey"] = receipt["key"].clone();
        }
        self.store.save_activity(&row)?;
        Ok(receipt["due"].clone())
    }
}
