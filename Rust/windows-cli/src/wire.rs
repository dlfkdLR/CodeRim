//! An object-only decoder for the Windows writer's canonical shape. A repeated
//! member must go to System.Text.Json because an earlier invalid value can fail
//! before a later value replaces it.
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::{borrow::Cow, fmt, fmt::Write as _};

#[derive(Clone, Debug)]
pub enum J<'input> {
    Null,
    Bool(bool),
    Int(i64),
    Unsigned(u64),
    Float(f64),
    Str(Cow<'input, str>),
    Date(String),
    Array(Vec<J<'input>>),
    // Output only. Input entries still pass through the bounded object decoder.
    CostEntries(Vec<crate::cost::Entry<'input>>),
    // Unescaped input names and fixed output names need no allocation.
    Obj(Vec<(Cow<'input, str>, J<'input>)>),
}
// Only the persisted cost record permits a 10,000-element array. Carry its
// exact structural location so extension arrays retain the normal bound.
#[derive(Clone, Copy)]
pub(super) enum Location {
    Root,
    Providers,
    Provider,
    Reading,
    CostUsage,
    Entries,
    Other,
}

impl Location {
    fn field(self, name: &str) -> Self {
        match (self, name) {
            (Self::Root, "providers") => Self::Providers,
            (Self::Provider, "limits" | "cachedLimits") => Self::Reading,
            (Self::Reading, "costUsage") => Self::CostUsage,
            (Self::CostUsage, "entries") => Self::Entries,
            _ => Self::Other,
        }
    }
}

// serde_json can lend plain keys directly from its input. Escaped keys are
// decoded into the deserializer's scratch space and must be copied.
struct PropertyName;

impl<'de> DeserializeSeed<'de> for PropertyName {
    type Value = Cow<'de, str>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_str(self)
    }
}

impl<'de> Visitor<'de> for PropertyName {
    type Value = Cow<'de, str>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON property name")
    }

    fn visit_borrowed_str<E: de::Error>(self, value: &'de str) -> Result<Self::Value, E> {
        Ok(Cow::Borrowed(value))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok(Cow::Owned(value.to_owned()))
    }
}

impl<'de> Deserialize<'de> for J<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Location::Root.deserialize(d)
    }
}

impl<'de> DeserializeSeed<'de> for Location {
    type Value = J<'de>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<J<'de>, D::Error> {
        struct Any(Location);
        impl<'de> Visitor<'de> for Any {
            type Value = J<'de>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("JSON")
            }
            fn visit_unit<E: de::Error>(self) -> Result<J<'de>, E> {
                Ok(J::Null)
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<J<'de>, E> {
                Ok(J::Bool(v))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<J<'de>, E> {
                Ok(J::Int(v))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<J<'de>, E> {
                Ok(J::Unsigned(v))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<J<'de>, E> {
                Ok(J::Float(v))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<J<'de>, E> {
                Ok(J::Str(Cow::Owned(v.to_owned())))
            }
            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<J<'de>, E> {
                Ok(J::Str(Cow::Borrowed(v)))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<J<'de>, E> {
                Ok(J::Str(Cow::Owned(v)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<J<'de>, A::Error> {
                let mut v = Vec::new();
                let element = if matches!(self.0, Location::Providers) {
                    Location::Provider
                } else {
                    Location::Other
                };
                let limit = if matches!(self.0, Location::Entries) {
                    10_000
                } else {
                    512
                };
                while let Some(x) = a.next_element_seed(element)? {
                    if v.len() >= limit {
                        return Err(de::Error::custom("compatibility array"));
                    }
                    v.push(x);
                }
                Ok(J::Array(v))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<J<'de>, A::Error> {
                let mut v = Vec::new();
                while let Some(k) = a.next_key_seed(PropertyName)? {
                    if v.len() >= 32 || v.iter().any(|(key, _)| key == &k) {
                        return Err(de::Error::custom("compatibility object"));
                    }
                    let value = a.next_value_seed(self.0.field(&k))?;
                    v.push((k, value));
                }
                Ok(J::Obj(v))
            }
        }
        d.deserialize_any(Any(self))
    }
}
impl<'input> J<'input> {
    pub fn obj(&self) -> Option<&[(Cow<'input, str>, Self)]> {
        if let J::Obj(v) = self { Some(v) } else { None }
    }
    pub fn array(&self) -> Option<&[Self]> {
        if let J::Array(v) = self {
            Some(v)
        } else {
            None
        }
    }
    pub fn s(&self) -> Option<&str> {
        match self {
            J::Str(s) => Some(s),
            J::Date(s) => Some(s),
            _ => None,
        }
    }
    pub fn int(&self) -> Option<i64> {
        match self {
            J::Int(i) => Some(*i),
            J::Unsigned(i) => i64::try_from(*i).ok(),
            _ => None,
        }
    }
    pub fn float(&self) -> Option<f64> {
        match self {
            J::Float(n) => Some(*n),
            J::Unsigned(n) => Some(*n as f64),
            x => Some(x.int()? as f64),
        }
    }
    pub fn boolean(&self) -> Option<bool> {
        if let J::Bool(v) = self {
            Some(*v)
        } else {
            None
        }
    }
    pub fn get(&self, k: &str) -> Option<&Self> {
        self.obj()?
            .iter()
            .find(|(name, _)| name == k)
            .map(|(_, v)| v)
    }
    pub fn put(&mut self, k: &'static str, x: Self) -> Option<()> {
        if let J::Obj(o) = self {
            if let Some((_, v)) = o.iter_mut().find(|(name, _)| name == k) {
                *v = x;
            } else {
                o.push((Cow::Borrowed(k), x));
            }
            Some(())
        } else {
            None
        }
    }
    pub fn text(s: &str) -> Self {
        J::Str(Cow::Owned(s.to_owned()))
    }
    pub fn object(fields: impl IntoIterator<Item = (&'static str, Self)>) -> Self {
        J::Obj(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
    /// Ordinary extension fields are ignored by the typed snapshot reader.
    /// Delegate case aliases, metadata names and duplicate-object handling.
    pub fn fields(&self, primary: &[&str], other: &[&str]) -> Option<()> {
        self.obj()?
            .iter()
            .all(|(key, _)| {
                let name = key.as_ref();
                primary.contains(&name)
                    || other.contains(&name)
                    || (!name.is_empty()
                        && !name.starts_with('$')
                        && !name.chars().any(char::is_control)
                        && !primary
                            .iter()
                            .chain(other)
                            .any(|known| name.eq_ignore_ascii_case(known)))
            })
            .then_some(())
    }
    pub fn nullable(&self, key: &str) -> &Self {
        self.get(key).unwrap_or(&J::Null)
    }
    pub fn depth(&self) -> usize {
        match self {
            J::Obj(v) => 1 + v.iter().map(|(_, x)| x.depth()).max().unwrap_or(0),
            J::Array(v) => 1 + v.iter().map(J::depth).max().unwrap_or(0),
            _ => 0,
        }
    }
    pub fn pretty(&self) -> Option<String> {
        // The CLI envelope includes the command, period, timestamp and provider array.
        let mut s = String::with_capacity(256);
        self.write(&mut s, 0)?;
        Some(s)
    }
    fn write(&self, out: &mut String, depth: usize) -> Option<()> {
        match self {
            J::Null => out.push_str("null"),
            J::Bool(v) => out.push_str(if *v { "true" } else { "false" }),
            J::Int(v) => write!(out, "{v}").ok()?,
            J::Unsigned(v) => write!(out, "{v}").ok()?,
            J::Float(v) => write_double(out, *v)?,
            J::Str(s) => quoted(out, s),
            J::Date(s) => {
                out.push('"');
                out.push_str(s);
                out.push('"');
            }
            J::Array(v) => write_array(out, depth, v, J::write)?,
            J::Obj(v) => write_object(out, depth, v)?,
            J::CostEntries(rows) => write_array(out, depth, rows, |row, out, depth| {
                write_object(out, depth, &row.fields())
            })?,
        }
        Some(())
    }
}

fn indent(out: &mut String, n: usize) {
    if cfg!(windows) {
        out.push('\r');
    }
    out.push('\n');
    for _ in 0..n {
        out.push_str("  ");
    }
}

fn write_array<T>(
    out: &mut String,
    depth: usize,
    rows: &[T],
    write: impl Fn(&T, &mut String, usize) -> Option<()>,
) -> Option<()> {
    out.push('[');
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        indent(out, depth + 1);
        write(row, out, depth + 1)?;
    }
    if !rows.is_empty() {
        indent(out, depth);
    }
    out.push(']');
    Some(())
}

fn write_object(out: &mut String, depth: usize, fields: &[(impl AsRef<str>, J<'_>)]) -> Option<()> {
    out.push('{');
    for (i, (key, value)) in fields.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        indent(out, depth + 1);
        quoted(out, key.as_ref());
        out.push_str(": ");
        value.write(out, depth + 1)?;
    }
    if !fields.is_empty() {
        indent(out, depth);
    }
    out.push('}');
    Some(())
}

// System.Text.Json uses the shortest round-trip digits and switches to
// scientific notation below 1e-4 or from 1e17. The exponent includes a sign
// and at least two digits. Numeric fields remain JSON numbers in every case.
fn write_double(out: &mut String, value: f64) -> Option<()> {
    if !value.is_finite() {
        return None;
    }
    let magnitude = value.abs();
    if magnitude < 1e15 && value.fract() == 0.0 {
        return write!(out, "{value:.0}").ok();
    }
    if (0.0001..1e15).contains(&magnitude) {
        // Ordinary fractional amounts already use JSON's shortest representation.
        // Write into the caller's buffer without allocating a String for each entry.
        return write!(out, "{}", serde_json::Number::from_f64(value)?).ok();
    }
    let shortest = serde_json::to_string(&value).ok()?;

    let unsigned = shortest.strip_prefix('-').unwrap_or(&shortest);
    let (mantissa, power) = match unsigned.split_once('e') {
        Some((mantissa, power)) => (mantissa, power.parse::<i32>().ok()?),
        None => (unsigned, 0),
    };
    let decimal = mantissa.find('.').unwrap_or(mantissa.len());
    let digits = mantissa.replace('.', "");
    let significant = digits.trim_start_matches('0');
    let exponent = power + decimal as i32 - (digits.len() - significant.len()) as i32 - 1;
    let significant = significant.trim_end_matches('0');
    if value.is_sign_negative() {
        out.push('-');
    }
    if !(-4..17).contains(&exponent) {
        let (first, rest) = significant.split_at(1);
        out.push_str(first);
        if !rest.is_empty() {
            out.push('.');
            out.push_str(rest);
        }
        write!(out, "E{exponent:+03}").ok()?;
    } else {
        // Small fixed values returned above. This case covers [1e15, 1e17).
        let decimal = (exponent + 1) as usize;
        if let Some(fraction) = significant.get(decimal..) {
            out.push_str(&significant[..decimal]);
            if !fraction.is_empty() {
                out.push('.');
                out.push_str(fraction);
            }
        } else {
            out.push_str(significant);
            out.extend(std::iter::repeat_n('0', decimal - significant.len()));
        }
    }
    Some(())
}

fn quoted(out: &mut String, s: &str) {
    out.push('"');
    let mut start = 0;
    for (index, c) in s.char_indices() {
        if matches!(c, ' '..='~') && !matches!(c, '\\' | '"' | '\'' | '&' | '+' | '<' | '>' | '`') {
            continue;
        }
        out.push_str(&s[start..index]);
        start = index + c.len_utf8();
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            _ => {
                let mut pair = [0; 2];
                for unit in c.encode_utf16(&mut pair) {
                    out.push_str("\\u");
                    for shift in [12, 8, 4, 0] {
                        let nibble = usize::from((*unit >> shift) & 15);
                        out.push(char::from(b"0123456789ABCDEF"[nibble]));
                    }
                }
            }
        }
    }
    out.push_str(&s[start..]);
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::write_double;

    #[test]
    fn amounts_keep_their_digits_and_round_trip_at_format_boundaries() {
        for (value, digits) in [
            (0.0, "0"),
            (0.1, "0.1"),
            (1e-4_f64.next_down(), "9.999999999999999E-05"),
            (1e-4, "0.0001"),
            (1e-4_f64.next_up(), "0.00010000000000000002"),
            (1e15_f64.next_down(), "999999999999999.9"),
            (1e15, "1000000000000000"),
            (1e15_f64.next_up(), "1000000000000000.1"),
            (1e17_f64.next_down(), "99999999999999980"),
            (1e17, "1E+17"),
            (2_f64.powi(-25), "2.9802322387695312E-08"),
            (2_f64.powi(-958), "4.1045368012983762E-289"),
        ] {
            for signed in [value, -value] {
                let mut out = String::from("amount=");
                write_double(&mut out, signed).unwrap();
                let sign = if signed.is_sign_negative() { "-" } else { "" };
                assert_eq!(out, format!("amount={sign}{digits}"));
                assert_eq!(out[7..].parse::<f64>().unwrap().to_bits(), signed.to_bits());
            }
        }
    }
}
