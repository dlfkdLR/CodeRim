//! v1 compatibility. Only a QR holder can unwrap a retryable pairing grant.
//! The platform supplies its native HKDF and authenticated-encryption primitive.
use crate::{
    EXPIRED, Error, INTERNAL, INVALID, Platform, Result, Store, field, model, number, remove,
    require, store, string, timestamp,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const INFO: &str = "CodeRim.mobile-relay.pairing-grant.v1";

pub fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
fn random(system: &dyn Platform, n: usize) -> Result<String> {
    let bytes = Zeroizing::new(serde_json::from_value::<Vec<u8>>(
        system.invoke("random", json!(n))?,
    )?);
    if bytes.len() != n {
        return Err(INTERNAL);
    }
    Ok(URL_SAFE_NO_PAD.encode(&bytes))
}
pub fn secret(system: &dyn Platform) -> Result<String> {
    random(system, 32)
}

fn encoded(field: &Value, min: usize, max: usize) -> Result<&str> {
    let raw = field
        .as_str()
        .filter(|s| s.len() <= (max * 4).div_ceil(3))
        .ok_or(EXPIRED)?;
    let bytes = URL_SAFE_NO_PAD.decode(raw).map_err(|_| EXPIRED)?;
    if !(min..=max).contains(&bytes.len()) || URL_SAFE_NO_PAD.encode(&bytes) != raw {
        return Err(EXPIRED);
    }
    Ok(raw)
}

fn material(secret: &str, context: &Value) -> Result<Value> {
    let pair = field(context, "pairID")?;
    let owner = field(context, "owner")?;
    let session = field(context, "session")?;
    let aad = json!([1, pair, owner, session]).to_string();
    Ok(json!({"secret":secret,"salt":pair,"info":INFO,"aad":aad}))
}

pub fn seal(system: &dyn Platform, token: &str, key: &str, context: &Value) -> Result<Value> {
    if !(1..=128).contains(&token.len()) {
        return Err(EXPIRED);
    }
    let nonce = random(system, 12)?;
    let data = system.invoke("seal", json!([material(key, context)?, nonce, token]))?;
    Ok(
        json!({"version":1,"nonce":nonce,"ciphertext":encoded(&data["ciphertext"],1,128)?,
        "tag":encoded(&data["tag"],16,16)?}),
    )
}

pub fn open(system: &dyn Platform, grant: &Value, key: &str, context: &Value) -> Result<String> {
    if grant["version"] != 1 {
        return Err(EXPIRED);
    }
    let nonce = encoded(&grant["nonce"], 12, 12)?;
    let tag = encoded(&grant["tag"], 16, 16)?;
    let ciphertext = encoded(&grant["ciphertext"], 1, 128)?;
    let value = system
        .invoke(
            "open",
            json!([material(key, context)?, nonce, tag, ciphertext]),
        )
        .map_err(|_| EXPIRED)?;
    value
        .as_str()
        .filter(|s| (1..=128).contains(&s.len()))
        .map(str::to_owned)
        .ok_or(EXPIRED)
}

impl Store {
    pub fn offer(&self, body: &Value, now: f64) -> Result<Value> {
        let label = model::label(body)?;
        let id = secret(self.0.as_ref())?;
        let code = secret(self.0.as_ref())?;
        let expires = timestamp(now + 300.);
        self.run(
            "INSERT INTO pairs VALUES (?,?,?,?,?)",
            json!([
                id,
                digest(&code),
                null,
                json!({"label":label}).to_string(),
                expires
            ]),
        )?;
        Ok(json!({"id":id,"secret":code,"expiresAt":expires}))
    }

    pub fn pair(&self, body: &Value, now: f64) -> Result<Value> {
        let id = body["id"]
            .as_str()
            .filter(|v| v.len() <= 64)
            .ok_or(INVALID)?;
        let key = body["secret"]
            .as_str()
            .filter(|v| v.len() <= 64)
            .ok_or(INVALID)?;
        self.one("SELECT * FROM pairs WHERE id=?", json!([id]))?
            .filter(|r| number(&r["expires"]) > now && r["secret"] == digest(key))
            .ok_or(EXPIRED)
    }

    pub fn claim(&self, owner: &str, body: &Value, now: f64) -> Result<Value> {
        let pair = self.pair(body, now)?;
        if pair["owner"].is_string() {
            return Err(Error::new(409, "pairing_used"));
        }
        require(self.active_devices(owner, now)? < 16, "device_limit")?;
        let label = model::label(&store::parse(&pair)?["label"])?;
        let token = self.issue(owner, "desktop", now)?;
        let device = secret(self.0.as_ref())?;
        let bearer = string(&token["token"]);
        let hash = digest(bearer);
        let context = json!({"pairID":pair["id"],"owner":owner,"session":hash});
        let grant = seal(self.0.as_ref(), bearer, string(&body["secret"]), &context)?;
        self.save_device(
            owner,
            &json!({
                "id":device,"session":hash,"platform":label["platform"],"name":label["name"],
                "snapshot":null,"receivedAt":0
            }),
        )?;
        let offer = json!({"label":label,"grant":grant,"expiresAt":token["expiresAt"],"deviceID":device,"session":hash});
        self.run(
            "UPDATE pairs SET owner=?,data=? WHERE id=?",
            json!([owner, offer.to_string(), pair["id"]]),
        )?;
        Ok(json!({"deviceID":device,"platform":label["platform"],"name":label["name"]}))
    }

    pub fn poll(&self, body: &Value, now: f64) -> Result<Value> {
        let pair = self.pair(body, now)?;
        if pair["owner"].is_null() {
            return Ok(json!({"pending":true,"expiresAt":pair["expires"]}));
        }
        let mut data = store::parse(&pair).map_err(|_| EXPIRED)?;
        let context = json!({"pairID":pair["id"],"owner":pair["owner"],"session":data["session"]});
        let key = string(&body["secret"]);
        let sealed = data.get("grant").is_some();
        let token = Zeroizing::new(if sealed {
            open(self.0.as_ref(), &data["grant"], key, &context).map_err(|_| EXPIRED)?
        } else {
            field(&data, "token").map_err(|_| EXPIRED)?
        });
        if token.len() > 128
            || digest(&token) != data["session"]
            || data
                .get("token")
                .is_some_and(|legacy| legacy != token.as_str())
        {
            return Err(EXPIRED);
        }
        let session = self.session(string(&data["session"]))?.ok_or(EXPIRED)?;
        if session["owner"] != pair["owner"]
            || session["role"] != "desktop"
            || number(&session["expires"]) <= now
        {
            return Err(EXPIRED);
        }
        // Legacy unsealed rows may be upgraded only on an authenticated poll.
        // Keep the wire token and expiry so the previous relay can resume.
        if !sealed || data.get("token").is_some() {
            if !sealed {
                data["grant"] = seal(self.0.as_ref(), &token, key, &context)?;
            }
            remove(&mut data, "token");
            self.run(
                "UPDATE pairs SET data=? WHERE id=?",
                json!([data.to_string(), pair["id"]]),
            )?;
        }
        Ok(
            json!({"token":token.as_str(),"expiresAt":data["expiresAt"],"deviceID":data["deviceID"]}),
        )
    }
}
