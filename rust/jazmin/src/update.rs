//! Updating a file (spec 11.1): its rows and metadata changed, written as a complete new version to a file beside it,
//! which then takes its place. Readers see the old version or the new one, never a mix. A table's changes are made as
//! the JavaScript and .NET libraries make them, so the three give the same rows in the same order.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::filter::Filter;
use crate::json::Json;
use crate::reader::{OpenOptions, Query, Reader, Table};
use crate::shape::KeyPart;
use crate::value::{Type, Value};
use crate::write_index::sort_order;
use crate::writer::{Codec, WriteOptions, WriteTable, Writer};

/// The rows of a sorted table whose sort columns `set` changes are held while the table is copied, to be written at
/// their new place: at most this many (the JavaScript library's sort budget). More need a sort through temporary
/// files, which the core does not have yet.
const MOVED_ROWS: u64 = 25_000;

/// The writer features the core keeps when it rewrites a file (spec 12): the reader features it writes itself.
const KEPT_FEATURES: [&str; 2] = ["index-deltas", "nested-columns"];

/// One table's changes. Rows are lists of values in the order of the table's columns.
#[derive(Debug, Clone, Default)]
pub struct TableChanges {
    /// Rows added after the table's rows, or in a sorted table at their place in its order.
    pub insert: Vec<Vec<Value>>,
    /// Rows that replace the row with the same values in `key_columns`, at that row's place (in a sorted table, at
    /// their place in its order), or are added when there is none. Of several with one key, the last is kept;
    /// rows of the file with a key already replaced are deleted.
    pub upsert: Vec<Vec<Value>>,
    /// The columns whose values identify a row for `upsert`.
    pub key_columns: Vec<String>,
    /// The rows to delete: a filter (spec 9).
    pub delete: Option<Json>,
    /// Columns set to a value in the rows `set_where` matches.
    pub set: Vec<(String, Value)>,
    /// The rows `set` changes: a filter (spec 9); an empty object for every row. Given with `set`.
    pub set_where: Option<Json>,
}

/// A file's update: each table's changes, its metadata, and how the new version is written.
#[derive(Debug, Clone, Default)]
pub struct Update {
    /// The changes of each table, by its name (`""` for the single unnamed table of a file). Tables not named are
    /// copied as they are.
    pub tables: Vec<(String, TableChanges)>,
    /// Members that replace the metadata's, or are added to it; a member set to null stays, as null.
    pub metadata: Option<Json>,
    /// The file's key, or its password: the new version is encrypted with it again (a password with the file's
    /// rounds and a new salt).
    pub key: Option<String>,
    pub password: Option<String>,
    /// How the new version is compressed and cut into chunks: as for a new file when not given.
    pub codec: Option<Codec>,
    pub level: Option<u8>,
    pub chunk_rows: Option<usize>,
    pub chunk_bytes: Option<usize>,
}

/// What an update did to a table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Updated {
    /// The rows of the table afterwards.
    pub row_count: u64,
    /// Rows added: inserted, and upserted with a key the table did not have.
    pub inserted: u64,
    /// Rows replaced by an upserted row, and rows `set` changed.
    pub updated: u64,
    /// Rows deleted, and rows with a key already replaced by an upsert.
    pub deleted: u64,
}

/// Updates the file at `path` (spec 11.1) and gives what was done to each table, in the file's order of tables.
/// The new version is written beside the file and takes its place only when it is complete; if anything fails,
/// the file is left as it was. Indexes, the sort order, column descriptions and metadata carry over.
///
/// Not yet in the core: files shared with access keys, files with stored files, document settings or saved shapes,
/// tables with other text orders (spec 6.7), and files with writer features the core does not keep (spec 12). Such
/// files are refused ([`Error::Unsupported`]), not rewritten without what the core cannot write.
pub fn update(path: impl AsRef<Path>, update: &Update) -> Result<Vec<(String, Updated)>> {
    Updating::open(path, update.key.as_deref(), update.password.as_deref())?.apply(update)
}

/// A file opened to be updated, in two steps: [`Updating::open`], then [`Updating::apply`]. Between them its
/// tables and their columns are known, which a binding needs to turn its own values into rows; the file is opened,
/// and a password's key derived, once. [`update`] does both.
pub struct Updating {
    path: PathBuf,
    reader: Reader,
    tables: Vec<Table>,
    key: Option<String>,
    password: Option<String>,
}

impl Updating {
    /// Opens the file at `path` with its key or its password (or neither), and refuses it if the core cannot write
    /// it again (see [`update`]).
    pub fn open(path: impl AsRef<Path>, key: Option<&str>, password: Option<&str>) -> Result<Updating> {
        let options = match (key, password) {
            (Some(_), Some(_)) => return Err(invalid("Give the file's key or its password, not both")),
            (Some(key), None) => OpenOptions::key(key),
            (None, Some(password)) => OpenOptions::password(password),
            (None, None) => OpenOptions::default(),
        };
        let path = path.as_ref().to_path_buf();
        let reader = Reader::open_path_with(&path, &options)?;
        refuse_what_is_not_kept(&reader)?;
        let names: Vec<String> = reader.tables().into_iter().map(str::to_owned).collect();
        let tables = names.iter().map(|name| reader.table(Some(name))).collect::<Result<Vec<Table>>>()?;
        for table in &tables {
            if table.has_text_order() {
                return Err(unsupported(format!(
                    "{}: its order compares text in other ways (spec 6.7), which the core does not write yet",
                    table_place(table.name())
                )));
            }
        }
        Ok(Updating {
            path,
            reader,
            tables,
            key: key.map(str::to_owned),
            password: password.map(str::to_owned),
        })
    }

    /// The file's tables, in its order: each gives its name (`""` for the single table of a file whose table has
    /// none) and its columns.
    pub fn tables(&self) -> &[Table] {
        &self.tables
    }

    /// Makes the changes and puts the new version in the file's place, as [`update`] does. It is written with the
    /// key or the password the file was opened with: `update.key` and `update.password` are not read here.
    pub fn apply(self, update: &Update) -> Result<Vec<(String, Updated)>> {
        let Updating {
            path,
            reader,
            tables,
            key,
            password,
        } = self;
        let path = path.as_path();
        let names: Vec<String> = tables.iter().map(|table| table.name().to_owned()).collect();
        apply(path, reader, tables, &names, key, password, update)
    }
}

fn apply(
    path: &Path,
    reader: Reader,
    tables: Vec<Table>,
    names: &[String],
    key: Option<String>,
    password: Option<String>,
    update: &Update,
) -> Result<Vec<(String, Updated)>> {
    let mut plans: Vec<Option<Plan>> = (0..tables.len()).map(|_| None).collect();
    for (name, changes) in &update.tables {
        let at = names
            .iter()
            .position(|known| known == name)
            .ok_or_else(|| invalid(format!("The file has no table '{name}'")))?;
        if plans[at].is_some() {
            return Err(invalid(format!("{}: its changes are given twice", table_place(name))));
        }
        plans[at] = Some(Plan::new(&tables[at], changes)?);
    }

    let mut write = WriteOptions {
        metadata: merged_metadata(reader.metadata(), update.metadata.as_ref())?,
        key,
        password,
        kdf_iterations: reader.password_iterations().unwrap_or(600_000),
        ..WriteOptions::default()
    };
    if let Some(codec) = update.codec {
        write.codec = codec;
    }
    if let Some(level) = update.level {
        write.level = level;
    }
    if let Some(rows) = update.chunk_rows {
        write.chunk_rows = rows;
    }
    if let Some(bytes) = update.chunk_bytes {
        write.chunk_bytes = bytes;
    }
    let definitions: Vec<WriteTable> = tables
        .iter()
        .map(|table| WriteTable {
            name: table.name().to_owned(),
            columns: table.columns().to_vec(),
            indexes: table.indexes(),
            sorted_by: table.sorted_by().to_vec(),
            ..WriteTable::default()
        })
        .collect();
    // A file of one unnamed table is written as it was; named tables keep their names.
    let named = definitions.len() > 1 || definitions.iter().any(|table| !table.name.is_empty());

    let temp = temp_path(path)?;
    // A new file only: one of that name that is there already is not ours to overwrite, or to remove on an error.
    let file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
    let done = (|| -> Result<Vec<(String, Updated)>> {
        let out = BufWriter::new(file);
        let mut writer = if named {
            Writer::with_tables(out, definitions, &write)?
        } else {
            let table = definitions.into_iter().next().expect("a file has a table");
            write.indexes = table.indexes;
            write.sorted_by = table.sorted_by;
            Writer::new(out, table.columns, &write)?
        };
        let mut done = Vec::with_capacity(tables.len());
        for (n, table) in tables.iter().enumerate() {
            if n > 0 {
                writer.start_table(table.name())?;
            }
            let updated = match &plans[n] {
                Some(plan) => plan.write(table, &mut writer)?,
                None => {
                    let mut copied = Updated::default();
                    each_row(table, &Query::default(), |row| {
                        writer.write_row(row)?;
                        copied.row_count += 1;
                        Ok(())
                    })?;
                    copied
                }
            };
            done.push((table.name().to_owned(), updated));
        }
        let out = writer.finish()?;
        out.into_inner().map_err(|error| Error::Io(error.into_error()))?.sync_all()?;
        Ok(done)
    })();
    // The reader's tables are let go before the file is replaced: on Windows an open file is not replaced.
    drop(tables);
    drop(reader);
    match done {
        Ok(done) => {
            if let Err(error) = replace_file(&temp, path) {
                let _ = fs::remove_file(&temp);
                return Err(error);
            }
            Ok(done)
        }
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(error)
        }
    }
}

/// Refuses a file with what this version cannot write again: its rewrite would leave it out.
fn refuse_what_is_not_kept(reader: &Reader) -> Result<()> {
    if reader.is_shared() {
        return Err(unsupported(
            "The file is shared with access keys: updating such a file is not in the core yet (the JavaScript and .NET libraries do it)",
        ));
    }
    if let Some(feature) = not_kept(reader.writer_features()) {
        return Err(unsupported(format!(
            "The file has the writer feature '{feature}' (spec 12), which the core does not keep when it rewrites a file"
        )));
    }
    let kept = |what: &str| unsupported(format!("The file has {what}: the core does not carry them over in an update yet"));
    if !reader.files()?.is_empty() {
        return Err(kept("stored files"));
    }
    if reader.package()?.is_some() {
        return Err(kept("document settings"));
    }
    if !reader.shapes()?.is_empty() {
        return Err(kept("saved export shapes"));
    }
    Ok(())
}

/// The first of a file's writer features that the core does not keep (spec 12: it must not modify such a file).
pub(crate) fn not_kept(features: &[String]) -> Option<&str> {
    features.iter().map(String::as_str).find(|feature| !KEPT_FEATURES.contains(feature))
}

/// The metadata afterwards: the file's, with the members given replacing or added to its own.
pub(crate) fn merged_metadata(file: &Json, given: Option<&Json>) -> Result<Option<Json>> {
    let Some(given) = given else {
        return Ok(match file {
            Json::Object(members) if members.is_empty() => None,
            other => Some(other.clone()),
        });
    };
    let Json::Object(more) = given else {
        return Err(invalid("metadata is an object of members, merged into the file's"));
    };
    let mut members = match file {
        Json::Object(members) => members.clone(),
        _ => Vec::new(),
    };
    for (name, value) in more {
        match members.iter_mut().find(|(known, _)| known == name) {
            Some((_, old)) => *old = value.clone(),
            None => members.push((name.clone(), value.clone())),
        }
    }
    Ok(Some(Json::Object(members)))
}

/// One table's changes, checked against its columns before anything is read.
struct Plan<'a> {
    changes: &'a TableChanges,
    keys: Vec<usize>,
    set: Vec<(usize, Value)>,
    matches: Option<Filter>,
    deletes: Option<Filter>,
    sort: Vec<usize>,
    /// `set` changes a sort column: the rows it changes move to their new place.
    moves: bool,
}

impl<'a> Plan<'a> {
    fn new(table: &Table, changes: &'a TableChanges) -> Result<Plan<'a>> {
        let place = table_place(table.name());
        let columns = table.columns();
        let at = |name: &str, what: &str| {
            columns
                .iter()
                .position(|column| column.name == name)
                .ok_or_else(|| invalid(format!("{place}: {what}: unknown column '{name}'")))
        };
        if !changes.upsert.is_empty() && changes.key_columns.is_empty() {
            return Err(invalid(format!("{place}: upsert needs key_columns, the columns that identify a row")));
        }
        let mut keys = Vec::with_capacity(changes.key_columns.len());
        for name in &changes.key_columns {
            let key = at(name, "key_columns")?;
            if matches!(columns[key].column_type, Type::Binary | Type::Json | Type::List | Type::Object) {
                return Err(invalid(format!(
                    "{place}: key_columns: a {} column does not identify a row in the core",
                    columns[key].column_type.name()
                )));
            }
            keys.push(key);
        }
        if changes.set.is_empty() != changes.set_where.is_none() {
            return Err(invalid(format!(
                "{place}: set and set_where go together: the columns set, and a filter of the rows they are set in (an empty object for every row)"
            )));
        }
        let mut set = Vec::with_capacity(changes.set.len());
        for (name, value) in &changes.set {
            let column = at(name, "set")?;
            crate::writer::check(&columns[column], value).map_err(|error| invalid(format!("{place}: set: {}", message(error))))?;
            set.push((column, value.clone()));
        }
        for row in changes.insert.iter().chain(&changes.upsert) {
            if row.len() != columns.len() {
                return Err(invalid(format!(
                    "{place}: a row has {} values and the table {} columns",
                    row.len(),
                    columns.len()
                )));
            }
        }
        let matches = changes.set_where.as_ref().map(|filter| Filter::compile(filter, columns)).transpose()?;
        let deletes = changes.delete.as_ref().map(|filter| Filter::compile(filter, columns)).transpose()?;
        let sort = table.sorted_by().iter().map(|name| at(name, "sorted_by")).collect::<Result<Vec<usize>>>()?;
        let moves = set.iter().any(|(column, _)| sort.contains(column));
        Ok(Plan {
            changes,
            keys,
            set,
            matches,
            deletes,
            sort,
            moves,
        })
    }

    fn key_of(&self, row: &[Value]) -> Vec<KeyPart> {
        self.keys.iter().map(|at| KeyPart::of(&row[*at])).collect()
    }

    fn compare(&self, a: &[Value], b: &[Value]) -> Ordering {
        self.sort
            .iter()
            .map(|at| sort_order(&a[*at], &b[*at]))
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    }

    fn changed(&self, mut row: Vec<Value>, updated: &mut u64) -> Vec<Value> {
        if self.matches.as_ref().is_some_and(|filter| filter.matches(|i| &row[i])) {
            *updated += 1;
            for (column, value) in &self.set {
                row[*column] = value.clone();
            }
        }
        row
    }

    /// Writes the table's rows with the changes made, as the JavaScript library writes them.
    fn write<W: std::io::Write>(&self, table: &Table, writer: &mut Writer<W>) -> Result<Updated> {
        let mut done = Updated::default();
        // The upserted rows by key: the last of each key is kept, in the order the keys first came.
        let mut pending: Vec<(Vec<Value>, bool)> = Vec::new();
        let mut by_key: HashMap<Vec<KeyPart>, usize> = HashMap::new();
        for row in &self.changes.upsert {
            match by_key.get(&self.key_of(row)) {
                Some(&at) => pending[at].0 = row.clone(),
                None => {
                    by_key.insert(self.key_of(row), pending.len());
                    pending.push((row.clone(), false));
                }
            }
        }
        let deleted = |row: &[Value]| self.deletes.as_ref().is_some_and(|filter| filter.matches(|i| &row[i]));
        let written = writer.row_count();
        if self.sort.is_empty() {
            each_row(table, &Query::default(), |row| {
                let hit = if by_key.is_empty() { None } else { by_key.get(&self.key_of(&row)).copied() };
                match hit {
                    Some(at) if !pending[at].1 => {
                        pending[at].1 = true;
                        done.updated += 1;
                        writer.write_row(pending[at].0.clone())
                    }
                    Some(_) => {
                        done.deleted += 1;
                        Ok(())
                    }
                    None if deleted(&row) => {
                        done.deleted += 1;
                        Ok(())
                    }
                    None => writer.write_row(self.changed(row, &mut done.updated)),
                }
            })?;
            for row in &self.changes.insert {
                writer.write_row(row.clone())?;
            }
            for (row, matched) in &pending {
                if !matched {
                    writer.write_row(row.clone())?;
                }
            }
        } else {
            // A sorted table: rows given, and rows whose sort columns are set, are merged in at their place in the
            // order, after the rows of the file equal to them.
            let mut moved: Vec<Vec<Value>> = Vec::new();
            let matches = self.matches.as_ref();
            if self.moves {
                let filter = self
                    .changes
                    .set_where
                    .as_ref()
                    .filter(|filter| !matches!(filter, Json::Object(m) if m.is_empty()));
                let count = table.count(filter)?;
                if count > MOVED_ROWS {
                    return Err(unsupported(format!(
                        "{}: set changes the sort columns of {count} rows; the core moves at most {MOVED_ROWS} (more need a sort through temporary files, not in the core yet)",
                        table_place(table.name())
                    )));
                }
                let query = Query {
                    filter: filter.cloned(),
                    ..Query::default()
                };
                each_row(table, &query, |row| {
                    let upserted = !by_key.is_empty() && by_key.contains_key(&self.key_of(&row));
                    if !upserted && !deleted(&row) {
                        let mut row = row;
                        for (column, value) in &self.set {
                            row[*column] = value.clone();
                        }
                        moved.push(row);
                    }
                    Ok(())
                })?;
            }
            let mut incoming: Vec<Vec<Value>> = self.changes.insert.clone();
            incoming.extend(pending.iter().map(|(row, _)| row.clone()));
            incoming.append(&mut moved);
            let moving = incoming.len() - self.changes.insert.len() - pending.len();
            // A stable sort: rows equal in the order keep the order they were given in.
            incoming.sort_by(|a, b| self.compare(a, b));
            let mut incoming = incoming.into_iter().peekable();
            let mut taken_out = 0;
            each_row(table, &Query::default(), |row| {
                while let Some(next) = incoming.next_if(|next| self.compare(next, &row) == Ordering::Less) {
                    writer.write_row(next)?;
                }
                let hit = if by_key.is_empty() { None } else { by_key.get(&self.key_of(&row)).copied() };
                if let Some(at) = hit {
                    if pending[at].1 {
                        done.deleted += 1; // rows of one key collapse into the single upserted row
                    } else {
                        done.updated += 1;
                    }
                    pending[at].1 = true;
                    Ok(())
                } else if deleted(&row) {
                    done.deleted += 1;
                    Ok(())
                } else if self.moves && matches.is_some_and(|filter| filter.matches(|i| &row[i])) {
                    done.updated += 1; // written at its new place, with the rows given
                    taken_out += 1;
                    Ok(())
                } else {
                    writer.write_row(self.changed(row, &mut done.updated))
                }
            })?;
            for row in incoming {
                writer.write_row(row)?;
            }
            // Every row taken out was one gathered, or a row would be lost or written twice.
            if taken_out != moving {
                return Err(Error::Format(format!(
                    "{}: {moving} rows to move were found, and {taken_out} taken out: the file was left as it was",
                    table_place(table.name())
                )));
            }
        }
        done.inserted = self.changes.insert.len() as u64 + pending.iter().filter(|(_, matched)| !matched).count() as u64;
        done.row_count = writer.row_count() - written;
        Ok(done)
    }
}

/// Gives each row a query selects, a chunk at a time, to `each`, which may stop the rows with an error.
fn each_row(table: &Table, query: &Query, mut each: impl FnMut(Vec<Value>) -> Result<()>) -> Result<()> {
    let mut cursor = table.cursor(query)?;
    while let Some(rows) = table.next_rows(&mut cursor)? {
        for row in rows {
            each(row)?;
        }
    }
    Ok(())
}

/// A file beside `path` for the new version: in the same folder, so that it can take the file's place.
fn temp_path(path: &Path) -> Result<PathBuf> {
    let random: [u8; 6] = crate::crypto::random_bytes()?;
    let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let mut name = path.file_name().ok_or_else(|| invalid("The path names no file"))?.to_os_string();
    name.push(format!(".{hex}.tmp"));
    Ok(path.with_file_name(name))
}

/// Puts `temp` in the place of `path` in one step, with the file's permissions: readers never see half a file.
fn replace_file(temp: &Path, path: &Path) -> Result<()> {
    fs::set_permissions(temp, fs::metadata(path)?.permissions())?;
    match fs::rename(temp, path) {
        Ok(()) => Ok(()),
        // Windows refuses to replace a file another program has open, unless that program allows it to be renamed:
        // the open file is moved aside, and the new version takes its place (spec 11.1, W-1).
        Err(error) if cfg!(windows) && error.kind() == std::io::ErrorKind::PermissionDenied => {
            let random: [u8; 6] = crate::crypto::random_bytes()?;
            let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
            let mut name = path.file_name().unwrap_or_default().to_os_string();
            name.push(format!(".{hex}.old"));
            let aside = path.with_file_name(name);
            fs::rename(path, &aside).map_err(|_| {
                Error::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "Cannot replace {}: another program has it open and does not allow it to be renamed",
                        path.display()
                    ),
                ))
            })?;
            if let Err(error) = fs::rename(temp, path) {
                let _ = fs::rename(&aside, path);
                return Err(error.into());
            }
            // The old version goes once its readers close it; a leftover is harmless.
            let _ = fs::remove_file(&aside);
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn table_place(name: &str) -> String {
    if name.is_empty() {
        "The table".to_owned()
    } else {
        format!("Table '{name}'")
    }
}

fn message(error: Error) -> String {
    match error {
        Error::Validation(text) | Error::Format(text) | Error::Unsupported(text) | Error::Key(text) => text,
        other => other.to_string(),
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::Unsupported(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reader features the core writes are kept; every other writer feature makes it refuse the file.
    #[test]
    fn writer_features_the_core_does_not_keep() {
        let features = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<String>>();
        assert_eq!(not_kept(&features(&[])), None);
        assert_eq!(not_kept(&features(&["index-deltas", "nested-columns"])), None);
        assert_eq!(not_kept(&features(&["nested-columns", "edit-limits"])), Some("edit-limits"));
        assert_eq!(not_kept(&features(&["file-locks"])), Some("file-locks"));
        assert_eq!(not_kept(&features(&["masked-columns", "index-deltas"])), Some("masked-columns"));
        assert_eq!(not_kept(&features(&["zstd"])), Some("zstd"));
    }

    /// The metadata given is merged into the file's: members replaced in their place, new ones added at the end.
    #[test]
    fn metadata_is_merged() {
        let json = |text: &str| Json::parse(text).unwrap();
        let merged = |file: &str, given: Option<&str>| format!("{:?}", merged_metadata(&json(file), given.map(json).as_ref()).unwrap());
        assert_eq!(merged("{}", None), "None");
        assert_eq!(
            merged(r#"{"a":1,"b":2}"#, Some(r#"{"b":null,"c":3}"#)),
            format!("{:?}", Some(json(r#"{"a":1,"b":null,"c":3}"#)))
        );
        assert_eq!(merged(r#"{"a":1}"#, None), format!("{:?}", Some(json(r#"{"a":1}"#))));
        assert!(matches!(merged_metadata(&json("{}"), Some(&json("[1]"))), Err(Error::Validation(_))));
    }
}
