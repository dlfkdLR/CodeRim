//! Reserve free-plan units before the object can be evicted. Volatile state
//! may overestimate a new instance's usage, never start below its claimed cost.
use crate::{Error, LIMIT, Result, Store, number, pairing::digest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const NOTICE: &str = "The CodeRim relay is busy today. Updates may be slower, and new connections are paused until 00:00 UTC.";

#[derive(Default, Debug, Copy, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub day: i64,
    pub requests: u64,
    pub writes: u64,
    pub reads: u64,
}

pub fn day(now: f64) -> i64 {
    (now / 86400.0).floor() as i64
}

#[derive(Default, Debug, Copy, Clone, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    #[default]
    Normal,
    Busy,
    Critical,
}

impl Level {
    pub fn heartbeat(self) -> u64 {
        match self {
            Self::Normal => 300,
            Self::Busy => 600,
            Self::Critical => 1800,
        }
    }
    pub fn accept(self) -> Result<()> {
        if self == Self::Normal {
            Ok(())
        } else {
            Err(Error::new(503, "server_busy"))
        }
    }
    pub fn notice(self) -> Option<&'static str> {
        (self != Self::Normal).then_some(NOTICE)
    }
}

#[derive(Default)]
pub struct Budget {
    pub usage: Usage,
    limits: Usage,
    claim: Usage,
    level: Level,
    cursor: (u64, u64),
    rates: BTreeMap<String, (u64, f64)>,
}

impl Budget {
    pub fn load(store: &Store, now: f64, limits: &Value) -> Result<Self> {
        let saved = store.meta("usage")?;
        let usage = if saved.is_null() {
            Usage {
                day: day(now),
                ..Usage::default()
            }
        } else {
            serde_json::from_value(saved)?
        };
        let limits = if limits.is_object() {
            serde_json::from_value(limits.clone())?
        } else {
            Usage {
                day: 0,
                requests: 100_000,
                writes: 100_000,
                reads: 5_000_000,
            }
        };
        let mut budget = Self {
            usage,
            limits,
            claim: usage,
            cursor: store.usage()?,
            ..Default::default()
        };
        budget.level = budget.level(now);
        Ok(budget)
    }
    pub fn level(&self, now: f64) -> Level {
        let u = self.usage;
        let b = self.limits;
        if u.day != day(now) {
            return Level::Normal;
        }
        let ratio = |used: u64, limit: u64| {
            if limit == 0 {
                0.0
            } else {
                used as f64 / limit as f64
            }
        };
        let amount = ratio(u.requests, b.requests)
            .max(ratio(u.writes, b.writes))
            .max(ratio(u.reads, b.reads));
        if amount >= 0.9 {
            Level::Critical
        } else if amount >= 0.7 {
            Level::Busy
        } else {
            Level::Normal
        }
    }

    pub fn count(&mut self, store: &Store, now: f64, request: bool, writes: u64) -> Result<()> {
        let cursor = store.usage()?;
        if self.usage.day != day(now) {
            self.usage = Usage {
                day: day(now),
                ..Default::default()
            };
        }
        self.usage.requests = self.usage.requests.saturating_add(u64::from(request));
        self.usage.writes = self
            .usage
            .writes
            .saturating_add(writes)
            .saturating_add(cursor.0.saturating_sub(self.cursor.0));
        self.usage.reads = self
            .usage
            .reads
            .saturating_add(cursor.1.saturating_sub(self.cursor.1));
        self.cursor = cursor;
        let level = self.level(now);
        let used = self.usage;
        if self.claim.day == used.day
            && self.level == level
            && used.requests <= self.claim.requests
            && used.writes <= self.claim.writes
            && used.reads <= self.claim.reads
        {
            return Ok(());
        }
        let claim = Usage {
            requests: used.requests.saturating_add(20),
            writes: used.writes.saturating_add(20),
            reads: used.reads.saturating_add(5000),
            ..used
        };
        store.save_meta("usage", &json!(claim))?;
        self.claim = claim;
        self.level = level;
        Ok(())
    }

    pub fn limit(&mut self, key: String, max: u64, period: f64, now: f64) -> Result<()> {
        let entry = self.rates.entry(key).or_insert((0, now + period));
        if now >= entry.1 {
            *entry = (0, now + period);
        }
        entry.0 = entry.0.saturating_add(1);
        if entry.0 > max {
            return Err(LIMIT);
        }
        if self.rates.len() > 10_000 {
            self.rates.retain(|_, (_, end)| *end > now);
            if self.rates.len() > 10_000 {
                return Err(Error::new(503, "busy"));
            }
        }
        Ok(())
    }
}

pub fn durable(store: &Store, key: &str, max: u64, period: f64, now: f64) -> Result<()> {
    let id = digest(key);
    if let Some(row) = store.one("SELECT count,until FROM limits WHERE key=?", json!([id]))?
        && now < number(&row["until"])
    {
        if row["count"].as_u64().unwrap_or(max) >= max {
            return Err(LIMIT);
        }
        store.run("UPDATE limits SET count=count+1 WHERE key=?", json!([id]))
    } else {
        store.run(
            "INSERT OR REPLACE INTO limits VALUES (?,?,?)",
            json!([id, 1, now + period]),
        )
    }
}
