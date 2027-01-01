//! A file written again with changes (docs/design/c-header-writing.md): the file's lock is held from the start, the
//! rows come as pieces of Arrow IPC streams and are kept until the end, and the core writes the new version then,
//! beside the file, and puts it in its place. Until then the file is as it was.

use jazmin::{AddFile, Column, Error, FileContent, Json, Link, SortKey, StoreFile, TableChanges, Update, Updating, Value};

use crate::appending::written;
use crate::create;
use crate::request::{flag, json, object, string, wrong};
use crate::shared::{self, items, named, names, Secrets};
use crate::values;
use crate::write::{Piece, RowsIn};
use crate::{invalid, ProgressCb};

const NAME: &str = "options_json";
const KNOWN: [&str; 20] = [
    "tables",
    "addTables",
    "removeTables",
    "renameTables",
    "links",
    "metadata",
    "note",
    "removeFiles",
    "package",
    "addShapes",
    "removeShapes",
    "grants",
    "revoke",
    "locks",
    "removeLocks",
    "codec",
    "level",
    "chunkRows",
    "chunkBytes",
    "compactIndexes",
];
const TABLE: [&str; 9] = ["delete", "set", "where", "keyColumns", "sortedBy", "indexes", "columns", "masks", "unmask"];

/// A table that rows may be given for.
struct Rows {
    name: String,
    /// The columns the rows are values of.
    columns: Vec<Column>,
    /// Whether the update adds the table: its rows are then at `at` in `Updater::added`. Else the table is the
    /// file's, and its changes are at `at` in `Update::tables`, or have no place there yet (`None`).
    added: bool,
    at: Option<usize>,
    insert: RowsIn,
    upsert: RowsIn,
}

/// An update that is being put together.
pub struct Updater {
    /// The file, open and locked. `None` once the update is done, or has failed.
    file: Option<Updating>,
    update: Update,
    tables: Vec<Rows>,
    /// The rows of the tables that are added, in the order of `Update::add_tables`.
    added: Vec<Vec<Vec<Value>>>,
    /// Set by jazmin_writer_on_progress; given to the core when the update is applied.
    progress: Option<ProgressCb>,
    finished: bool,
}

/// What one table's changes set, still as JSON: its values are made once the table's columns are known.
type Sets = Vec<(String, Json)>;

/// One table's changes, but for the values it sets.
fn table_changes(place: &str, given: Json) -> Result<(TableChanges, Sets), Error> {
    let (mut changes, mut sets) = (TableChanges::default(), Vec::new());
    let filter = |member: &str, value: Json| match value {
        Json::Object(_) => Ok(value),
        _ => Err(wrong(place, member, "a filter: a JSON object")),
    };
    for (member, value) in object(place, given, &TABLE)? {
        match member.as_str() {
            "delete" => changes.delete = Some(filter("delete", value)?),
            "set" => sets = named(&format!("{place}.set"), value, "values by column name")?,
            "where" => changes.set_where = Some(filter("where", value)?),
            "keyColumns" => changes.key_columns = names(&format!("{place}.keyColumns"), value, "column names")?,
            "sortedBy" => {
                let (plain, keys) = create::sorted_by(&format!("{place}.sortedBy"), value)?;
                changes.sorted_by = Some(if keys.is_empty() {
                    plain.into_iter().map(SortKey::new).collect()
                } else {
                    keys
                });
            }
            "indexes" => {
                let of = "lists of kinds of index by column name";
                for (n, (column, kinds)) in named(&format!("{place}.indexes"), value, of)?.into_iter().enumerate() {
                    let kinds = names(&format!("{place}.indexes[{n}]"), kinds, "kinds of index: \"sorted\", \"trigram\"")?;
                    changes.indexes.push((column, kinds));
                }
            }
            "columns" => {
                let (columns, indexes, masks) = create::columns(&format!("{place}.columns"), value)?;
                if !indexes.is_empty() || !masks.is_empty() {
                    return Err(invalid(format!("{place}.columns: an update takes indexes in indexes, and masks in masks")));
                }
                changes.columns = columns;
            }
            // A mask that is null is taken away.
            "masks" => {
                for (n, (column, mask)) in named(&format!("{place}.masks"), value, "masks by column name")?.into_iter().enumerate() {
                    match mask {
                        Json::Null => changes.unmask.push(column),
                        mask => changes.masks.push(shared::mask(&format!("{place}.masks[{n}]"), &column, mask)?),
                    }
                }
            }
            _ => changes.unmask.extend(names(&format!("{place}.unmask"), value, "column names")?),
        }
    }
    // The core says this with its own names for the two.
    if sets.is_empty() != changes.set_where.is_none() {
        return Err(invalid(format!(
            "{place}: set and where go together: the values to set, and a filter of the rows they are set in ({{}} for every row)"
        )));
    }
    Ok((changes, sets))
}

/// What the options ask for, and the values each table sets, by its place in `Update::tables`.
fn options(text: Option<&str>, secrets: Secrets) -> Result<(Update, Vec<Sets>), Error> {
    let (mut out, mut sets) = (Update::default(), Vec::new());
    let Some(text) = text else {
        return Ok((out, sets));
    };
    for (member, value) in object(NAME, json(NAME, text)?, &KNOWN)? {
        match member.as_str() {
            "tables" => {
                // A table's name is the caller's, and may be anything: the place has its number.
                for (n, (name, given)) in named("tables", value, "changes by table name")?.into_iter().enumerate() {
                    let (changes, set) = table_changes(&format!("tables[{n}]"), given)?;
                    out.tables.push((name, changes));
                    sets.push(set);
                }
            }
            "addTables" => {
                let given = items("addTables", value, "tables")?.into_iter().enumerate();
                out.add_tables = given
                    .map(|(n, given)| create::table(&format!("addTables[{n}]"), given))
                    .collect::<Result<_, _>>()?;
            }
            "removeTables" => out.remove_tables = names("removeTables", value, "table names")?,
            "renameTables" => {
                let of = "new names by the names the tables have";
                for (n, (from, to)) in named("renameTables", value, of)?.into_iter().enumerate() {
                    out.rename_tables.push((from, string("renameTables", &format!("[{n}]"), to)?));
                }
            }
            "links" => out.links = Some(Link::list_from_json(&value)?),
            "metadata" => match value {
                Json::Object(_) => out.metadata = Some(value),
                _ => return Err(wrong(NAME, "metadata", "a JSON object")),
            },
            "note" => match value {
                Json::String(note) => out.note = (!note.is_empty()).then_some(note),
                _ => return Err(wrong(NAME, "note", "a string (this version's note, spec 11.3)")),
            },
            "removeFiles" => out.remove_files = names("removeFiles", value, "stored paths")?,
            "package" => out.package = Some(shared::package(value)?),
            "addShapes" => out.add_shapes = shared::shapes("addShapes", value)?,
            "removeShapes" => out.remove_shapes = names("removeShapes", value, "names of saved shapes")?,
            "grants" => out.grants = shared::grants("grants", value, secrets)?,
            "revoke" => out.revoke = shared::secrets_named("revoke", value, secrets)?,
            "locks" => out.locks = shared::locks(value, secrets, true)?,
            "removeLocks" => out.remove_locks = names("removeLocks", value, "ids of locks")?,
            "compactIndexes" => out.compact_indexes = Some(flag(NAME, "compactIndexes", &value)?),
            _ => written(
                NAME,
                &member,
                &value,
                (&mut out.codec, &mut out.level, &mut out.chunk_rows, &mut out.chunk_bytes),
            )?,
        }
    }
    Ok((out, sets))
}

/// What an update or a compaction did to each table, as jazmin_writer_finish and jazmin_compact give it: one object
/// per table, in the file's order of tables.
pub(crate) fn updated_json(done: Vec<(String, jazmin::Updated)>) -> Json {
    let number = |n: u64| Json::Number(n.to_string());
    let tables = done.into_iter().map(|(name, table)| {
        Json::Object(vec![
            ("table".to_owned(), Json::String(name)),
            ("rowCount".to_owned(), number(table.row_count)),
            ("inserted".to_owned(), number(table.inserted)),
            ("updated".to_owned(), number(table.updated)),
            ("deleted".to_owned(), number(table.deleted)),
        ])
    });
    Json::Array(tables.collect())
}

/// The options for jazmin_compact: the file-wide options to write the new version with (a codec, a level, chunk
/// sizes, whether to make each index one piece, whether to regroup, and a `note` for the new version), with the key or
/// password that opens the file. A compaction makes no row or share changes, so those options (which an update takes)
/// are not accepted here.
pub(crate) fn compact_options(key: Option<&str>, password: Option<&str>, text: Option<&str>) -> Result<Update, Error> {
    const KNOWN: [&str; 7] = ["codec", "level", "chunkRows", "chunkBytes", "compactIndexes", "regroup", "note"];
    let mut out = Update {
        key: key.map(str::to_owned),
        password: password.map(str::to_owned),
        ..Update::default()
    };
    if let Some(text) = text {
        for (member, value) in object(NAME, json(NAME, text)?, &KNOWN)? {
            match member.as_str() {
                "compactIndexes" => out.compact_indexes = Some(flag(NAME, "compactIndexes", &value)?),
                // Stores each partition's rows together (a file shared with access keys), as the core's regroup does.
                "regroup" => out.regroup = flag(NAME, "regroup", &value)?,
                // The note for the new version 0 this compaction writes (spec 11.3); an empty note is left out.
                "note" => match value {
                    Json::String(note) => out.note = (!note.is_empty()).then_some(note),
                    _ => return Err(wrong(NAME, "note", "a string (this version's note, spec 11.3)")),
                },
                _ => written(
                    NAME,
                    &member,
                    &value,
                    (&mut out.codec, &mut out.level, &mut out.chunk_rows, &mut out.chunk_bytes),
                )?,
            }
        }
    }
    Ok(out)
}

impl Updater {
    /// Takes the file's lock and opens it. The options are read first: what is wrong with them is said before the
    /// lock is asked for, but for what only the file's tables can tell.
    pub fn open(path: &str, key: Option<&str>, password: Option<&str>, secrets: Secrets, text: Option<&str>) -> Result<Updater, Error> {
        let (mut update, sets) = options(text, secrets)?;
        let file = Updating::open(path, key, password)?;
        let mut tables = Vec::new();
        for table in file.tables() {
            // The rows, and the values that are set, have the fields the update gives the columns.
            let at = update.tables.iter().position(|(name, _)| name == table.name());
            let given = at.map_or(&[][..], |at| &update.tables[at].1.columns);
            let columns = jazmin::grown_columns(table.columns(), given)?;
            if let Some(at) = at {
                for (n, (name, given)) in sets[at].iter().enumerate() {
                    let place = format!("tables[{at}].set[{n}]");
                    let column = columns.iter().find(|column| column.name == *name);
                    let column = column.ok_or_else(|| invalid(format!("{place} is for a column the table has not")))?;
                    update.tables[at].1.set.push((name.clone(), values::value(&place, column, given, 0)?));
                }
            }
            tables.push(Rows {
                name: table.name().to_owned(),
                columns,
                added: false,
                at,
                insert: RowsIn::default(),
                upsert: RowsIn::default(),
            });
        }
        // Changes for a table the file has not are for the core to refuse.
        for (at, table) in update.add_tables.iter().enumerate() {
            tables.push(Rows {
                name: table.name.clone(),
                columns: table.columns.clone(),
                added: true,
                at: Some(at),
                insert: RowsIn::default(),
                upsert: RowsIn::default(),
            });
        }
        let added = vec![Vec::new(); update.add_tables.len()];
        Ok(Updater {
            file: Some(file),
            update,
            tables,
            added,
            progress: None,
            finished: false,
        })
    }

    /// Sets, or clears, the progress callback the update is applied with.
    pub fn on_progress(&mut self, progress: Option<ProgressCb>) {
        self.progress = progress;
    }

    /// Refuses when the update is done, or has failed.
    fn open_still(&self) -> Result<(), Error> {
        match (&self.file, self.finished) {
            (Some(_), _) => Ok(()),
            (None, true) => Err(invalid("The writer is finished: it takes nothing more")),
            (None, false) => Err(invalid("The writer failed earlier, and takes nothing more: free it")),
        }
    }

    /// Gives the update up after an error: the lock is given back, and the file is as it was.
    fn fail<T>(&mut self, error: Error) -> Result<T, Error> {
        self.file = None;
        self.update = Update::default();
        self.added = Vec::new();
        Err(error)
    }

    /// A piece of an Arrow IPC stream, or of CSV text, with rows for a table of the file, by the name it has now, or for one that the
    /// update adds: to insert, or in a table of the file to upsert by its changes' key columns.
    pub fn rows(&mut self, table: Option<&str>, how: &str, data: Piece) -> Result<(), Error> {
        self.open_still()?;
        // A table that is added, by its name; else a table of the file, by the name it has now, or by the one the
        // update gives it: so each can be given rows when one is added under the name another had.
        let renamed = |from: &str| self.update.rename_tables.iter().find(|(old, _)| old == from).map(|(_, to)| to.as_str());
        let at = match table {
            None => (!self.tables.is_empty()).then_some(0),
            Some(name) => (self.tables.iter().position(|table| table.added && table.name == name))
                .or_else(|| self.tables.iter().position(|table| !table.added && table.name == name))
                .or_else(|| self.tables.iter().position(|table| !table.added && renamed(&table.name) == Some(name))),
        };
        let found = at.map(|at| &mut self.tables[at]);
        let Some(rows) = found else {
            return Err(invalid("The file has no table of that name, and the update adds none"));
        };
        let upsert = match how {
            "insert" => false,
            "upsert" if !rows.added => true,
            "upsert" => return Err(invalid("how is \"insert\" for a table that the update adds")),
            _ => return Err(invalid("how is \"insert\" or \"upsert\"")),
        };
        let into = if rows.added {
            &mut self.added[rows.at.unwrap_or_default()]
        } else {
            // A table with no changes gets a place for them when rows are first given for it.
            let at = *rows.at.get_or_insert_with(|| {
                self.update.tables.push((rows.name.clone(), TableChanges::default()));
                self.update.tables.len() - 1
            });
            let changes = &mut self.update.tables[at].1;
            if upsert {
                &mut changes.upsert
            } else {
                &mut changes.insert
            }
        };
        let stream = if upsert { &mut rows.upsert } else { &mut rows.insert };
        let taken = stream.take(data, &rows.columns, &mut |row| {
            into.push(row);
            Ok(())
        });
        match taken {
            Ok(()) => Ok(()),
            Err(error) => self.fail(error),
        }
    }

    /// A file to store. It is kept until the end, and the core says then whether it can be stored.
    pub fn file(&mut self, file: StoreFile, data: &[u8], from: Option<&str>) -> Result<(), Error> {
        self.open_still()?;
        let content = match from {
            Some(from) => FileContent::Path(from.into()),
            None => FileContent::Bytes(data.to_vec()),
        };
        self.update.add_files.push(AddFile { file, content });
        Ok(())
    }

    /// Writes the new version, puts it in the file's place and gives the lock back. Gives what was done, table by
    /// table.
    pub fn finish(&mut self) -> Result<Json, Error> {
        self.open_still()?;
        let ended = self
            .tables
            .iter_mut()
            .try_for_each(|table| table.insert.end().and_then(|()| table.upsert.end()));
        if let Err(error) = ended {
            return self.fail(error);
        }
        let Some(file) = self.file.take() else {
            return Err(invalid("The writer takes nothing more"));
        };
        let file = match self.progress.take() {
            Some(progress) => file.on_progress(progress.into_fn()),
            None => file,
        };
        let mut added = std::mem::take(&mut self.added);
        let done = file.apply_with(&self.update, &mut |table, add| added[table].drain(..).try_for_each(&mut *add));
        // The rows are of no more use, whatever came of it.
        self.update = Update::default();
        let done = done?;
        self.finished = true;
        Ok(updated_json(done))
    }
}
