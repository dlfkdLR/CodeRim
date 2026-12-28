//! Read the package JSON dialect without silently collapsing duplicate object keys.
use crate::Result;
use serde::{
    Deserialize,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};
use std::fmt::{self, Write};

struct Strict(Value);
struct ReadValue;

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: de::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_any(ReadValue)
    }
}

impl<'de> Visitor<'de> for ReadValue {
    type Value = Strict;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("package JSON")
    }

    fn visit_unit<E>(self) -> std::result::Result<Strict, E> {
        Ok(Strict(Value::Null))
    }
    fn visit_bool<E>(self, value: bool) -> std::result::Result<Strict, E> {
        Ok(Strict(value.into()))
    }
    fn visit_u64<E>(self, value: u64) -> std::result::Result<Strict, E> {
        Ok(Strict(value.into()))
    }
    fn visit_i64<E>(self, value: i64) -> std::result::Result<Strict, E> {
        Ok(Strict(value.into()))
    }
    fn visit_str<E>(self, value: &str) -> std::result::Result<Strict, E> {
        Ok(Strict(value.into()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut input: A) -> std::result::Result<Strict, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(item)) = input.next_element()? {
            items.push(item);
        }
        Ok(Strict(Value::Array(items)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> std::result::Result<Strict, A::Error> {
        let mut map = Map::new();
        while let Some((key, Strict(value))) = input.next_entry::<String, Strict>()? {
            if map.insert(key, value).is_some() {
                return Err(de::Error::custom("duplicate key"));
            }
        }
        Ok(Strict(Value::Object(map)))
    }
}

pub(super) fn parse(data: &[u8]) -> Result<Value> {
    serde_json::from_slice::<Strict>(data)
        .map(|v| v.0)
        .map_err(|_| "invalid package JSON or duplicate key".into())
}

// Python emits sorted keys, compact separators and ensure_ascii=True. Use UTF-16
// code units so paths outside the BMP also produce the producer's surrogate pairs.
pub(super) fn canonical(value: &Value) -> String {
    let mut ordered = value.clone();
    ordered.sort_all_objects();
    let mut result = String::new();
    for unit in ordered.to_string().encode_utf16() {
        if unit < 127 {
            result.push(unit as u8 as char);
        } else {
            write!(result, "\\u{unit:04x}").expect("write to String");
        }
    }
    result
}
