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
