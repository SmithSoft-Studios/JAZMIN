//! The options of a new file, as JSON text, made into what the core's writer takes. As in `request`, a member that is
//! not known is refused by its name, and no message repeats a value: it may be a secret that was put there by mistake.

use jazmin::{Codec, Column, Error, Index, Json, Link, SortKey, Type, WriteOptions, WriteTable};

use crate::invalid;
use crate::request::{flag, json, object, string, whole, wrong};

const NAME: &str = "options_json";

/// The options there are. Those of `LATER` are in the design (docs/design/c-header-writing.md) and not built yet.
const KNOWN: [&str; 16] = [
    "columns",
    "tables",
    "sortedBy",
    "metadata",
    "links",
    "codec",
    "level",
    "chunkRows",
    "chunkBytes",
    "kdfIterations",
    "compactIndexes",
    "access",
    "locks",
    "package",
    "shapes",
    "regroup",
];
const LATER: [&str; 5] = ["access", "locks", "package", "shapes", "regroup"];

/// What `jazmin_create` was asked for.
pub struct Create {
    /// Whether the tables have names: `tables` was given, not `columns`.
    pub named: bool,
    pub tables: Vec<WriteTable>,
    pub options: WriteOptions,
}

/// The items of a member that is a list.
fn items(place: &str, value: Json, of: &str) -> Result<Vec<Json>, Error> {
    match value {
        Json::Array(items) => Ok(items),
        _ => Err(invalid(format!("{place} is not a list of {of}"))),
    }
}

/// A column, and the kinds of index that its `index` asks for. Lists and objects are nested 64 levels at most: the
/// core says so, and this does not go further into what was given before it can.
fn column(place: &str, given: Json, is_item: bool, depth: usize) -> Result<(Column, Vec<String>), Error> {
    if depth > 65 {
        return Err(invalid("Lists and objects are nested more than 64 levels deep"));
    }
    let mut column = Column {
        name: if is_item { "item".into() } else { String::new() },
        column_type: Type::Int,
        nullable: true,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    };
    let (mut named, mut typed, mut kinds) = (false, false, Vec::new());
    let known = ["name", "type", "nullable", "description", "attributes", "item", "fields", "index"];
    for (member, value) in object(place, given, &known)? {
        match member.as_str() {
            "name" => {
                column.name = string(place, "name", value)?;
                named = true;
            }
            "type" => {
                let name = string(place, "type", value)?;
                let types = [
                    Type::Bool,
                    Type::Int,
                    Type::Float,
                    Type::Decimal,
                    Type::String,
                    Type::DateTime,
                    Type::Binary,
                    Type::Json,
                    Type::List,
                    Type::Object,
                ];
                let found = types.into_iter().find(|known| known.name() == name);
                column.column_type = found.ok_or_else(|| {
                    wrong(
                        place,
                        "type",
                        "a column type: bool, int, float, decimal, string, datetime, binary, json, list or object",
                    )
                })?;
                typed = true;
            }
            "nullable" => column.nullable = flag(place, "nullable", &value)?,
            "description" => column.description = Some(string(place, "description", value)?),
            "attributes" => column.attributes = Some(value),
            // Whether they are where they may be (a list's item, an object's fields) is for the core to say.
            "item" => column.item = Some(Box::new(self::column(&format!("{place}.item"), value, true, depth + 1)?.0)),
            "fields" => {
                for (n, field) in items(&format!("{place}.fields"), value, "columns")?.into_iter().enumerate() {
                    column.fields.push(self::column(&format!("{place}.fields[{n}]"), field, false, depth + 1)?.0);
                }
            }
            _ => {
                for kind in items(&format!("{place}.index"), value, "kinds of index: \"sorted\", \"trigram\"")? {
                    kinds.push(string(place, "index", kind)?);
                }
            }
        }
    }
    if !named && !is_item {
        return Err(invalid(format!("{place} needs a name")));
    }
    if !typed {
        return Err(invalid(format!("{place} needs a type")));
    }
    if depth > 0 && !kinds.is_empty() {
        return Err(invalid(format!("{place}: an index is on a column of the table, not on what is inside one")));
    }
    Ok((column, kinds))
}

/// A table's columns, and the indexes they ask for.
fn columns(place: &str, value: Json) -> Result<(Vec<Column>, Vec<Index>), Error> {
    let (mut columns, mut indexes) = (Vec::new(), Vec::new());
    for (n, given) in items(place, value, "columns")?.into_iter().enumerate() {
        let (column, kinds) = column(&format!("{place}[{n}]"), given, false, 0)?;
        indexes.extend(kinds.into_iter().map(|kind| Index {
            column: column.name.clone(),
            kind,
        }));
        columns.push(column);
    }
    Ok((columns, indexes))
}

/// The order the rows come in: column names, or keys `{"column", "nocase", "natural"}` (spec 6.7). Gives the core's
/// `sorted_by` when every key is plain, else its `sort`.
fn sorted_by(place: &str, value: Json) -> Result<(Vec<String>, Vec<SortKey>), Error> {
    let mut keys = Vec::new();
    for (n, entry) in items(place, value, "column names, or of {\"column\", \"nocase\", \"natural\"}")?
        .into_iter()
        .enumerate()
    {
        if let Json::String(name) = entry {
            keys.push(SortKey::new(name));
            continue;
        }
        let place = format!("{place}[{n}]");
        let mut key = SortKey::new(String::new());
        let mut column = false;
        for (member, value) in object(&place, entry, &["column", "nocase", "natural"])? {
            match member.as_str() {
                "column" => {
                    key.column = string(&place, "column", value)?;
                    column = true;
                }
                "nocase" => key.nocase = flag(&place, "nocase", &value)?,
                _ => key.natural = flag(&place, "natural", &value)?,
            }
        }
        if !column {
            return Err(invalid(format!("{place} needs its column")));
        }
        keys.push(key);
    }
    Ok(if keys.iter().all(|key| !key.nocase && !key.natural) {
        (keys.into_iter().map(|key| key.column).collect(), Vec::new())
    } else {
        (Vec::new(), keys)
    })
}

fn table(place: &str, given: Json) -> Result<WriteTable, Error> {
    let mut table = WriteTable::default();
    let mut has_columns = false;
    for (member, value) in object(place, given, &["name", "columns", "sortedBy"])? {
        match member.as_str() {
            "name" => table.name = string(place, "name", value)?,
            "columns" => {
                (table.columns, table.indexes) = columns(&format!("{place}.columns"), value)?;
                has_columns = true;
            }
            _ => (table.sorted_by, table.sort) = sorted_by(&format!("{place}.sortedBy"), value)?,
        }
    }
    if !has_columns {
        return Err(invalid(format!("{place} needs its columns")));
    }
    Ok(table)
}

/// A whole number that fits where it goes.
fn sized<T: TryFrom<u64>>(member: &str, value: &Json, wanted: &str) -> Result<T, Error> {
    T::try_from(whole(NAME, member, value)?).map_err(|_| wrong(NAME, member, wanted))
}

pub fn create_options(key: Option<&str>, password: Option<&str>, options: &str) -> Result<Create, Error> {
    let mut out = WriteOptions {
        key: key.map(str::to_owned),
        password: password.map(str::to_owned),
        ..WriteOptions::default()
    };
    let (mut one, mut tables) = (None, None);
    for (member, value) in object(NAME, json(NAME, options)?, &KNOWN)? {
        match member.as_str() {
            "columns" => one = Some(columns("columns", value)?),
            "tables" => {
                let given = items("tables", value, "tables")?.into_iter().enumerate();
                tables = Some(given.map(|(n, given)| table(&format!("tables[{n}]"), given)).collect::<Result<Vec<_>, _>>()?);
            }
            "sortedBy" => (out.sorted_by, out.sort) = sorted_by("sortedBy", value)?,
            "metadata" => match value {
                Json::Object(_) => out.metadata = Some(value),
                _ => return Err(wrong(NAME, "metadata", "a JSON object")),
            },
            "links" => out.links = Some(Link::list_from_json(&value)?),
            "codec" => {
                out.codec = match value.as_str() {
                    Some("deflate") => Codec::Deflate,
                    Some("none") => Codec::None,
                    _ => return Err(wrong(NAME, "codec", "\"deflate\" or \"none\"")),
                }
            }
            "level" => {
                out.level = sized::<u8>("level", &value, "0 (fastest) to 10 (smallest)")?;
                if out.level > 10 {
                    return Err(wrong(NAME, "level", "0 (fastest) to 10 (smallest)"));
                }
            }
            "chunkRows" => {
                out.chunk_rows = sized("chunkRows", &value, "a whole number from 1")?;
                if out.chunk_rows == 0 {
                    return Err(wrong(NAME, "chunkRows", "a whole number from 1"));
                }
            }
            "chunkBytes" => out.chunk_bytes = sized("chunkBytes", &value, "a whole number from 0")?,
            "kdfIterations" => out.kdf_iterations = sized("kdfIterations", &value, "a whole number from 1000 to 10000000")?,
            "compactIndexes" => out.compact_indexes = flag(NAME, "compactIndexes", &value)?,
            later => {
                debug_assert!(LATER.contains(&later));
                return Err(Error::Unsupported(format!("{NAME}: '{later}' is not written through this interface yet")));
            }
        }
    }
    match (one, tables) {
        (Some(_), Some(_)) => Err(invalid(
            "options_json has columns and tables: give columns for one table with no name, or tables",
        )),
        (None, None) => Err(invalid("options_json needs columns, or tables")),
        (Some((columns, indexes)), None) => {
            out.indexes = indexes;
            let table = WriteTable {
                columns,
                ..WriteTable::default()
            };
            Ok(Create {
                named: false,
                tables: vec![table],
                options: out,
            })
        }
        (None, Some(tables)) => Ok(Create {
            named: true,
            tables,
            options: out,
        }),
    }
}
