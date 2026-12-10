use serde::Serialize;
use serde_json::{Serializer, ser::Formatter};
use std::io::{self, Write};

// Snapshot structs serialize their fields in wire-key order. User-defined map
// keys come from BTreeMap. Write from these records without building a Value tree.
pub fn document(value: &impl Serialize, pretty: bool) -> serde_json::Result<String> {
    let mut bytes = Vec::new();
    value.serialize(&mut Serializer::with_formatter(
        &mut bytes,
        FoundationFormat { pretty, depth: 0 },
    ))?;
    Ok(String::from_utf8(bytes).expect("JSON serializer emits UTF-8"))
}

struct FoundationFormat {
    pretty: bool,
    depth: usize,
}

impl FoundationFormat {
    fn open<W: Write + ?Sized>(&mut self, out: &mut W, delimiter: u8) -> io::Result<()> {
        out.write_all(&[delimiter])?;
        self.depth += 1;
        if self.pretty {
            out.write_all(b"\n")?;
        }
        Ok(())
    }

    fn indent<W: Write + ?Sized>(&self, out: &mut W) -> io::Result<()> {
        for _ in 0..self.depth {
            out.write_all(b"  ")?;
        }
        Ok(())
    }

    fn member<W: Write + ?Sized>(&self, out: &mut W, first: bool) -> io::Result<()> {
        if !first {
            out.write_all(if self.pretty { b",\n" } else { b"," })?;
        }
        if self.pretty {
            self.indent(out)?;
        }
        Ok(())
    }

    fn close<W: Write + ?Sized>(&mut self, out: &mut W, delimiter: u8) -> io::Result<()> {
        self.depth -= 1;
        if self.pretty {
            out.write_all(b"\n")?;
            self.indent(out)?;
        }
        out.write_all(&[delimiter])
    }
}

impl Formatter for FoundationFormat {
    fn begin_array<W: Write + ?Sized>(&mut self, out: &mut W) -> io::Result<()> {
        self.open(out, b'[')
    }
    fn end_array<W: Write + ?Sized>(&mut self, out: &mut W) -> io::Result<()> {
        self.close(out, b']')
    }
    fn begin_array_value<W: Write + ?Sized>(&mut self, out: &mut W, first: bool) -> io::Result<()> {
        self.member(out, first)
    }
    fn begin_object<W: Write + ?Sized>(&mut self, out: &mut W) -> io::Result<()> {
        self.open(out, b'{')
    }
    fn end_object<W: Write + ?Sized>(&mut self, out: &mut W) -> io::Result<()> {
        self.close(out, b'}')
    }
    fn begin_object_key<W: Write + ?Sized>(&mut self, out: &mut W, first: bool) -> io::Result<()> {
        self.member(out, first)
    }
    fn begin_object_value<W: Write + ?Sized>(&mut self, out: &mut W) -> io::Result<()> {
        out.write_all(if self.pretty { b" : " } else { b":" })
    }

    fn write_string_fragment<W: Write + ?Sized>(
        &mut self,
        out: &mut W,
        text: &str,
    ) -> io::Result<()> {
        let mut rest = text;
        while let Some((prefix, suffix)) = rest.split_once('/') {
            out.write_all(prefix.as_bytes())?;
            out.write_all(br"\/")?;
            rest = suffix;
        }
        out.write_all(rest.as_bytes())
    }

    fn write_f64<W: Write + ?Sized>(&mut self, out: &mut W, value: f64) -> io::Result<()> {
        let mut buffer = [0; 32];
        let digits = crate::foundation_number::encode(value, &mut buffer)
            .ok_or_else(|| io::Error::other("could not format JSON number"))?;
        out.write_all(digits)
    }
}
