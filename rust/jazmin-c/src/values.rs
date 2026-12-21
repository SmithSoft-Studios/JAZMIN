//! Values given in JSON (an update's `set`, the rows of a change file), made into values of a column. They are as the
//! spec's filters have them (spec 9): a `decimal` as text, an `int` as a number or, when it is too large for one, as
//! text, a `datetime` as ISO 8601 text, `binary` as Base64, a `float` that is no number as `"NaN"`, `"Infinity"` or
//! `"-Infinity"`. No message repeats a value.

use jazmin::{Column, Error, Json, Type, Value};

use crate::invalid;

/// Base64 with padding (RFC 4648), strictly: nothing else is in the text, and no bits are left over.
fn base64(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let padding = bytes.iter().rev().take_while(|byte| **byte == b'=').count();
    if padding > 2 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (n, group) in bytes.chunks(4).enumerate() {
        let last = (n + 1) * 4 == bytes.len();
        let mut bits = 0u32;
        for (at, byte) in group.iter().enumerate() {
            let six = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if last && at >= 4 - padding => 0,
                _ => return None,
            };
            bits = (bits << 6) | u32::from(six);
        }
        let kept = if last { 3 - padding } else { 3 };
        // The bits that the padding leaves unused are zero in what an encoder writes.
        if kept < 3 && bits & ((1 << (8 * (3 - kept))) - 1) != 0 {
            return None;
        }
        out.extend_from_slice(&bits.to_be_bytes()[1..1 + kept]);
    }
    Some(out)
}

/// The value of a column that `given` stands for. `place` names it in an error, which says what the column takes.
pub fn value(place: &str, column: &Column, given: &Json, depth: usize) -> Result<Value, Error> {
    if depth > 65 {
        return Err(invalid("Lists and objects are nested more than 64 levels deep"));
    }
    if matches!(given, Json::Null) {
        return Ok(Value::Null);
    }
    let wrong = |wanted: &str| invalid(format!("{place} is not {wanted}"));
    let a_moment = "a date and time as text, such as \"2026-03-14T22:00:00.000Z\"";
    Ok(match (column.column_type, given) {
        (Type::Bool, Json::Bool(flag)) => Value::Bool(*flag),
        (Type::Bool, _) => return Err(wrong("true or false")),
        (Type::Int, Json::Number(text) | Json::String(text)) => Value::Int(text.parse().map_err(|_| wrong("a whole number that an int holds"))?),
        (Type::Int, _) => return Err(wrong("a whole number that an int holds")),
        (Type::Float, Json::Number(_)) => Value::Float(given.as_f64().ok_or_else(|| wrong("a number"))?),
        (Type::Float, Json::String(text)) => Value::Float(match text.as_str() {
            "NaN" => f64::NAN,
            "Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            _ => return Err(wrong("a number, or \"NaN\", \"Infinity\" or \"-Infinity\"")),
        }),
        (Type::Float, _) => return Err(wrong("a number")),
        // Whether the text is a decimal is for the core to say.
        (Type::Decimal, Json::String(text)) => Value::Decimal(text.clone()),
        (Type::Decimal, _) => return Err(wrong("a decimal as text, such as \"12.50\"")),
        (Type::String, Json::String(text)) => Value::String(text.clone()),
        (Type::String, _) => return Err(wrong("text")),
        (Type::DateTime, Json::String(text)) => Value::DateTime(jazmin::datetime_from_text(text).ok_or_else(|| wrong(a_moment))?),
        (Type::DateTime, _) => return Err(wrong(a_moment)),
        (Type::Binary, Json::String(text)) => Value::Binary(base64(text).ok_or_else(|| wrong("bytes as Base64 text"))?),
        (Type::Binary, _) => return Err(wrong("bytes as Base64 text")),
        (Type::Json, _) => Value::Json(given.clone()),
        (Type::List, Json::Array(items)) => {
            let item = column.item.as_deref().ok_or_else(|| invalid("A list column has no item"))?;
            let values = items
                .iter()
                .enumerate()
                .map(|(n, given)| value(&format!("{place}[{n}]"), item, given, depth + 1));
            Value::List(values.collect::<Result<_, _>>()?)
        }
        (Type::List, _) => return Err(wrong("a list")),
        (Type::Object, Json::Object(members)) => {
            if members.iter().any(|(name, _)| !column.fields.iter().any(|field| field.name == *name)) {
                return Err(invalid(format!("{place} has a member that is not a field of the column")));
            }
            let fields = column.fields.iter().map(|field| {
                let given = members.iter().find(|(name, _)| *name == field.name).map_or(&Json::Null, |(_, given)| given);
                value(&format!("{place}.{}", field.name), field, given, depth + 1)
            });
            Value::Object(fields.collect::<Result<_, _>>()?)
        }
        (Type::Object, _) => return Err(wrong("an object")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_read_strictly() {
        assert_eq!(base64(""), Some(vec![]));
        assert_eq!(base64("AQAH"), Some(vec![1, 0, 7]));
        assert_eq!(base64("AQA="), Some(vec![1, 0]));
        assert_eq!(base64("AQ=="), Some(vec![1]));
        assert_eq!(base64("+/+/"), Some(vec![0xfb, 0xff, 0xbf]));
        // Not a multiple of four, a character that is not Base64, padding in the wrong place, bits left over.
        for wrong in ["AQA", "AQ", "A", "AQ-_", "A=QA", "=AQA", "AQ=A", "A===", "AQB=", "AR==", "AQAH\n", " AQA"] {
            assert_eq!(base64(wrong), None, "{wrong}");
        }
    }

    fn column(column_type: Type) -> Column {
        Column {
            name: "c".into(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }
    }

    fn of(column: &Column, text: &str) -> Result<Value, String> {
        match value("set.c", column, &Json::parse(text).unwrap(), 0) {
            Ok(value) => Ok(value),
            Err(Error::Validation(message)) => Err(message),
            Err(other) => panic!("{other}"),
        }
    }

    #[test]
    fn a_value_is_of_its_columns_type_and_no_message_repeats_it() {
        let fine = |column_type: Type, text: &str, wanted: Value| assert_eq!(of(&column(column_type), text), Ok(wanted), "{text}");
        fine(Type::Bool, "true", Value::Bool(true));
        fine(Type::Int, "-7", Value::Int(-7));
        fine(Type::Int, "\"9223372036854775807\"", Value::Int(i64::MAX));
        fine(Type::Float, "1.5", Value::Float(1.5));
        fine(Type::Float, "\"-Infinity\"", Value::Float(f64::NEG_INFINITY));
        fine(Type::Decimal, "\"12.50\"", Value::Decimal("12.50".into()));
        fine(Type::String, "\"x\"", Value::String("x".into()));
        fine(Type::DateTime, "\"1970-01-02\"", Value::DateTime(86_400_000));
        fine(Type::Binary, "\"AQAH\"", Value::Binary(vec![1, 0, 7]));
        fine(Type::Json, "{\"a\":[1]}", Value::Json(Json::parse("{\"a\":[1]}").unwrap()));
        for column_type in [Type::Bool, Type::Int, Type::String, Type::Json, Type::List, Type::Object] {
            fine(column_type, "null", Value::Null);
        }
        let refused = |column_type: Type, text: &str, wanted: &str| assert_eq!(of(&column(column_type), text), Err(format!("set.c is not {wanted}")));
        let a_moment = "a date and time as text, such as \"2026-03-14T22:00:00.000Z\"";
        refused(Type::Bool, "\"jzk1-secret\"", "true or false");
        refused(Type::Int, "1.5", "a whole number that an int holds");
        refused(Type::Int, "\"9223372036854775808\"", "a whole number that an int holds");
        refused(Type::Float, "\"jzk1-secret\"", "a number, or \"NaN\", \"Infinity\" or \"-Infinity\"");
        refused(Type::Decimal, "12.5", "a decimal as text, such as \"12.50\"");
        refused(Type::String, "7", "text");
        refused(Type::DateTime, "\"1970-01-02T00:00\"", a_moment);
        refused(Type::DateTime, "86400000", a_moment);
        refused(Type::Binary, "\"jzk1-secret\"", "bytes as Base64 text");
        refused(Type::List, "{}", "a list");
        refused(Type::Object, "[]", "an object");
    }

    #[test]
    fn a_lists_items_and_an_objects_fields_are_of_their_types() {
        let list = Column {
            item: Some(Box::new(column(Type::Int))),
            ..column(Type::List)
        };
        assert_eq!(of(&list, "[1,null,\"3\"]"), Ok(Value::List(vec![Value::Int(1), Value::Null, Value::Int(3)])));
        assert_eq!(of(&list, "[1,true]"), Err("set.c[1] is not a whole number that an int holds".to_owned()));
        let field = |name: &str, column_type: Type| Column {
            name: name.into(),
            ..column(column_type)
        };
        let object = Column {
            fields: vec![field("a", Type::Int), field("b", Type::String)],
            ..column(Type::Object)
        };
        // A field that is left out is null, and a member that is no field is refused, not passed over.
        assert_eq!(of(&object, "{\"b\":\"x\"}"), Ok(Value::Object(vec![Value::Null, Value::String("x".into())])));
        assert_eq!(of(&object, "{\"b\":7}"), Err("set.c.b is not text".to_owned()));
        assert_eq!(
            of(&object, "{\"jzk1-secret\":1}"),
            Err("set.c has a member that is not a field of the column".to_owned())
        );
    }
}
