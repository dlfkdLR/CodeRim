//! SQL is generated here, never from a request. The host binds positional
//! parameters and encloses each mutating transition in transactionSync.
use crate::{
    Error, INTERNAL, Platform, Result, field, number, pairing, remove, string, timestamp, yes,
};
use serde_json::{Value, json};

const LIFETIME: f64 = 365. * 86400.;
const RENEW_WITHIN: f64 = 30. * 86400.;

pub struct Store(pub(crate) Box<dyn Platform>);

pub fn parse(row: &Value) -> Result<Value> {
    let data: Value = serde_json::from_str(row["data"].as_str().ok_or(INTERNAL)?)?;
    if !data.is_object() {
        return Err(INTERNAL);
    }
    Ok(data)
}

impl Store {
    pub fn schema(&self) -> Result<()> {
        self.0.invoke("exec", json!(include_str!("schema.sql")))?;
        Ok(())
    }

    pub fn all(&self, query: &'static str, parameters: Value) -> Result<Vec<Value>> {
        let rows = self.0.invoke("all", json!([query, parameters]))?;
        if let Value::Array(rows) = rows {
            Ok(rows)
        } else {
            Err(INTERNAL)
        }
    }
    pub fn one(&self, query: &'static str, parameters: Value) -> Result<Option<Value>> {
        Ok(self.all(query, parameters)?.into_iter().next())
    }
    pub fn run(&self, query: &'static str, parameters: Value) -> Result<()> {
        self.0.invoke("run", json!([query, parameters]))?;
        Ok(())
    }
    pub fn usage(&self) -> Result<(u64, u64)> {
        let data = self.0.invoke("counters", Value::Null)?;
        Ok((
            data[0].as_u64().ok_or(INTERNAL)?,
            data[1].as_u64().ok_or(INTERNAL)?,
        ))
    }
    pub fn meta(&self, key: &str) -> Result<Value> {
        let Some(row) = self.one("SELECT value FROM meta WHERE key=?", json!([key]))? else {
            return Ok(Value::Null);
        };
        Ok(serde_json::from_str(
            row["value"].as_str().ok_or(INTERNAL)?,
        )?)
    }
    pub fn save_meta(&self, key: &str, data: &Value) -> Result<()> {
        self.run(
            "INSERT OR REPLACE INTO meta VALUES (?,?)",
            json!([key, data.to_string()]),
        )
    }
    pub fn user(&self, owner: &str) -> Result<Value> {
        match self.one("SELECT data FROM users WHERE id=?", json!([owner]))? {
            Some(row) => parse(&row),
            None => Ok(json!({"preferences":{"providerIDs":[]}})),
        }
    }
    pub fn save_user(&self, owner: &str, user: &Value) -> Result<()> {
        self.run(
            "INSERT OR REPLACE INTO users VALUES (?,?)",
            json!([owner, user.to_string()]),
        )
    }
    pub fn issue(&self, owner: &str, role: &str, now: f64) -> Result<Value> {
        if !matches!(role, "mobile" | "desktop") {
            return Err(INTERNAL);
        }
        let token = pairing::secret(self.0.as_ref())?;
        let expires = timestamp(now + LIFETIME);
        self.run(
            "INSERT INTO sessions VALUES (?,?,?,?)",
            json!([pairing::digest(&token), owner, role, expires]),
        )?;
        Ok(json!({"token":token,"expiresAt":expires}))
    }
    pub fn session(&self, hash: &str) -> Result<Option<Value>> {
        self.one("SELECT * FROM sessions WHERE hash=?", json!([hash]))
    }
    pub fn auth(&self, bearer: &Value, role: Option<&str>, now: f64) -> Result<Value> {
        let invalid = Error::new(401, "sign_in_required");
        let token = bearer.as_str().filter(|s| s.len() <= 128).ok_or(invalid)?;
        let mut session = self
            .session(&pairing::digest(token))?
            .filter(|row| number(&row["expires"]) > now)
            .ok_or(invalid)?;
        if role.is_some_and(|r| session["role"] != r) {
            return Err(Error::new(403, "wrong_device_role"));
        }
        if number(&session["expires"]) - now < RENEW_WITHIN {
            session["expires"] = timestamp(now + LIFETIME);
            self.run(
                "UPDATE sessions SET expires=? WHERE hash=?",
                json!([session["expires"], session["hash"]]),
            )?;
        }
        Ok(session)
    }
    pub fn view(&self, hash: &str) -> Result<Value> {
        match self.one("SELECT data FROM views WHERE session=?", json!([hash]))? {
            Some(row) => parse(&row),
            None => Ok(json!({})),
        }
    }
    pub fn save_view(&self, hash: &str, data: &Value) -> Result<()> {
        self.run(
            "INSERT OR REPLACE INTO views VALUES (?,?)",
            json!([hash, data.to_string()]),
        )
    }

    pub fn devices(&self, owner: &str, now: f64) -> Result<Vec<Value>> {
        let rows=self.all("SELECT d.*, s.expires FROM devices d LEFT JOIN sessions s ON d.session=s.hash WHERE d.owner=? ORDER BY d.rowid",json!([owner]))?;
        rows.into_iter()
            .map(|row| {
                let mut data = parse(&row)?;
                data["id"] = row["id"].clone();
                data["session"] = row["session"].clone();
                if number(&row["expires"]) <= now {
                    data["receivedAt"] = json!(0);
                }
                Ok(data)
            })
            .collect()
    }
    pub fn save_device(&self, owner: &str, data: &Value) -> Result<()> {
        let mut attributes = data.clone();
        let attrs = attributes.as_object_mut().ok_or(INTERNAL)?;
        let id = attrs.remove("id").ok_or(INTERNAL)?;
        let session = attrs.remove("session").ok_or(INTERNAL)?;
        self.run(
            "INSERT INTO devices VALUES (?,?,?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data",
            json!([id, owner, session, attributes.to_string()]),
        )
    }
    pub fn active_devices(&self, owner: &str, now: f64) -> Result<u64> {
        let row=self.one("SELECT COUNT(*) AS n FROM devices d JOIN sessions s ON d.session=s.hash WHERE d.owner=? AND s.expires>?",json!([owner,now]))?.ok_or(INTERNAL)?;
        row["n"].as_u64().ok_or(INTERNAL)
    }
    pub fn sequence(&self, owner: &str) -> Result<u64> {
        let rows = self.all("SELECT data FROM devices WHERE owner=?", json!([owner]))?;
        let mut latest = self.user(owner)?["dataFloor"].as_u64().unwrap_or_default();
        for row in rows {
            latest = latest.max(parse(&row)?["seq"].as_u64().unwrap_or_default());
        }
        Ok(latest)
    }

    fn unpack(mut row: Value) -> Result<Value> {
        row["data"] = parse(&row)?;
        Ok(row)
    }
    pub fn activities(&self, owner: Option<&str>) -> Result<Vec<Value>> {
        let rows = match owner {
            Some(id) => self.all("SELECT * FROM activities WHERE owner=?", json!([id]))?,
            None => self.all("SELECT * FROM activities", json!([]))?,
        };
        rows.into_iter().map(Self::unpack).collect()
    }
    pub fn activity(&self, id: &str) -> Result<Option<Value>> {
        self.one("SELECT * FROM activities WHERE id=?", json!([id]))?
            .map(Self::unpack)
            .transpose()
    }
    pub fn save_activity(&self, a: &Value) -> Result<()> {
        self.run("INSERT INTO activities VALUES (?,?,?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data",
            json!([a["id"],a["owner"],a["session"],a["data"].to_string()]))
    }
    pub fn delete_activity(&self, id: &str) -> Result<()> {
        self.run("DELETE FROM activities WHERE id=?", json!([id]))
    }
    pub fn starters(&self, owner: Option<&str>) -> Result<Vec<Value>> {
        let rows = match owner {
            Some(id) => self.all("SELECT * FROM starters WHERE owner=?", json!([id]))?,
            None => self.all("SELECT * FROM starters", json!([]))?,
        };
        rows.into_iter().map(Self::unpack).collect()
    }
    pub fn starter(&self, session: &str) -> Result<Option<Value>> {
        self.one("SELECT * FROM starters WHERE session=?", json!([session]))?
            .map(Self::unpack)
            .transpose()
    }
    pub fn save_starter(&self, s: &Value) -> Result<()> {
        self.run("INSERT INTO starters VALUES (?,?,?) ON CONFLICT(session) DO UPDATE SET data=excluded.data",
            json!([s["session"],s["owner"],s["data"].to_string()]))
    }
    pub fn delete_starter(&self, session: &str) -> Result<()> {
        self.run("DELETE FROM starters WHERE session=?", json!([session]))
    }
    pub fn finish_pair(&self, owner: &str, session: &str) -> Result<()> {
        for row in self.all("SELECT id, data FROM pairs WHERE owner=?", json!([owner]))? {
            if parse(&row)?["session"] == session {
                self.run("DELETE FROM pairs WHERE id=?", json!([row["id"]]))?;
            }
        }
        Ok(())
    }

    /// Remove cached lock-screen content in the same transaction as a
    /// desktop removal or title-sharing opt-out. A delivery already in
    /// flight has an older generation and cannot put that copy back.
    pub fn invalidate_activity_content(&self, owner: &str, device: &str) -> Result<()> {
        for mut row in self.activities(Some(owner))? {
            let data = &mut row["data"];
            if yes(&data["ending"]) {
                continue;
            }
            let pending = number(&data["lastEnqueuedAt"]) > number(&data["sentAt"]);
            let shown = serde_json::from_str::<Value>(string(&data["sentKey"]))
                .ok()
                .is_some_and(|state| state["focus"]["deviceID"] == device);
            if !pending && !shown {
                continue;
            }
            remove(data, "sentKey");
            data["deliveryGeneration"] = json!(
                data["deliveryGeneration"]
                    .as_u64()
                    .unwrap_or_default()
                    .checked_add(1)
                    .ok_or(INTERNAL)?
            );
            data["needsPush"] = json!(true);
            self.save_activity(&row)?;
        }
        Ok(())
    }

    /// Keep the account sequence monotone after the most recent desktop leaves.
    pub fn revoke(&self, hash: &str) -> Result<()> {
        if let Some(device) = self.one(
            "SELECT id, owner, data FROM devices WHERE session=?",
            json!([hash]),
        )? {
            let owner = field(&device, "owner")?;
            let data = parse(&device)?;
            let seq = number(&data["seq"]);
            if !data["snapshot"].is_null() {
                self.invalidate_activity_content(&owner, &field(&device, "id")?)?;
            }
            if seq > 0.0 {
                let mut user = self.user(&owner)?;
                if seq > number(&user["dataFloor"]) {
                    user["dataFloor"] = data["seq"].clone();
                    self.save_user(&owner, &user)?;
                }
            }
            // Renaming sets a sequence before the first publication. Only
            // receivedAt records whether the provisional row was consumed.
            if number(&data["receivedAt"]) == 0. {
                self.finish_pair(&owner, hash)?;
            }
        }
        self.run("DELETE FROM sessions WHERE hash=?", json!([hash]))?;
        self.run("DELETE FROM devices WHERE session=?", json!([hash]))?;
        self.run("DELETE FROM views WHERE session=?", json!([hash]))?;
        self.delete_starter(hash)
    }

    /// An idle pass must not issue writes. Expired, never-used pairing
    /// approvals take their pending desktop and its provisional session too.
    pub fn prune(&self, now: f64) -> Result<()> {
        if self
            .one("SELECT 1 FROM pairs WHERE expires<=? LIMIT 1", json!([now]))?
            .is_some()
        {
            for row in self.all(
                "SELECT data FROM pairs WHERE expires<=? AND owner IS NOT NULL",
                json!([now]),
            )? {
                let pair = parse(&row)?;
                if let Some(session) = pair["session"].as_str()
                    && let Some(device) =
                        self.one("SELECT data FROM devices WHERE session=?", json!([session]))?
                    && number(&parse(&device)?["receivedAt"]) == 0.0
                {
                    self.revoke(session)?;
                }
            }
            self.run("DELETE FROM pairs WHERE expires<=?", json!([now]))?;
        }
        if self
            .one("SELECT 1 FROM limits WHERE until<=? LIMIT 1", json!([now]))?
            .is_some()
        {
            self.run("DELETE FROM limits WHERE until<=?", json!([now]))?;
        }
        for row in self.all("SELECT hash FROM sessions WHERE expires<=?", json!([now]))? {
            self.revoke(string(&row["hash"]))?;
        }
        for row in self.all("SELECT d.session FROM devices d LEFT JOIN sessions s ON d.session=s.hash WHERE s.hash IS NULL",json!([]))?{
            self.revoke(string(&row["session"]))?;
        }
        Ok(())
    }

    pub fn next_expiry(&self) -> Result<Option<f64>> {
        let row=self.one("SELECT MIN(expires) AS expires FROM (SELECT expires FROM pairs UNION ALL SELECT expires FROM sessions)",json!([]))?.ok_or(INTERNAL)?;
        Ok(row["expires"].as_f64())
    }

    /// Non-HTTP surface used by the host and the shared SQLite fixture runner.
    pub fn operation(&self, method: &str, args: &Value) -> Result<Value> {
        let id = string(&args[0]);
        let value = match method {
            "schema" => {
                self.schema()?;
                Value::Null
            }
            "meta" => self.meta(id)?,
            "saveMeta" => {
                self.save_meta(id, &args[1])?;
                Value::Null
            }
            "user" => self.user(id)?,
            "saveUser" => {
                self.save_user(id, &args[1])?;
                Value::Null
            }
            "issue" => self.issue(id, string(&args[1]), number(&args[2]))?,
            "auth" => self.auth(&args[0], args[1].as_str(), number(&args[2]))?,
            "devices" => json!(self.devices(id, number(&args[1]))?),
            "saveDevice" => {
                self.save_device(id, &args[1])?;
                Value::Null
            }
            "view" => self.view(id)?,
            "saveView" => {
                self.save_view(id, &args[1])?;
                Value::Null
            }
            "activities" => json!(self.activities(args[0].as_str())?),
            "activity" => json!(self.activity(id)?),
            "saveActivity" => {
                self.save_activity(&args[0])?;
                Value::Null
            }
            "deleteActivity" => {
                self.delete_activity(id)?;
                Value::Null
            }
            "starters" => json!(self.starters(args[0].as_str())?),
            "starter" => json!(self.starter(id)?),
            "saveStarter" => {
                self.save_starter(&args[0])?;
                Value::Null
            }
            "revoke" => {
                self.revoke(id)?;
                Value::Null
            }
            "prune" => {
                self.prune(number(&args[0]))?;
                Value::Null
            }
            "nextExpiry" => json!(self.next_expiry()?),
            "activeDeviceCount" => json!(self.active_devices(id, number(&args[1]))?),
            _ => return Err(INTERNAL),
        };
        Ok(value)
    }
}
