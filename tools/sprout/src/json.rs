//! JSON for the web page: any value out, and one flat object of texts in.
use std::fmt::{self, Display, Write};

use crate::secret::Secret;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(u64),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(&'static str, Json)>),
}

macro_rules! from {
    ($($type:ty, $value:ident => $json:expr;)*) => {
        $(impl From<$type> for Json {
            fn from($value: $type) -> Self {
                $json
            }
        })*
    };
}
from! {
    bool, b => Json::Bool(b);
    u32, n => Json::Number(n.into());
    usize, n => Json::Number(n as u64);
    &str, t => Json::Text(t.to_owned());
    String, t => Json::Text(t);
}

impl<T: Into<Json>> From<Vec<T>> for Json {
    fn from(list: Vec<T>) -> Self {
        Self::List(list.into_iter().map(Into::into).collect())
    }
}

impl<T: Into<Json>> From<Option<T>> for Json {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Null, Into::into)
    }
}

impl Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => f.write_str("null"),
            Self::Bool(b) => b.fmt(f),
            Self::Number(n) => n.fmt(f),
            Self::Text(t) => quote(t, f),
            Self::List(list) => {
                f.write_char('[')?;
                for (i, value) in list.iter().enumerate() {
                    f.write_str(if i > 0 { "," } else { "" })?;
                    value.fmt(f)?;
                }
                f.write_char(']')
            }
            Self::Object(members) => {
                f.write_char('{')?;
                for (i, (name, value)) in members.iter().enumerate() {
                    f.write_str(if i > 0 { "," } else { "" })?;
                    quote(name, f)?;
                    f.write_char(':')?;
                    value.fmt(f)?;
                }
                f.write_char('}')
            }
        }
    }
}

fn quote(text: &str, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_char('"')?;
    for c in text.chars() {
        match c {
            '"' | '\\' => write!(f, "\\{c}")?,
            c if c.is_control() => write!(f, "\\u{:04x}", u32::from(c))?,
            c => f.write_char(c)?,
        }
    }
    f.write_char('"')
}

/// The members of an object. Each can be a passphrase, so all of them are wiped.
#[derive(Debug)]
pub struct Fields(Vec<(String, Secret)>);

impl Fields {
    /// `None` unless `text` is one object whose members are all texts with their own
    /// names.
    pub fn parse(text: &[u8]) -> Option<Self> {
        let mut rest = space(text).strip_prefix(b"{")?;
        let mut all: Vec<(String, Secret)> = Vec::new();
        loop {
            rest = space(rest);
            if let Some(end) = rest.strip_prefix(b"}").filter(|_| all.is_empty()) {
                return space(end).is_empty().then_some(Self(all));
            }
            let (name, after) = string(rest)?;
            let name = String::from_utf8(name.bytes().to_vec()).ok()?;
            let (value, after) = string(space(space(after).strip_prefix(b":")?))?;
            if all.iter().any(|(n, _)| *n == name) {
                return None;
            }
            all.push((name, value));
            rest = space(after);
            match rest.split_first()? {
                (b',', after) if space(after).starts_with(b"\"") => rest = after,
                (b'}', after) => return space(after).is_empty().then_some(Self(all)),
                _ => return None,
            }
        }
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        std::str::from_utf8(self.secret(name)?.bytes()).ok()
    }

    pub fn secret(&self, name: &str) -> Option<&Secret> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, s)| s)
    }
}

fn space(text: &[u8]) -> &[u8] {
    let blank = |b: &u8| b" \t\r\n".contains(b);
    &text[text.iter().take_while(|b| blank(b)).count()..]
}

/// The string at the start of `text`, which is UTF-8, and what follows it.
fn string(text: &[u8]) -> Option<(Secret, &[u8])> {
    let text = text.strip_prefix(b"\"")?;
    let mut end = 0;
    while *text.get(end)? != b'"' {
        end += if text[end] == b'\\' { 2 } else { 1 };
    }
    let (mut inside, after) = (&text[..end], &text[end + 1..]);
    // An escape is never shorter than what it stands for.
    let mut out = Secret::with_capacity(end);
    while let Some((&b, rest)) = inside.split_first() {
        inside = rest;
        if b < b' ' {
            return None;
        }
        if b != b'\\' {
            out.extend(&[b]);
            continue;
        }
        let (&kind, rest) = inside.split_first()?;
        inside = rest;
        let plain = match kind {
            b'"' | b'\\' | b'/' => kind,
            b'b' => 8,
            b'f' => 12,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'u' => {
                let (first, rest) = unit(inside)?;
                inside = rest;
                let mut units = vec![first];
                if (0xd800..0xdc00).contains(&first) {
                    let (second, rest) = unit(rest.strip_prefix(b"\\u")?)?;
                    inside = rest;
                    units.push(second);
                }
                let c = char::decode_utf16(units).next()?.ok()?;
                out.extend(c.encode_utf8(&mut [0; 4]).as_bytes());
                continue;
            }
            _ => return None,
        };
        out.extend(&[plain]);
    }
    std::str::from_utf8(out.bytes()).ok()?;
    Some((out, after))
}

/// The four digits of a `\\u` escape.
fn unit(text: &[u8]) -> Option<(u16, &[u8])> {
    let (digits, rest) = text.split_at_checked(4)?;
    let number = digits
        .iter()
        .try_fold(0, |n, d| Some(n << 4 | char::from(*d).to_digit(16)?))?;
    Some((number as u16, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_written() {
        let json = Json::Object(vec![
            ("text", "a \"b\" \\ \u{7} <\u{2028}".into()),
            ("list", vec![1u32, 2].into()),
            ("none", None::<bool>.into()),
            ("yes", true.into()),
        ]);
        assert_eq!(
            json.to_string(),
            "{\"text\":\"a \\\"b\\\" \\\\ \\u0007 <\u{2028}\",\"list\":[1,2],\"none\":null,\"yes\":true}"
        );
    }

    #[test]
    fn a_flat_object_is_read() {
        let text = br#" { "a" : "x\"\\\/\n\u00e5\ud83d\ude00\u0041" , "b":"" } "#;
        let fields = Fields::parse(text).unwrap();
        assert_eq!(fields.text("a"), Some("x\"\\/\nå😀A"));
        assert_eq!((fields.text("b"), fields.text("c")), (Some(""), None));
        assert!(Fields::parse(b"{}").is_some());
        assert!(!format!("{fields:?}").contains('å'));
    }

    #[test]
    fn everything_else_is_refused() {
        for bad in [
            "",
            "{",
            "[]",
            "\"a\"",
            "{\"a\":1}",
            "{\"a\":{}}",
            "{\"a\":\"b\"",
            "{\"a\":\"b\",}",
            "{\"a\":\"b\"} x",
            "{\"a\":\"b\" \"c\":\"d\"}",
            "{\"a\":\"b\",\"a\":\"c\"}",
            "{\"a\":\"\\x\"}",
            "{\"a\":\"\\u12\"}",
            "{\"a\":\"\\u+123\"}",
            "{\"a\":\"\\ud83d\"}",
            "{\"a\":\"\\ud83d\\u0041\"}",
            "{\"a\":\"\\udc00\"}",
            "{\"a\":\"\n\"}",
            "{\"a\":\"\\",
            "{a:\"b\"}",
        ] {
            assert!(Fields::parse(bad.as_bytes()).is_none(), "{bad}");
        }
        assert!(Fields::parse(b"{\"a\":\"\xff\"}").is_none());
    }
}
