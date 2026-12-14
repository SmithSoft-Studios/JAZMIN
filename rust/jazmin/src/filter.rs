//! Filters (spec 9). This version knows the comparisons of whole columns (`eq`, `ne`, `gt`, `gte`, `lt`, `lte`) on
//! `bool`, `int`, `float` and `string` columns, and `isNull` on any column, combined with AND. The rest of the
//! filter language is refused as not supported yet, never answered wrongly.

use std::cmp::Ordering;

use crate::error::{Error, Result};
use crate::json::Json;
use crate::value::{Column, Type, Value};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Eq,
    Ne,
    Gt,
    Gte,
    Lt,
    Lte,
}

#[derive(Debug)]
enum Operand {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

#[derive(Debug)]
enum Test {
    IsNull(bool),
    Compare(Op, Operand),
}

/// A filter made ready for a table: every condition must hold.
#[derive(Debug)]
pub(crate) struct Filter {
    /// Each condition: the position of its column, and the test.
    conditions: Vec<(usize, Test)>,
}

fn invalid(message: String) -> Error {
    Error::Validation(message)
}

fn later(what: &str) -> Error {
    Error::Unsupported(format!("{what} is not supported by this version of the library yet"))
}

fn operand(column: &Column, value: &Json) -> Result<Operand> {
    let wrong = || {
        invalid(format!(
            "The value {value} does not fit the {} column '{}'",
            column.column_type.name(),
            column.name
        ))
    };
    match column.column_type {
        Type::Bool => value.as_bool().map(Operand::Bool).ok_or_else(wrong),
        Type::Int => {
            let text = match value {
                Json::Number(n) => n.as_str(),
                Json::String(s) => s.as_str(),
                _ => return Err(wrong()),
            };
            if let Ok(v) = text.parse::<i64>() {
                return Ok(Operand::Int(v));
            }
            // A number written another way (1e3, 5.0) that is a whole number every library holds exactly.
            match value.as_f64() {
                Some(v) if v.fract() == 0.0 && v.abs() < 9_007_199_254_740_992.0 => Ok(Operand::Int(v as i64)),
                _ => Err(wrong()),
            }
        }
        Type::Float => match value {
            Json::Number(_) => value.as_f64().map(Operand::Float).ok_or_else(wrong),
            Json::String(_) => Err(later("A float given as text in a filter")),
            _ => Err(wrong()),
        },
        Type::String => value.as_str().map(|s| Operand::Text(s.to_owned())).ok_or_else(wrong),
        Type::Decimal | Type::DateTime => Err(later(&format!("A filter on a {} column", column.column_type.name()))),
        Type::Binary | Type::Json | Type::List | Type::Object => Err(invalid(format!(
            "A {} column ('{}') cannot be compared",
            column.column_type.name(),
            column.name
        ))),
    }
}

impl Filter {
    /// Reads a filter for a table with these columns. An unknown column, an unknown operator or an operator that
    /// does not fit the column's type is a validation error (spec 9.2).
    pub(crate) fn compile(filter: &Json, columns: &[Column]) -> Result<Filter> {
        let members = filter.as_object().ok_or_else(|| invalid("A filter is a JSON object".into()))?;
        let mut conditions = Vec::new();
        for (name, value) in members {
            if matches!(name.as_str(), "and" | "or" | "not") {
                return Err(later(&format!("'{name}' in a filter")));
            }
            let position = columns
                .iter()
                .position(|c| c.name == *name)
                .ok_or_else(|| invalid(format!("Unknown column '{name}' in a filter")))?;
            let column = &columns[position];
            match value {
                Json::Null => conditions.push((position, Test::IsNull(true))),
                Json::Object(operators) => {
                    for (operator, value) in operators {
                        let op = match operator.as_str() {
                            "eq" => Op::Eq,
                            "ne" => Op::Ne,
                            "gt" => Op::Gt,
                            "gte" => Op::Gte,
                            "lt" => Op::Lt,
                            "lte" => Op::Lte,
                            "isNull" => {
                                let wanted = value.as_bool().ok_or_else(|| invalid("isNull takes true or false".into()))?;
                                conditions.push((position, Test::IsNull(wanted)));
                                continue;
                            }
                            "in" | "contains" | "icontains" | "startsWith" | "any" | "all" | "match" => {
                                return Err(later(&format!("The filter operator '{operator}'")));
                            }
                            _ => return Err(invalid(format!("Unknown filter operator '{operator}'"))),
                        };
                        if *value == Json::Null {
                            return Err(invalid(format!("The filter operator '{operator}' needs a value")));
                        }
                        conditions.push((position, Test::Compare(op, operand(column, value)?)));
                    }
                }
                _ => conditions.push((position, Test::Compare(Op::Eq, operand(column, value)?))),
            }
        }
        Ok(Filter { conditions })
    }

    /// The positions of the columns the filter reads.
    pub(crate) fn columns(&self) -> impl Iterator<Item = usize> + '_ {
        self.conditions.iter().map(|(position, _)| *position)
    }

    /// Whether a row matches: `value_of` gives the row's value in a column, by position.
    pub(crate) fn matches<'v>(&self, value_of: impl Fn(usize) -> &'v Value) -> bool {
        self.conditions.iter().all(|(position, test)| {
            let value = value_of(*position);
            match test {
                Test::IsNull(wanted) => (*value == Value::Null) == *wanted,
                // As in SQL, a null cell matches no comparison (spec 9.3).
                Test::Compare(op, operand) => compare(value, operand).is_some_and(|order| match op {
                    Op::Eq => order == Some(Ordering::Equal),
                    Op::Ne => order != Some(Ordering::Equal),
                    Op::Gt => order == Some(Ordering::Greater),
                    Op::Gte => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
                    Op::Lt => order == Some(Ordering::Less),
                    Op::Lte => matches!(order, Some(Ordering::Less | Ordering::Equal)),
                }),
            }
        })
    }
}

/// The order of a cell and an operand (spec 5.2): `None` for a null cell, `Some(None)` for values with no order
/// between them (a NaN).
fn compare(value: &Value, operand: &Operand) -> Option<Option<Ordering>> {
    Some(match (value, operand) {
        (Value::Bool(a), Operand::Bool(b)) => Some(a.cmp(b)),
        (Value::Int(a), Operand::Int(b)) => Some(a.cmp(b)),
        (Value::Float(a), Operand::Float(b)) => a.partial_cmp(b),
        // Text is ordered by its UTF-16 code units, as the other libraries order it.
        (Value::String(a), Operand::Text(b)) => Some(a.encode_utf16().cmp(b.encode_utf16())),
        _ => return None,
    })
}
