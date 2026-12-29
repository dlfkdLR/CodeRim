//! Private commands for the storage/HTTP host. Requests can supply only
//! path, method, address, bearer and body, never the command name.
use crate::{
    INTERNAL, INVALID, Relay, Result, array,
    budget::{Budget, Level},
    model, number, pairing, picker, require, string, timestamp, yes,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};

fn apns(args: &Value, now: f64) -> Result<Value> {
    let host = match string(&args["environment"]) {
        "sandbox" => "https://api.sandbox.push.apple.com",
        "production" => "https://api.push.apple.com",
        _ => return Err(INVALID),
    };
    let id = |k: &str| {
        args[k]
            .as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 255
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'.')
            })
            .ok_or(INVALID)
    };
    let bundle = id("bundleID")?;
    let team = id("teamID")?;
    let key = id("keyID")?;
    if args.get("token").is_none() {
        return Ok(Value::Null);
    }
    let token = string(&args["token"]);
    require(
        (64..=512).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid_destination",
    )?;
    let priority = match args["priority"].as_u64() {
        Some(5) => "5",
        Some(10) => "10",
        _ => return Err(INVALID),
    };
    let issued = now.floor() as i64;
    let encode = |v: Value| URL_SAFE_NO_PAD.encode(v.to_string());
    Ok(json!({
        "url":format!("{host}/3/device/{token}"),
        "input":format!("{}.{}",encode(json!({"alg":"ES256","kid":key})),encode(json!({"iss":team,"iat":issued}))),
        "issuedAt":issued,"refreshAfter":3000,"timeout":10000,
        "headers":{"apns-topic":format!("{bundle}.push-type.liveactivity"),
            "apns-push-type":"liveactivity","apns-priority":priority,
            "apns-expiration":issued.saturating_add(600).to_string(),"content-type":"application/json"}
    }))
}

impl Relay {
    pub fn execute(&mut self, command: &Value) -> Result<Value> {
        let args = &command["args"];
        let now = number(&command["now"]);
        if let Some(usage) = command.get("usage").filter(|u| u.is_object()) {
            self.budget.usage = serde_json::from_value(usage.clone())?;
        }
        match string(&command["op"]) {
            "init" => {
                self.budget = Budget::load(&self.store, now, &args["budgets"])?;
                self.push_configured = yes(&args["pushConfigured"]);
                Ok(Value::Null)
            }
            "limits" => Ok(
                json!({"body":model::BODY_LIMIT,"online":timestamp(model::ONLINE_WINDOW),
                "heartbeat":{"normal":Level::Normal.heartbeat(),"busy":Level::Busy.heartbeat(),"critical":Level::Critical.heartbeat()}}),
            ),
            "store" => self.store.operation(string(&args[0]), &args[1]),
            "count" => {
                self.budget.count(
                    &self.store,
                    now,
                    args["request"].as_bool().unwrap_or(true),
                    args["writes"].as_u64().unwrap_or_default(),
                )?;
                Ok(Value::Null)
            }
            "level" => Ok(json!(self.budget.level(now))),
            "enter" => {
                self.enter(args, now)?;
                Ok(Value::Null)
            }
            "dispatch" => self.dispatch(args, now),
            "poll" => self.store.poll(args, now),
            "pass" => self.pass(args.as_str(), now),
            "activity" => self.prepare_activity(string(args), now),
            "finish" => self.finish(args),
            "apns" => apns(args, now),
            "wire" => {
                model::wire(
                    string(&args["method"]),
                    string(&args["path"]),
                    yes(&args["query"]),
                    number(&args["length"]) as u64,
                )?;
                Ok(Value::Null)
            }
            "decode" => Ok(
                json!({"body":model::decode(string(&args["data"]),string(&args["mime"]))?,
                "token":string(&args["authorization"]).strip_prefix("Bearer ")}),
            ),
            "digest" => Ok(json!(pairing::digest(string(args)))),
            "secret" => Ok(json!(pairing::secret(self.store.0.as_ref())?)),
            "seal" => pairing::seal(
                self.store.0.as_ref(),
                string(&args[0]),
                string(&args[1]),
                &args[2],
            ),
            "open" => Ok(json!(pairing::open(
                self.store.0.as_ref(),
                &args[0],
                string(&args[1]),
                &args[2]
            )?)),
            "sanitize" => model::sanitize(args, now),
            "content" => Ok(model::content(
                &args[0],
                &args[1],
                number(&args[2]),
                now,
                args[3].as_f64().unwrap_or(model::ONLINE_WINDOW),
            )),
            "payload" => model::payload(&args[0], now, string(&args[1]), &args[2]),
            "desktop" => self.store.desktop(array(&args[0]), &args[1], &args[2], now),
            "navigate" => Ok(picker::navigate(
                &self.store,
                array(&args[0]),
                &args[1],
                &args[2],
                &args[3],
                now,
            )?
            .unwrap_or_default()),
            _ => Err(INTERNAL),
        }
    }

    pub fn reply(&mut self, command: &Value) -> Value {
        match self.execute(command) {
            Ok(result) => json!({"result":result,"usage":self.budget.usage}),
            Err(e) => json!({"error":{"status":e.status,"code":e.code},"usage":self.budget.usage}),
        }
    }
}
