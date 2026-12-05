//! Read the canonical header once, then validate and project one provider at a
//! time. The CLI keeps the original bytes for its compatibility reader.
use crate::wire::{J, Location};
use serde::Deserializer as _;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::{Deserializer, value::RawValue};
use std::fmt;

pub(super) struct Snapshot<'a> {
    pub generated: String,
    providers: &'a RawValue,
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
            while let Some(name) = map.next_key::<String>()? {
                match name.as_str() {
                    "schemaVersion" if schema.is_none() => schema = Some(map.next_value::<i64>()?),
                    "generatedAt" if generated.is_none() => generated = Some(map.next_value()?),
                    "providers" if providers.is_none() => providers = Some(map.next_value()?),
                    _ => return Err(de::Error::custom("extended snapshot header")),
                }
            }
            if schema != Some(1) {
                return Err(de::Error::custom("snapshot version"));
            }
            Ok(Snapshot {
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
