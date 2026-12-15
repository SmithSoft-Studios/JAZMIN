//! Export shapes (spec 10.4): the check of a shape against the columns a key sees. A reader uses it to list the
//! saved shapes its key can use (spec 6.8). Running a shape comes later.

use crate::error::{Error, Result};
use crate::files::{text_order, SavedShape};
use crate::filter::Filter;
use crate::json::Json;
use crate::value::{Column, Type};

const LIST_KEYS: [&str; 6] = ["$rows", "$filter", "$groupBy", "$sort", "$limit", "$xmlItem"];
const ONE_KEYS: [&str; 4] = ["$from", "$on", "$one", "$filter"];

/// The types with an order (spec 5.2): what a list groups and sorts by, what links pair, what `$min` and `$max` take.
fn ordered(column_type: Type) -> bool {
    matches!(
        column_type,
        Type::Bool | Type::Int | Type::Float | Type::String | Type::DateTime | Type::Decimal
    )
}

fn summable(column_type: Type) -> bool {
    matches!(column_type, Type::Int | Type::Float | Type::Decimal)
}

fn fail(path: &str, message: impl AsRef<str>) -> Error {
    let at = if path.is_empty() { String::new() } else { format!(" at {path}") };
    Error::Validation(format!("Shape{at}: {}", message.as_ref()))
}

fn child(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_owned()
    } else {
        format!("{path}.{name}")
    }
}

/// The place of a list's items: `clients[]`, or `shape[]` for the template itself.
fn items(path: &str) -> String {
    format!("{}[]", if path.is_empty() { "shape" } else { path })
}

/// An XML element name as `$xmlItem` takes one.
fn xml_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_') && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// A table's columns: the table the shape reads, or one a link names. Names inside a link are the linked table's.
struct Scope<'a> {
    table: Option<&'a str>,
    columns: &'a [Column],
}

/// The check of one shape. `columns_of` gives the columns the key sees of a table, or `None` for no such table.
struct Check<'a> {
    columns_of: &'a dyn Fn(&str) -> Option<&'a [Column]>,
}

/// Checks a shape against the columns a key sees, as spec 10.4 says: the first mistake is an
/// [`Error::Validation`] that names its place. `columns` are those of the table the shape reads.
pub(crate) fn check<'a>(columns: &'a [Column], shape: &Json, columns_of: &'a dyn Fn(&str) -> Option<&'a [Column]>) -> Result<()> {
    if shape.as_object().is_none() {
        return Err(fail("", "must be an object"));
    }
    Check { columns_of }.node(&Scope { table: None, columns }, shape, "", false)
}

/// The saved shapes a key can use (spec 6.8), in the order of their names as text: those that fit the columns the
/// key sees, in the table each reads and in every table it links to. `tables`: the file's tables in order, each
/// with the columns the key sees.
pub(crate) fn usable<'s>(saved: impl Iterator<Item = &'s SavedShape>, tables: &[(&str, Vec<Column>)]) -> Vec<SavedShape> {
    let columns_of = |name: &str| tables.iter().find(|(table, _)| *table == name).map(|(_, columns)| columns.as_slice());
    let fits = |shape: &&SavedShape| {
        let columns = match &shape.table {
            Some(table) => columns_of(table),
            None => tables.first().map(|(_, columns)| columns.as_slice()),
        };
        columns.is_some_and(|columns| check(columns, &shape.shape, &columns_of).is_ok())
    };
    let mut shapes: Vec<SavedShape> = saved.filter(fits).cloned().collect();
    shapes.sort_by(|a, b| text_order(&a.name, &b.name));
    shapes
}

impl<'a> Check<'a> {
    fn column(&self, scope: &Scope<'_>, name: &Json, path: &str, allowed: Option<fn(Type) -> bool>, what: &str) -> Result<Type> {
        let name = name.as_str().ok_or_else(|| fail(path, format!("{what} must name a column")))?;
        let Some(column) = scope.columns.iter().find(|c| c.name == name) else {
            let table = scope.table.map(|t| format!(" in table '{t}'")).unwrap_or_default();
            return Err(fail(path, format!("unknown or hidden column '{name}'{table}")));
        };
        if allowed.is_some_and(|allowed| !allowed(column.column_type)) {
            return Err(fail(path, format!("{what} is not supported on {} column '{name}'", column.column_type.name())));
        }
        Ok(column.column_type)
    }

    fn filter(&self, scope: &Scope<'_>, filter: Option<&Json>, path: &str) -> Result<()> {
        match filter {
            None | Some(Json::Null) => Ok(()),
            Some(filter) => Filter::compile(filter, scope.columns)
                .map(|_| ())
                .map_err(|error| fail(path, error.to_string())),
        }
    }

    /// A list's `$groupBy`, `$sort`, `$limit` and `$xmlItem`. Gives whether the list has groups.
    fn list_options(&self, scope: &Scope<'_>, value: &Json, path: &str) -> Result<bool> {
        let grouped = match value.get("$groupBy") {
            None => false,
            Some(by) => {
                let names = by.as_array().unwrap_or(std::slice::from_ref(by));
                if names.is_empty() {
                    return Err(fail(path, "$groupBy needs at least one column"));
                }
                for (i, name) in names.iter().enumerate() {
                    self.column(scope, name, &child(path, &format!("$groupBy[{i}]")), Some(ordered), "grouping")?;
                }
                true
            }
        };
        if let Some(sort) = value.get("$sort") {
            let entries = sort.as_array().ok_or_else(|| fail(&child(path, "$sort"), "must be an array of column names"))?;
            for (i, entry) in entries.iter().enumerate() {
                let name = match entry.as_str().and_then(|text| text.strip_prefix('-')) {
                    Some(descending) => Json::String(descending.to_owned()),
                    None => entry.clone(),
                };
                self.column(scope, &name, &child(path, &format!("$sort[{i}]")), Some(ordered), "sorting")?;
            }
        }
        if let Some(limit) = value.get("$limit") {
            let whole = matches!(limit, Json::Number(_)) && limit.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0 && n.fract() == 0.0);
            if !whole {
                return Err(fail(&child(path, "$limit"), "must be a non-negative integer"));
            }
        }
        match value.get("$xmlItem") {
            None | Some(Json::Null) => {}
            Some(name) if name.as_str().is_some_and(xml_name) => {}
            Some(_) => return Err(fail(&child(path, "$xmlItem"), "must be a valid XML element name")),
        }
        Ok(grouped)
    }

    /// A link to another table: a list of the linked rows (`$rows`), or the linked rows as one set (`$one`).
    fn link(&self, scope: &Scope<'_>, value: &Json, members: &[(String, Json)], path: &str) -> Result<()> {
        let one = value.get("$one");
        let rows = value.get("$rows");
        if one.is_some() == rows.is_some() {
            return Err(fail(path, "a link needs one of $rows or $one"));
        }
        for (name, _) in members {
            let known = if one.is_some() {
                ONE_KEYS.contains(&name.as_str())
            } else {
                name == "$from" || name == "$on" || LIST_KEYS.contains(&name.as_str())
            };
            if !known {
                let place = if one.is_some() { "with $one" } else { "in a linked list" };
                return Err(fail(path, format!("unknown option '{name}' {place}")));
            }
        }
        let from = child(path, "$from");
        let table = value
            .get("$from")
            .and_then(Json::as_str)
            .ok_or_else(|| fail(&from, "$from must name a table"))?;
        let columns = (self.columns_of)(table).ok_or_else(|| fail(&from, format!("unknown table '{table}'")))?;
        let linked = Scope { table: Some(table), columns };
        let pairs = value.get("$on").and_then(Json::as_object).filter(|pairs| !pairs.is_empty());
        let pairs = pairs.ok_or_else(|| fail(&child(path, "$on"), "$on needs at least one column pair, such as { \"customer_id\": \"id\" }"))?;
        for (theirs, ours) in pairs {
            let place = child(path, &format!("$on.{theirs}"));
            let a = self.column(&linked, &Json::String(theirs.clone()), &place, Some(ordered), "a link")?;
            let b = self.column(scope, ours, &place, Some(ordered), "a link")?;
            if a != b {
                let ours = ours.as_str().unwrap_or_default();
                let message = format!("$on links {} column '{theirs}' to {} column '{ours}': the types must match", a.name(), b.name());
                return Err(fail(&place, message));
            }
        }
        self.filter(&linked, value.get("$filter"), &child(path, "$filter"))?;
        match (one, rows) {
            (Some(one), _) => self.node(&linked, one, &child(if path.is_empty() { "shape" } else { path }, "$one"), false),
            (None, Some(rows)) => {
                let grouped = self.list_options(&linked, value, path)?;
                self.node(&linked, rows, &items(path), !grouped)
            }
            (None, None) => unreachable!("a link has one of $rows and $one"),
        }
    }

    /// One node of the template. `in_row`: it is evaluated for one row, not for a set of rows.
    fn node(&self, scope: &Scope<'_>, value: &Json, path: &str, in_row: bool) -> Result<()> {
        let members = match value {
            Json::String(_) => return self.column(scope, value, path, None, "a value").map(|_| ()),
            Json::Null | Json::Number(_) | Json::Bool(_) => return Ok(()),
            Json::Array(_) => return Err(fail(path, "arrays are not templates; use { \"$rows\": ... } for a list")),
            Json::Object(members) => members,
        };
        let special = members.iter().filter(|(name, _)| name.starts_with('$')).count();
        if special == 0 {
            return members
                .iter()
                .try_for_each(|(name, member)| self.node(scope, member, &child(path, name), in_row));
        }
        let names = || members.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ");
        if special != members.len() {
            return Err(fail(path, format!("'$' members cannot be mixed with other members ({})", names())));
        }
        if value.get("$from").is_some() {
            return self.link(scope, value, members, path); // allowed in a row: how a row's details nest
        }
        if let Some(rows) = value.get("$rows") {
            if in_row {
                return Err(fail(path, "a list inside a row list needs $groupBy on the outer list"));
            }
            if let Some((name, _)) = members.iter().find(|(name, _)| !LIST_KEYS.contains(&name.as_str())) {
                return Err(fail(path, format!("unknown list option '{name}'")));
            }
            let grouped = self.list_options(scope, value, path)?;
            self.filter(scope, value.get("$filter"), &child(path, "$filter"))?;
            return self.node(scope, rows, &items(path), !grouped);
        }
        let [(name, argument)] = members.as_slice() else {
            return Err(fail(path, format!("expected one '$' member, found {}", names())));
        };
        let aggregate = || match in_row {
            true => Err(fail(path, "aggregates need a set of rows (use $groupBy on the list)")),
            false => Ok(()),
        };
        match name.as_str() {
            "$value" => Ok(()),
            "$meta" => argument.as_str().map(|_| ()).ok_or_else(|| fail(path, "$meta must name a metadata member")),
            "$count" => {
                aggregate()?;
                (argument == &Json::Bool(true)).then_some(()).ok_or_else(|| fail(path, "$count takes true"))
            }
            "$sum" | "$min" | "$max" => {
                aggregate()?;
                let allowed: fn(Type) -> bool = if name == "$sum" { summable } else { ordered };
                self.column(scope, argument, &child(path, name), Some(allowed), name).map(|_| ())
            }
            _ => Err(fail(path, format!("unknown operator '{name}'"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, column_type: Type) -> Column {
        Column {
            name: name.to_owned(),
            column_type,
            nullable: true,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }
    }

    /// The first mistake of a shape, or "ok". Table `people` (the one the shape reads) and table `countries`.
    fn result(shape: &str) -> String {
        let people = [
            column("id", Type::Int),
            column("name", Type::String),
            column("country", Type::String),
            column("balance", Type::Decimal),
            column("joined", Type::DateTime),
            column("photo", Type::Binary),
            column("tags", Type::List),
        ];
        let countries = [column("country", Type::String), column("people", Type::Int)];
        let columns_of = |name: &str| match name {
            "people" => Some(&people[..]),
            "countries" => Some(&countries[..]),
            _ => None,
        };
        match check(&people, &Json::parse(shape).expect("the test's shape is JSON"), &columns_of) {
            Ok(()) => "ok".to_owned(),
            Err(Error::Validation(message)) => message,
            Err(other) => panic!("{other:?}"),
        }
    }

    /// Spec 10.4. Every message here is the JavaScript library's for the same shape and columns.
    #[test]
    fn a_shape_is_checked_before_any_row_is_read() {
        for shape in [
            r#"{"$rows":{"id":"id","who":"name","tags":"tags","photo":"photo"},"$limit":5}"#,
            r#"{"$rows":"id","$limit":0,"$xmlItem":"row","$filter":{"country":"ZA"},"$sort":["-joined","id"]}"#,
            r#"{"n":{"$count":true},"sum":{"$sum":"balance"},"first":{"$min":"joined"},"last":{"$max":"name"},"lit":3,"t":true,"nothing":null}"#,
            r#"{"$groupBy":["country","joined"],"$rows":{"country":"country","people":{"$count":true},"who":{"$rows":"name"}}}"#,
            r#"{"$groupBy":"country","$sort":["country"],"$rows":{"country":"country","n":{"$count":true}}}"#,
            r#"{"made":{"$meta":"title"},"fixed":{"$value":[1,{"$x":2}]},"first":"name"}"#,
            r#"{"$rows":{"id":"id","country":{"$from":"countries","$on":{"country":"country"},"$one":{"people":"people","n":{"$count":true}}}}}"#,
            r#"{"$rows":{"id":"id","same":{"$from":"people","$on":{"country":"country"},"$rows":"name","$limit":2,"$filter":{"id":{"gt":1}}}}}"#,
            r#"{"all":{"$from":"countries","$on":{"country":"country"},"$groupBy":"country","$rows":{"n":{"$sum":"people"}}}}"#,
            r#"{"$rows":"id","$filter":null,"$xmlItem":null,"$limit":1e2}"#,
            r#"{}"#,
        ] {
            assert_eq!(result(shape), "ok", "{shape}");
        }
        for (shape, mistake) in [
            (r#"[]"#, "Shape: must be an object"),
            (r#""id""#, "Shape: must be an object"),
            (r#"{"a":"nothing"}"#, "Shape at a: unknown or hidden column 'nothing'"),
            (r#"{"a":["id"]}"#, "Shape at a: arrays are not templates; use { \"$rows\": ... } for a list"),
            (
                r#"{"a":{"$count":true,"b":"id"}}"#,
                "Shape at a: '$' members cannot be mixed with other members ($count, b)",
            ),
            (
                r#"{"a":{"$count":true,"$sum":"id"}}"#,
                "Shape at a: expected one '$' member, found $count, $sum",
            ),
            (r#"{"a":{"$average":"id"}}"#, "Shape at a: unknown operator '$average'"),
            (r#"{"a":{"$count":1}}"#, "Shape at a: $count takes true"),
            (r#"{"a":{"$meta":1}}"#, "Shape at a: $meta must name a metadata member"),
            (r#"{"a":{"$sum":"name"}}"#, "Shape at a.$sum: $sum is not supported on string column 'name'"),
            (r#"{"a":{"$max":"photo"}}"#, "Shape at a.$max: $max is not supported on binary column 'photo'"),
            (r#"{"a":{"$min":7}}"#, "Shape at a.$min: $min must name a column"),
            (
                r#"{"$rows":{"n":{"$count":true}}}"#,
                "Shape at shape[].n: aggregates need a set of rows (use $groupBy on the list)",
            ),
            (
                r#"{"$rows":{"n":{"$sum":"id"}}}"#,
                "Shape at shape[].n: aggregates need a set of rows (use $groupBy on the list)",
            ),
            (
                r#"{"list":{"$rows":{"more":{"$rows":"id"}}}}"#,
                "Shape at list[].more: a list inside a row list needs $groupBy on the outer list",
            ),
            (r#"{"$rows":"id","$top":3}"#, "Shape: unknown list option '$top'"),
            (r#"{"$rows":"id","$groupBy":[]}"#, "Shape: $groupBy needs at least one column"),
            (
                r#"{"$rows":"id","$groupBy":"tags"}"#,
                "Shape at $groupBy[0]: grouping is not supported on list column 'tags'",
            ),
            (r#"{"$rows":"id","$groupBy":null}"#, "Shape at $groupBy[0]: grouping must name a column"),
            (r#"{"l":{"$rows":"id","$sort":"id"}}"#, "Shape at l.$sort: must be an array of column names"),
            (
                r#"{"l":{"$rows":"id","$sort":["id","-photo"]}}"#,
                "Shape at l.$sort[1]: sorting is not supported on binary column 'photo'",
            ),
            (r#"{"l":{"$rows":"id","$sort":[1]}}"#, "Shape at l.$sort[0]: sorting must name a column"),
            (r#"{"$rows":"id","$limit":-1}"#, "Shape at $limit: must be a non-negative integer"),
            (r#"{"$rows":"id","$limit":1.5}"#, "Shape at $limit: must be a non-negative integer"),
            (r#"{"$rows":"id","$limit":"3"}"#, "Shape at $limit: must be a non-negative integer"),
            (r#"{"$rows":"id","$limit":null}"#, "Shape at $limit: must be a non-negative integer"),
            (r#"{"$rows":"id","$xmlItem":"1st"}"#, "Shape at $xmlItem: must be a valid XML element name"),
            (r#"{"$rows":"id","$xmlItem":""}"#, "Shape at $xmlItem: must be a valid XML element name"),
            (r#"{"$rows":"id","$xmlItem":7}"#, "Shape at $xmlItem: must be a valid XML element name"),
            (
                r#"{"a":{"$from":"countries","$on":{"country":"country"}}}"#,
                "Shape at a: a link needs one of $rows or $one",
            ),
            (
                r#"{"a":{"$from":"countries","$on":{"country":"country"},"$rows":"people","$one":"people"}}"#,
                "Shape at a: a link needs one of $rows or $one",
            ),
            (
                r#"{"a":{"$from":"countries","$on":{"country":"country"},"$one":"people","$limit":1}}"#,
                "Shape at a: unknown option '$limit' with $one",
            ),
            (
                r#"{"a":{"$from":"countries","$on":{"country":"country"},"$rows":"people","$top":1}}"#,
                "Shape at a: unknown option '$top' in a linked list",
            ),
            (
                r#"{"a":{"$from":7,"$on":{"country":"country"},"$one":"people"}}"#,
                "Shape at a.$from: $from must name a table",
            ),
            (
                r#"{"a":{"$from":"towns","$on":{"country":"country"},"$one":"people"}}"#,
                "Shape at a.$from: unknown table 'towns'",
            ),
            (
                r#"{"a":{"$from":"countries","$on":{},"$one":"people"}}"#,
                "Shape at a.$on: $on needs at least one column pair, such as { \"customer_id\": \"id\" }",
            ),
            (
                r#"{"a":{"$from":"countries","$on":["country"],"$one":"people"}}"#,
                "Shape at a.$on: $on needs at least one column pair, such as { \"customer_id\": \"id\" }",
            ),
            (
                r#"{"a":{"$from":"countries","$one":"people"}}"#,
                "Shape at a.$on: $on needs at least one column pair, such as { \"customer_id\": \"id\" }",
            ),
            (
                r#"{"a":{"$from":"countries","$on":{"capital":"country"},"$one":"people"}}"#,
                "Shape at a.$on.capital: unknown or hidden column 'capital' in table 'countries'",
            ),
            (
                r#"{"a":{"$from":"countries","$on":{"country":"town"},"$one":"people"}}"#,
                "Shape at a.$on.country: unknown or hidden column 'town'",
            ),
            (
                r#"{"a":{"$from":"countries","$on":{"people":"country"},"$one":"people"}}"#,
                "Shape at a.$on.people: $on links int column 'people' to string column 'country': the types must match",
            ),
            (
                r#"{"a":{"$from":"countries","$on":{"country":"country"},"$one":"name"}}"#,
                "Shape at a.$one: unknown or hidden column 'name' in table 'countries'",
            ),
            (
                r#"{"$from":"countries","$on":{"country":"country"},"$one":"name"}"#,
                "Shape at shape.$one: unknown or hidden column 'name' in table 'countries'",
            ),
            (
                r#"{"a":{"$from":"countries","$on":{"country":"country"},"$rows":{"n":{"$count":true}}}}"#,
                "Shape at a[].n: aggregates need a set of rows (use $groupBy on the list)",
            ),
            (
                r#"{"a":{"$from":"countries","$on":{"country":"country"},"$one":"people","$filter":{"name":"x"}}}"#,
                "",
            ),
            (r#"{"$rows":"id","$filter":{"nothing":1}}"#, ""),
        ] {
            let found = result(shape);
            if mistake.is_empty() {
                assert!(found.starts_with("Shape at ") && found.contains("$filter: "), "{shape}: {found}");
            } else {
                assert_eq!(found, mistake, "{shape}");
            }
        }
    }

    /// Spec 6.8: a reader lists the shapes that use only columns its key sees, in every table they read.
    #[test]
    fn the_shapes_a_key_can_use() {
        let saved = |name: &str, table: Option<&str>, shape: &str| SavedShape {
            name: name.to_owned(),
            description: None,
            default: false,
            table: table.map(str::to_owned),
            shape: Json::parse(shape).unwrap(),
        };
        let link = r#"{"$rows":{"n":{"$from":"countries","$on":{"country":"country"},"$one":"people"}}}"#;
        let shapes = [
            saved("z ids", None, r#"{"$rows":"id"}"#),
            saved("balances", None, r#"{"$rows":"balance"}"#),
            saved("countries", Some("countries"), r#"{"$rows":"people"}"#),
            saved("linked", None, link),
            saved("towns", Some("towns"), r#"{"$rows":"id"}"#),
            saved("\u{1F600}", None, "{}"),
            saved("\u{FF5E}", None, "{}"),
        ];
        let names = |tables: &[(&str, Vec<Column>)]| usable(shapes.iter(), tables).into_iter().map(|s| s.name).collect::<Vec<_>>();
        let people = |with_balance: bool| {
            let mut columns = vec![column("id", Type::Int), column("country", Type::String)];
            if with_balance {
                columns.push(column("balance", Type::Decimal));
            }
            columns
        };
        let countries = |with_people: bool| {
            let mut columns = vec![column("country", Type::String)];
            if with_people {
                columns.push(column("people", Type::Int));
            }
            columns
        };
        // Every column: all but the shape of a table the file does not have, in the order of their names.
        let all = [("people", people(true)), ("countries", countries(true))];
        assert_eq!(names(&all), ["balances", "countries", "linked", "z ids", "\u{1F600}", "\u{FF5E}"]);
        // A key that does not see a column the shape's own table uses.
        assert_eq!(
            names(&[("people", people(false)), ("countries", countries(true))]),
            ["countries", "linked", "z ids", "\u{1F600}", "\u{FF5E}"]
        );
        // A key that does not see a column of the second table: not the shape that reads it, nor the one that links to it.
        assert_eq!(
            names(&[("people", people(true)), ("countries", countries(false))]),
            ["balances", "z ids", "\u{1F600}", "\u{FF5E}"]
        );
        // A shape with no table reads the first table, whatever its name: here the one with no id or balance.
        assert_eq!(
            names(&[("countries", countries(true)), ("people", people(true))]),
            ["countries", "linked", "\u{1F600}", "\u{FF5E}"]
        );
        assert!(names(&[]).is_empty());
    }

    #[test]
    fn xml_names_are_checked() {
        for name in ["item", "_a", "a.b-c_1", "A"] {
            assert!(xml_name(name), "{name}");
        }
        for name in ["", "1a", "-a", ".a", "a b", "é", "a:b"] {
            assert!(!xml_name(name), "{name}");
        }
    }
}
