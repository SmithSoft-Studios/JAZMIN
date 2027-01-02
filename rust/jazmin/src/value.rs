//! Values and column types (spec 5.1).

use crate::json::Json;

/// The type of a column, of a list's items or of an object's field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Bool,
    Int,
    Float,
    Decimal,
    String,
    DateTime,
    Binary,
    Json,
    List,
    Object,
}

impl Type {
    pub(crate) fn from_id(id: u64) -> Option<Type> {
        Some(match id {
            1 => Type::Bool,
            2 => Type::Int,
            3 => Type::Float,
            4 => Type::Decimal,
            5 => Type::String,
            6 => Type::DateTime,
            7 => Type::Binary,
            8 => Type::Json,
            9 => Type::List,
            10 => Type::Object,
            _ => return None,
        })
    }

    /// The type's name, as the specification and the other libraries write it.
    pub fn name(self) -> &'static str {
        match self {
            Type::Bool => "bool",
            Type::Int => "int",
            Type::Float => "float",
            Type::Decimal => "decimal",
            Type::String => "string",
            Type::DateTime => "datetime",
            Type::Binary => "binary",
            Type::Json => "json",
            Type::List => "list",
            Type::Object => "object",
        }
    }
}

/// A column of a table, the items of a list or a field of an object (spec 6.2).
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: String,
    pub column_type: Type,
    /// Whether a value may be null.
    pub nullable: bool,
    pub description: Option<String>,
    /// Free-form attributes (units, display formats and so on), a JSON object.
    pub attributes: Option<Json>,
    /// A list's items.
    pub item: Option<Box<Column>>,
    /// An object's fields, in order. Empty for every other type.
    pub fields: Vec<Column>,
}

/// One value of a row.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// The canonical text of the decimal (spec 5.1): `12.50`. The digits after the point are part of the value.
    Decimal(String),
    String(String),
    /// Milliseconds since 1970-01-01T00:00Z. See [`datetime_text`].
    DateTime(i64),
    Binary(Vec<u8>),
    Json(Json),
    List(Vec<Value>),
    /// The values of an object's fields, in the order of [`Column::fields`]: one for every field.
    Object(Vec<Value>),
}

/// The earliest datetime the format holds: `0001-01-01T00:00:00.000Z` (spec 5.1). A value before it is refused on
/// write and on read; year 0 and earlier are out of range.
pub(crate) const MIN_DATE_MS: i64 = -62_135_596_800_000;

/// The latest datetime the format holds: `9999-12-31T23:59:59.999Z` (spec 5.1). This is the range of .NET's
/// `DateTime`, so every JAZMIN library can hold every value the format allows.
pub(crate) const MAX_DATE_MS: i64 = 253_402_300_799_999;

/// A date and time in ISO 8601 as filters take one (spec 9), in milliseconds since 1970-01-01T00:00Z:
/// `2015-03-14T22:00:00.000Z`, `2015-03-14T22:00+02:00`, or a date alone (`2015-03-14`, `2015-03`, `2015`), which is
/// midnight UTC. `None` for what is not one, and for a date and time with no `Z` and no offset: what that means
/// depends on the computer's time zone. For bindings that take values as text.
///
/// ```
/// assert_eq!(jazmin::datetime_from_text("1970-01-02T00:00:00.000Z"), Some(86_400_000));
/// assert_eq!(jazmin::datetime_from_text("1970-01-02T02:00+02:00"), Some(86_400_000));
/// assert_eq!(jazmin::datetime_from_text("1970-01-02T00:00"), None);
/// ```
pub fn datetime_from_text(text: &str) -> Option<i64> {
    crate::filter::parse_datetime(text)
}

/// A datetime as text, `YYYY-MM-DDTHH:mm:ss.sssZ` (spec 10.1). Years outside 0 to 9999 are written with a sign and six
/// digits, as JavaScript writes them.
pub fn datetime_text(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let of_day = ms.rem_euclid(86_400_000);
    // Days since 1970-01-01 to a date in the proleptic Gregorian calendar (Howard Hinnant's civil_from_days).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let year_text = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{}{:06}", if year < 0 { '-' } else { '+' }, year.abs())
    };
    format!(
        "{year_text}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3_600_000,
        of_day / 60_000 % 60,
        of_day / 1_000 % 60,
        of_day % 1_000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datetimes_as_text() {
        assert_eq!(datetime_text(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(datetime_text(-1), "1969-12-31T23:59:59.999Z");
        assert_eq!(datetime_text(1_420_322_400_000), "2015-01-03T22:00:00.000Z");
        assert_eq!(datetime_text(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(datetime_text(253_402_300_799_999), "9999-12-31T23:59:59.999Z");
        assert_eq!(datetime_text(253_402_300_800_000), "+010000-01-01T00:00:00.000Z");
        assert_eq!(datetime_text(-62_167_219_200_000), "0000-01-01T00:00:00.000Z");
        assert_eq!(datetime_text(-62_167_219_200_001), "-000001-12-31T23:59:59.999Z");
        assert_eq!(datetime_text(8_640_000_000_000_000), "+275760-09-13T00:00:00.000Z");
        assert_eq!(datetime_text(-8_640_000_000_000_000), "-271821-04-20T00:00:00.000Z");
    }
}
