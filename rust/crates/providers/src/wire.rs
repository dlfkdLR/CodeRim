//! JSON account responses must not contain conflicting copies of a field.
//! This visitor preserves number types and serde_json's depth limit.
use crate::Failure;
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};
use std::fmt;

struct Unique(Value);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Reader).map(Self)
    }
}

struct Reader;
impl<'de> Visitor<'de> for Reader {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value with unique object keys")
    }
    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E: de::Error>(self, b: bool) -> Result<Value, E> {
        Ok(b.into())
    }
    fn visit_i64<E: de::Error>(self, n: i64) -> Result<Value, E> {
        Ok(n.into())
    }
    fn visit_u64<E: de::Error>(self, n: u64) -> Result<Value, E> {
        Ok(n.into())
    }
    fn visit_f64<E: de::Error>(self, n: f64) -> Result<Value, E> {
        if n.is_finite() {
            Ok(n.into())
        } else {
            Err(E::custom("nonfinite number"))
        }
    }
    fn visit_str<E: de::Error>(self, s: &str) -> Result<Value, E> {
        Ok(Value::String(s.to_owned()))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut values = vec![];
        while let Some(Unique(value)) = seq.next_element()? {
            if values.len() >= 65_536 {
                return Err(de::Error::custom("oversize array"));
            }
            values.push(value);
        }
        Ok(Value::Array(values))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut obj = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if obj.len() >= 16_384 || obj.contains_key(&key) {
                return Err(de::Error::custom("ambiguous object"));
            }
            obj.insert(key, map.next_value::<Unique>()?.0);
        }
        Ok(Value::Object(obj))
    }
}

pub(super) fn parse(input: &[u8]) -> Result<Value, Failure> {
    serde_json::from_slice::<Unique>(input)
        .map(|v| v.0)
        .map_err(|_| Failure::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_duplicate_balance_keys_or_numeric_overflow() {
        assert_eq!(
            parse(br#"{"data":[{"total":1,"total":2}]}"#),
            Err(Failure::Invalid)
        );
        assert_eq!(parse(br#"{"usage":1e999}"#), Err(Failure::Invalid));
        let good = br#"{"data":[null,true,1,-2,"str",1.01]}"#;
        assert_eq!(
            parse(good).unwrap(),
            serde_json::from_slice::<Value>(good).unwrap()
        );
    }
}
