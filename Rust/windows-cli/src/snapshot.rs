//! Read the snapshot header once, then validate and project one provider at a
//! time. The CLI keeps the original bytes for its compatibility reader.
use crate::wire::{InputText, J, Location};
use serde::Deserializer as _;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::{Deserializer, value::RawValue};
use std::{borrow::Cow, fmt};

pub(super) struct Snapshot<'a> {
    pub generated: Cow<'a, str>,
    providers: &'a RawValue,
    pub extended: bool,
}

pub(super) fn header(bytes: &[u8]) -> Option<Snapshot<'_>> {
    struct Header;
    impl<'de> Visitor<'de> for Header {
        type Value = Snapshot<'de>;
        fn expecting(&self, out: &mut fmt::Formatter) -> fmt::Result {
            out.write_str("the companion snapshot header")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let (mut schema, mut generated, mut providers) = (None, None, None);
            let mut extensions = Vec::new();
            while let Some(name) = map.next_key_seed(InputText)? {
                match name.as_ref() {
                    "schemaVersion" if schema.is_none() => schema = Some(map.next_value::<i64>()?),
                    "generatedAt" if generated.is_none() => {
                        generated = Some(map.next_value_seed(InputText)?)
                    }
                    "providers" if providers.is_none() => providers = Some(map.next_value()?),
                    "schemaVersion" | "generatedAt" | "providers" => {
                        return Err(de::Error::custom("duplicate snapshot field"));
                    }
                    _ => {
                        // A root object can contain at most 32 fields, including the
                        // three mandatory fields. Extension values use ordinary limits.
                        if extensions.len() >= 29 || extensions.iter().any(|(key, _)| key == &name)
                        {
                            return Err(de::Error::custom("snapshot extension fields"));
                        }
                        let value = map.next_value_seed(Location::Other)?;
                        extensions.push((name, value));
                    }
                }
            }
            if schema != Some(1) {
                return Err(de::Error::custom("snapshot version"));
            }
            let extended = !extensions.is_empty();
            if extended {
                let fields = J::Obj(extensions);
                if fields.depth() > 63
                    || fields
                        .fields(&["schemaVersion", "generatedAt", "providers"], &[])
                        .is_none()
                {
                    return Err(de::Error::custom("snapshot extension"));
                }
            }
            Ok(Snapshot {
                extended,
                generated: generated.ok_or_else(|| de::Error::missing_field("generatedAt"))?,
                providers: providers.ok_or_else(|| de::Error::missing_field("providers"))?,
            })
        }
    }
    let mut decoder = Deserializer::from_slice(bytes);
    let header = decoder.deserialize_map(Header).ok()?;
    decoder.end().ok()?;
    Some(header)
}

impl<'input> Snapshot<'input> {
    // Every letter of "entries" is in U+0060..U+007F, including when escaped.
    // Only rule out missing keys here. The decoded path and array still decide.
    pub fn may_have_entries(&self) -> bool {
        let raw = self.providers.get();
        raw.contains(r#""entries""#) || raw.contains(r"\u006") || raw.contains(r"\u007")
    }

    pub fn for_each_provider(&self, visit: impl FnMut(&J<'input>) -> Option<()>) -> Option<()> {
        struct Providers<F>(F);
        impl<'de, F: FnMut(&J<'de>) -> Option<()>> Visitor<'de> for Providers<F> {
            type Value = ();
            fn expecting(&self, out: &mut fmt::Formatter) -> fmt::Result {
                out.write_str("the companion provider array")
            }
            fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> Result<(), A::Error> {
                let mut count = 0;
                while let Some(provider) = seq.next_element_seed(Location::Provider)? {
                    count += 1;
                    // The root object and provider array add two levels.
                    if count > 70 || provider.depth() > 61 || (self.0)(&provider).is_none() {
                        return Err(de::Error::custom("unsupported provider"));
                    }
                }
                Ok(())
            }
        }
        Deserializer::from_str(self.providers.get())
            .deserialize_seq(Providers(visit))
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use crate::{options, projection};

    fn handles(json: &str) -> bool {
        let args = options::parse(&["--format".into(), "json".into()]).unwrap();
        matches!(projection::render(&args, json.as_bytes()), Some(Ok(_)))
    }

    #[test]
    fn streamed_headers_keep_the_typed_reader_boundary() {
        let header = r#""schemaVersion":1,"generatedAt":"2024-02-29T00:00:00Z""#;
        let document = |fields: &str| format!(r#"{{"provid\u0065rs":[],{header},{fields}}}"#);
        assert!(handles(&document(r#""future":{"providers":[true]}"#)));
        for field in [
            r#""SchemaVersion":33"#,
            r#""providers":[]"#,
            r#""schemaVersion":1"#,
            r#""$type":"future""#,
            r#""extra":0,"extr\u0061":1"#,
        ] {
            assert!(!handles(&document(field)), "{field}");
        }
        for providers in ["null", "{}", "[null]", "[{},true]"] {
            assert!(!handles(&format!(
                r#"{{{header},"providers":{providers}}}"#
            )));
        }
        assert!(!handles(&format!(r#"{{{header},"providers":[]}} false"#)));
    }

    #[test]
    fn extended_snapshots_keep_the_existing_file_budget() {
        let start = r#"{"schemaVersion":1,"generatedAt":"2024-02-29T00:00:00Z","providers":"#;
        let padded = |tail: &str, size: usize| {
            let mut input = format!("{start}{tail}");
            input.extend(std::iter::repeat_n(' ', size - input.len()));
            input
        };
        let limit = 2 * 1024 * 1024;
        let extended = r#"[],"future":1}"#;
        assert!(handles(&padded("[]}", limit + 1)));
        assert!(handles(&padded(extended, limit)));
        assert!(!handles(&padded(extended, limit + 1)));
        let with_history = r#"[{"id":"codex","name":"Codex","limits":{"id":"codex","state":"ready","windows":[],"costUsage":{"currency":"USD","historyDays":30,"historyLabel":"History","entries":[]}}}],"future":1}"#;
        assert!(handles(&padded(with_history, limit + 1)));
        for key in [r"\u0065ntries", r"en\u0074ries", r"entrie\u0073"] {
            let escaped = with_history.replace("entries", key);
            assert!(handles(&padded(&escaped, limit + 1)));
        }
        let decoy = with_history
            .replace("costUsage", "other")
            .replace(r#""name":"Codex""#, r#""name":"entries""#);
        assert!(!handles(&padded(&decoy, limit + 1)));
    }
}
