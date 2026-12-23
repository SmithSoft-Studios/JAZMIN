//! Values as JSON text (spec 10.1), written as the JavaScript and .NET libraries write them, so that the same rows
//! give the same text in every library.

use crate::json::Json;
use crate::value::{datetime_text, Column, Type, Value};

/// A string as JSON text, with the escapes `JSON.stringify` uses.
pub(crate) fn json_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// A finite float as JavaScript writes a number: the shortest digits that read back as the same value, laid out as
/// ECMAScript's Number::toString lays them out (`100`, `0.000001`, `1e+21`, `1e-7`).
pub(crate) fn js_number(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned(); // also −0
    }
    // Rust's exponent form has the shortest digits: "-1.2345e-7".
    let text = format!("{value:e}");
    let (mantissa, exponent) = text.split_once('e').expect("an exponent form");
    let exponent: i32 = exponent.parse().expect("an exponent");
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", mantissa),
    };
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let count = digits.len() as i32;
    let point = exponent + 1; // where the point goes, counted from the first digit
    let body = if count <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - count) as usize))
    } else if 0 < point && point <= 21 {
        format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else {
        let rest = if count > 1 { format!(".{}", &digits[1..]) } else { String::new() };
        format!("{}{rest}e{}{}", &digits[..1], if exponent < 0 { '-' } else { '+' }, exponent.abs())
    };
    format!("{sign}{body}")
}

/// Bytes as base64 with padding (RFC 4648, section 4).
pub(crate) fn base64(out: &mut String, bytes: &[u8]) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for group in bytes.chunks(3) {
        let n = u32::from(group[0]) << 16 | u32::from(*group.get(1).unwrap_or(&0)) << 8 | u32::from(*group.get(2).unwrap_or(&0));
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if group.len() > 1 { ALPHABET[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if group.len() > 2 { ALPHABET[n as usize & 63] as char } else { '=' });
    }
}

/// A JSON value as text with no whitespace: a literal of a shape, a metadata member, the value of a `json` column.
/// A number keeps the text it was written with.
pub(crate) fn json_text(out: &mut String, value: &Json) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Number(text) => out.push_str(text),
        Json::String(text) => json_string(out, text),
        Json::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                json_text(out, item);
            }
            out.push(']');
        }
        Json::Object(members) => {
            out.push('{');
            for (i, (name, member)) in members.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                json_string(out, name);
                out.push(':');
                json_text(out, member);
            }
            out.push('}');
        }
    }
}

/// Adds text to XML character data, with `&`, `<`, `>` and `"` escaped, and a carriage return as a character
/// reference: XML reads one that stands in the text as a line feed (XML 1.0, 2.11), so it would not come back.
/// `false` when the text has a character XML 1.0 cannot hold (spec 10.3): what was added is then of no use.
pub(crate) fn xml_escape(out: &mut String, text: &str) -> bool {
    xml_text(out, text, false)
}

/// The same for the value of an attribute, where XML reads a tab and a line feed as spaces (3.3.3): they are
/// character references too.
pub(crate) fn xml_attribute(out: &mut String, text: &str) -> bool {
    xml_text(out, text, true)
}

/// The text is looked at a byte at a time and added in runs, from one character that is written another way to the
/// next: most text has none. Every byte looked for is one that no other character's UTF-8 has in that place.
fn xml_text(out: &mut String, text: &str, attribute: bool) -> bool {
    let bytes = text.as_bytes();
    let mut from = 0;
    for (at, &byte) in bytes.iter().enumerate() {
        let written = match byte {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\r' => "&#xD;",
            b'\t' if attribute => "&#x9;",
            b'\n' if attribute => "&#xA;",
            b'\t' | b'\n' => continue,
            0..0x20 => return false,
            // U+FFFE and U+FFFF, the two other characters XML 1.0 has not: EF BF BE and EF BF BF.
            0xEF if matches!(bytes.get(at + 1..at + 3), Some([0xBF, 0xBE | 0xBF])) => return false,
            _ => continue,
        };
        out.push_str(&text[from..at]);
        out.push_str(written);
        from = at + 1;
    }
    out.push_str(&text[from..]);
    true
}

/// A column's value as the text of an XML element (spec 10.3): the forms of 10.1, a string, a datetime and bytes
/// without the quotes JSON gives them. `false` for a value that is left out: null, and a float that is not finite.
pub(crate) fn value_xml(out: &mut String, column: &Column, value: &Value) -> bool {
    match value {
        Value::Null => return false,
        Value::Float(f) if !f.is_finite() => return false,
        Value::String(text) => out.push_str(text),
        Value::DateTime(ms) => out.push_str(&datetime_text(*ms)),
        Value::Binary(bytes) => base64(out, bytes),
        other => value_json(out, column, other),
    }
    true
}

/// A column's value as JSON text (spec 10.1): an `int` and a `decimal` with all their digits, a `datetime` as text in
/// UTC, `binary` as base64.
pub fn value_text(column: &Column, value: &Value) -> String {
    let mut out = String::new();
    value_json(&mut out, column, value);
    out
}

/// A column's value as JSON text (spec 10.1). A list's items and an object's fields are written in the forms of
/// their types, every field in order, a null one as `null`.
pub(crate) fn value_json(out: &mut String, column: &Column, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => out.push_str(&n.to_string()),
        Value::Float(f) if f.is_finite() => out.push_str(&js_number(*f)),
        Value::Float(_) => out.push_str("null"),
        Value::Decimal(text) => out.push_str(text),
        Value::String(text) => json_string(out, text),
        Value::DateTime(ms) => {
            out.push('"');
            out.push_str(&datetime_text(*ms));
            out.push('"');
        }
        Value::Binary(bytes) => {
            out.push('"');
            base64(out, bytes);
            out.push('"');
        }
        Value::Json(json) => json_text(out, json),
        Value::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                match &column.item {
                    Some(of) => value_json(out, of, item),
                    None => value_json(out, column, item),
                }
            }
            out.push(']');
        }
        Value::Object(values) => {
            debug_assert_eq!(column.column_type, Type::Object);
            out.push('{');
            for (i, (field, value)) in column.fields.iter().zip(values).enumerate() {
                if i > 0 {
                    out.push(',');
                }
                json_string(out, &field.name);
                out.push(':');
                value_json(out, field, value);
            }
            out.push('}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each text is what `String(value)` gives in JavaScript.
    #[test]
    fn floats_are_written_as_javascript_writes_them() {
        for (value, text) in [
            (0.0, "0"),
            (-0.0, "0"),
            (1.0, "1"),
            (-1.5, "-1.5"),
            (100.0, "100"),
            (0.1, "0.1"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (123456789012345680000.0, "123456789012345680000"),
            (1.2345e25, "1.2345e+25"),
            (0.000001, "0.000001"),
            (0.0000012, "0.0000012"),
            (1e-7, "1e-7"),
            (-1.5e-7, "-1.5e-7"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (0.1 + 0.2, "0.30000000000000004"),
            (4503599627370496.5, "4503599627370496"),
            (123.456, "123.456"),
        ] {
            assert_eq!(js_number(value), text);
        }
    }

    #[test]
    fn values_as_xml_text() {
        let column = |column_type| Column {
            name: "c".into(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        let text = |column_type, value: Value| {
            let mut out = String::new();
            value_xml(&mut out, &column(column_type), &value).then_some(out)
        };
        assert_eq!(text(Type::String, Value::String("a \"b\" <c>".into())).as_deref(), Some("a \"b\" <c>"));
        assert_eq!(text(Type::String, Value::String(String::new())).as_deref(), Some(""));
        assert_eq!(text(Type::Int, Value::Int(-5)).as_deref(), Some("-5"));
        assert_eq!(text(Type::Decimal, Value::Decimal("1.50".into())).as_deref(), Some("1.50"));
        assert_eq!(text(Type::Float, Value::Float(1e21)).as_deref(), Some("1e+21"));
        assert_eq!(text(Type::Float, Value::Float(-0.0)).as_deref(), Some("0"));
        assert_eq!(text(Type::Bool, Value::Bool(true)).as_deref(), Some("true"));
        assert_eq!(text(Type::DateTime, Value::DateTime(0)).as_deref(), Some("1970-01-01T00:00:00.000Z"));
        assert_eq!(text(Type::Binary, Value::Binary(vec![1, 0, 255])).as_deref(), Some("AQD/"));
        assert_eq!(
            text(Type::Json, Value::Json(Json::parse(r#"{"a":"b"}"#).unwrap())).as_deref(),
            Some(r#"{"a":"b"}"#)
        );
        assert_eq!(text(Type::Json, Value::Json(Json::String("text".into()))).as_deref(), Some("\"text\""));
        // Left out: a null, and a float that is not finite.
        assert_eq!(text(Type::String, Value::Null), None);
        assert_eq!(text(Type::Float, Value::Float(f64::NAN)), None);
        assert_eq!(text(Type::Float, Value::Float(f64::NEG_INFINITY)), None);
    }

    #[test]
    fn text_is_escaped_for_xml() {
        let escape = |text: &str| {
            let mut out = String::new();
            xml_escape(&mut out, text).then_some(out)
        };
        assert_eq!(escape("a & b < c > d \"e\" 'f'").as_deref(), Some("a &amp; b &lt; c &gt; d &quot;e&quot; 'f'"));
        // A carriage return is a character reference: as it stands, XML reads it as a line feed.
        assert_eq!(
            escape("tab\tline\nreturn\r \r\n \u{E9} \u{1F44B} \u{FFFD}").as_deref(),
            Some("tab\tline\nreturn&#xD; &#xD;\n \u{E9} \u{1F44B} \u{FFFD}")
        );
        // In an attribute's value a tab and a line feed are too: there XML reads each as a space.
        let mut name = String::new();
        assert!(xml_attribute(&mut name, "a\tb\nc\rd\r\ne \"<&>"));
        assert_eq!(name, "a&#x9;b&#xA;c&#xD;d&#xD;&#xA;e &quot;&lt;&amp;&gt;");
        assert!(!xml_attribute(&mut name, "\u{1}"));
        for bad in ["\u{0}", "a\u{8}", "\u{B}", "\u{C}", "\u{E}", "\u{1F}b", "\u{FFFE}", "\u{FFFF}"] {
            assert_eq!(escape(bad), None, "{bad:?}");
        }
    }

    /// Every character there is, at the start, after a character of two bytes and at the end, in text and in an
    /// attribute's value: what is written is what the rule gives for it, one character at a time.
    #[test]
    fn every_character_is_escaped_for_xml_by_the_rule() {
        let by_rule = |c: char, attribute: bool| -> Option<String> {
            let code = c as u32;
            Some(match c {
                '&' => "&amp;".to_owned(),
                '<' => "&lt;".to_owned(),
                '>' => "&gt;".to_owned(),
                '"' => "&quot;".to_owned(),
                '\r' => "&#xD;".to_owned(),
                '\t' if attribute => "&#x9;".to_owned(),
                '\n' if attribute => "&#xA;".to_owned(),
                _ if (code < 0x20 && !matches!(code, 0x9 | 0xA)) || code == 0xFFFE || code == 0xFFFF => return None,
                _ => c.to_string(),
            })
        };
        let mut checked = 0;
        for c in (0..=0x10FFFF).filter_map(char::from_u32) {
            for attribute in [false, true] {
                let expected = by_rule(c, attribute).map(|written| format!("{written}\u{E9}{written}x{written}"));
                let mut out = String::new();
                let fits = xml_text(&mut out, &format!("{c}\u{E9}{c}x{c}"), attribute);
                assert_eq!(fits.then_some(out), expected, "U+{:04X}", c as u32);
                checked += 1;
            }
        }
        assert_eq!(checked, 2 * (0x110000 - 0x800));
    }

    #[test]
    fn strings_bytes_and_json_values() {
        let mut out = String::new();
        json_string(&mut out, "a\"b\\c\u{8}\u{c}\n\r\t\u{1}\u{1f}\u{7f}é\u{2028}\u{1F600}");
        assert_eq!(out, "\"a\\\"b\\\\c\\b\\f\\n\\r\\t\\u0001\\u001f\u{7f}é\u{2028}\u{1F600}\"");
        for (bytes, text) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (&[0xfb, 0xff][..], "+/8="),
        ] {
            let mut out = String::new();
            base64(&mut out, bytes);
            assert_eq!(out, text);
        }
        let mut out = String::new();
        json_text(&mut out, &Json::parse(r#" { "a" : [ 1.0, 1e2, true, null, "x\ny" ], "b" : { } } "#).unwrap());
        assert_eq!(out, r#"{"a":[1.0,1e2,true,null,"x\ny"],"b":{}}"#);
    }
}
