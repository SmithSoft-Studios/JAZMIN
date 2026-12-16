//! JSON texts (RFC 8259), as files hold them: metadata, settings and directories, which may not repeat a name in one
//! object (spec 2), and the values of `json` columns, which may.
//!
//! A small parser of our own, so that the library depends on nothing for it and can refuse repeated names, which
//! general parsers accept.

use std::fmt;

/// A JSON value. A number keeps the text it was written with, so that no digit is lost.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// The number's text, as in the file: `1`, `-0.5`, `1e9`.
    Number(String),
    String(String),
    Array(Vec<Json>),
    /// The members in the order of the text. A name can be repeated in the value of a `json` column.
    Object(Vec<(String, Json)>),
}

/// Values nested deeper than this are refused, so that damaged text cannot exhaust the stack.
const MAX_DEPTH: usize = 1000;

impl Json {
    /// Parses JSON text. Anything but one valid value is an error.
    pub fn parse(text: &str) -> Option<Json> {
        Parser {
            text: text.as_bytes(),
            pos: 0,
            unique: false,
        }
        .document()
    }

    /// Parses JSON text in which no object may repeat a name, at any depth (spec 2).
    pub fn parse_unique(text: &str) -> Option<Json> {
        Parser {
            text: text.as_bytes(),
            pos: 0,
            unique: true,
        }
        .document()
    }

    /// A member of an object, by name (the last one, where a name is repeated).
    pub fn get(&self, name: &str) -> Option<&Json> {
        match self {
            Json::Object(members) => members.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, Json)]> {
        match self {
            Json::Object(members) => Some(members),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// A number as a binary64 value.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Number(n) => n.parse().ok(),
            _ => None,
        }
    }

    /// A number that is a whole number of at most 2^53 - 1, zero or more: a count, an offset or a size.
    pub(crate) fn as_count(&self) -> Option<u64> {
        let v = self.as_f64()?;
        ((0.0..=9_007_199_254_740_991.0).contains(&v) && v.fract() == 0.0).then_some(v as u64)
    }
}

/// Writes the value as JSON text, without spaces.
impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Json::Null => f.write_str("null"),
            Json::Bool(b) => write!(f, "{b}"),
            Json::Number(n) => f.write_str(n),
            Json::String(s) => write_string(f, s),
            Json::Array(items) => {
                f.write_str("[")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    write!(f, "{item}")?;
                }
                f.write_str("]")
            }
            Json::Object(members) => {
                f.write_str("{")?;
                for (i, (name, value)) in members.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    write_string(f, name)?;
                    write!(f, ":{value}")?;
                }
                f.write_str("}")
            }
        }
    }
}

fn write_string(f: &mut fmt::Formatter<'_>, s: &str) -> fmt::Result {
    f.write_str("\"")?;
    for c in s.chars() {
        match c {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            '\r' => f.write_str("\\r")?,
            '\t' => f.write_str("\\t")?,
            c if (c as u32) < 0x20 => write!(f, "\\u{:04x}", c as u32)?,
            c => write!(f, "{c}")?,
        }
    }
    f.write_str("\"")
}

/// Whether no two members of an object have the same name. A few names are compared with each other; more are
/// sorted first, since comparing each with every other costs the square of their number: a key slot names every
/// partition its key was granted.
fn distinct(members: &[(String, Json)]) -> bool {
    if members.len() <= 8 {
        return members
            .iter()
            .enumerate()
            .all(|(i, (name, _))| members[..i].iter().all(|(other, _)| other != name));
    }
    let mut names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
    names.sort_unstable();
    names.windows(2).all(|pair| pair[0] != pair[1])
}

struct Parser<'a> {
    text: &'a [u8],
    pos: usize,
    unique: bool,
}

impl Parser<'_> {
    fn document(mut self) -> Option<Json> {
        let value = self.value(0)?;
        self.space();
        (self.pos == self.text.len()).then_some(value)
    }

    fn peek(&self) -> Option<u8> {
        self.text.get(self.pos).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn literal(&mut self, word: &[u8], value: Json) -> Option<Json> {
        if self.text[self.pos..].starts_with(word) {
            self.pos += word.len();
            Some(value)
        } else {
            None
        }
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.space();
        match self.peek()? {
            b'n' => self.literal(b"null", Json::Null),
            b't' => self.literal(b"true", Json::Bool(true)),
            b'f' => self.literal(b"false", Json::Bool(false)),
            b'"' => self.string().map(Json::String),
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                self.space();
                if self.peek()? == b']' {
                    self.pos += 1;
                    return Some(Json::Array(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    self.space();
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b']' => {
                            self.pos += 1;
                            return Some(Json::Array(items));
                        }
                        _ => return None,
                    }
                }
            }
            b'{' => {
                self.pos += 1;
                let mut members: Vec<(String, Json)> = Vec::new();
                self.space();
                if self.peek()? == b'}' {
                    self.pos += 1;
                    return Some(Json::Object(members));
                }
                loop {
                    self.space();
                    if self.peek()? != b'"' {
                        return None;
                    }
                    let name = self.string()?;
                    self.space();
                    if self.peek()? != b':' {
                        return None;
                    }
                    self.pos += 1;
                    let value = self.value(depth + 1)?;
                    members.push((name, value));
                    self.space();
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b'}' => {
                            self.pos += 1;
                            return (!self.unique || distinct(&members)).then_some(Json::Object(members));
                        }
                        _ => return None,
                    }
                }
            }
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        self.pos - start
    }

    fn number(&mut self) -> Option<Json> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek()? {
            b'0' => self.pos += 1,
            b'1'..=b'9' => {
                self.digits();
            }
            _ => return None,
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if self.digits() == 0 {
                return None;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if self.digits() == 0 {
                return None;
            }
        }
        // Only ASCII was passed over, so the slice is valid UTF-8.
        Some(Json::Number(String::from_utf8_lossy(&self.text[start..self.pos]).into_owned()))
    }

    fn hex4(&mut self) -> Option<u32> {
        let digits = self.text.get(self.pos..self.pos + 4)?;
        let mut v = 0u32;
        for &d in digits {
            v = v * 16 + (d as char).to_digit(16)?;
        }
        self.pos += 4;
        Some(v)
    }

    fn string(&mut self) -> Option<String> {
        self.pos += 1; // the opening quote
        let mut out = String::new();
        loop {
            let start = self.pos;
            while !matches!(self.peek()?, b'"' | b'\\' | 0..=0x1f) {
                self.pos += 1;
            }
            // The text was UTF-8 when it came in, and a run ends only at an ASCII byte.
            out.push_str(std::str::from_utf8(&self.text[start..self.pos]).ok()?);
            match self.peek()? {
                b'"' => {
                    self.pos += 1;
                    return Some(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let c = self.peek()?;
                    self.pos += 1;
                    match c {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let mut code = self.hex4()?;
                            if (0xD800..0xDC00).contains(&code) && self.text[self.pos..].starts_with(b"\\u") {
                                let back = self.pos;
                                self.pos += 2;
                                let low = self.hex4()?;
                                if (0xDC00..0xE000).contains(&low) {
                                    code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                                } else {
                                    self.pos = back;
                                }
                            }
                            // Half of a surrogate pair on its own is no character: it reads as U+FFFD.
                            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        }
                        _ => return None,
                    }
                }
                _ => return None, // a control character
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_values() {
        let v = Json::parse(r#" {"a": [1, -2.5e3, true, null, "x\n\u00e9\ud83d\udc4b"], "b": {}} "#).unwrap();
        assert_eq!(v.to_string(), "{\"a\":[1,-2.5e3,true,null,\"x\\né👋\"],\"b\":{}}");
        assert_eq!(v.get("a").unwrap().as_array().unwrap()[1].as_f64(), Some(-2500.0));
        assert_eq!(Json::parse("12345678901234567890").unwrap(), Json::Number("12345678901234567890".into()));
    }

    #[test]
    fn refuses_what_is_not_json() {
        for text in [
            "",
            "{",
            "[1,]",
            "{\"a\":1,}",
            "01",
            "1.",
            "+1",
            ".5",
            "1e",
            "'a'",
            "\"a\nb\"",
            "nul",
            "[1] 2",
            "\"\\x\"",
            "{a:1}",
            "NaN",
        ] {
            assert!(Json::parse(text).is_none(), "{text}");
        }
        assert!(Json::parse(&"[".repeat(5000)).is_none());
    }

    #[test]
    fn repeated_names() {
        let text = r#"{"a":1,"b":{"c":1,"\u0063":2}}"#;
        assert!(Json::parse(text).is_some());
        assert!(Json::parse_unique(text).is_none()); // "\u0063" is "c"
        assert!(Json::parse_unique(r#"{"a":1,"A":2,"b":[{"a":1},{"a":2}]}"#).is_some());
        assert_eq!(Json::parse(r#"{"a":1,"a":2}"#).unwrap().get("a").unwrap().as_f64(), Some(2.0));
    }

    /// An object of any size: a name is repeated or not wherever the two are, and the members keep their order.
    #[test]
    fn repeated_names_among_many() {
        let object = |names: &[String]| format!("{{{}}}", names.iter().map(|n| format!("\"{n}\":0")).collect::<Vec<_>>().join(","));
        for count in [1usize, 2, 3, 7, 8, 9, 10, 17, 100, 3000] {
            // Not in order, so that the first and the last by name are in the middle.
            let names: Vec<String> = (0..count).map(|i| format!("n{}", (i * 7 + 3) % count.max(11))).collect();
            let parsed = Json::parse_unique(&object(&names)).unwrap_or_else(|| panic!("{count} names"));
            let Json::Object(members) = &parsed else { panic!("{count} names") };
            assert_eq!(members.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(), names, "{count} names");
            // Each pair of places in a small object, and some in a large one.
            let step = (count / 9).max(1);
            for a in (0..count).step_by(step) {
                for b in (0..count).step_by(step).chain([count - 1]).filter(|b| *b != a) {
                    let mut twice = names.clone();
                    twice[b] = names[a].clone();
                    assert!(Json::parse_unique(&object(&twice)).is_none(), "{count} names, {a} and {b}");
                    assert!(Json::parse(&object(&twice)).is_some(), "{count} names, {a} and {b}");
                }
            }
            // The same names in an object inside, and beside it, are not repeated.
            let nested = format!("{{\"a\":{0},\"b\":[{0},{0}]}}", object(&names));
            assert!(Json::parse_unique(&nested).is_some(), "{count} names");
        }
    }
}
