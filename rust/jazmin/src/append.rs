//! Appending to a file (spec 11.2): rows added after the file's last trailer, rows deleted by listing their ids, and
//! rows upserted by key (the old rows deleted, the new ones added), without changing a byte of the file before it
//! but the preamble's flags. A reader that opened the file earlier keeps reading the version it opened. The rows are
//! chosen as the JavaScript and .NET libraries choose them, so the three leave the same rows.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{Error, Result};
use crate::json::Json;
use crate::reader::{OpenOptions, Query, Reader, Table};
use crate::shape::KeyPart;
use crate::update::{merged_metadata, not_kept};
use crate::value::{Type, Value};
use crate::write_index::sort_order;
use crate::writer::{check, AppendEnd, Codec, Continued, WriteOptions, WriteTable, Writer};

/// The preamble's flags (spec 4.1): where they are, and the one an append sets before it writes anything else.
const FLAGS_OFFSET: u64 = 4;
const FLAG_APPENDED: u16 = 8;

/// What to append to one table of a file.
#[derive(Debug, Clone, Default)]
pub struct Append {
    /// The table: its name, or the first table when `None`.
    pub table: Option<String>,
    /// Rows added after the table's rows: lists of values in the order of its columns. In a sorted table they are
    /// put in its order, and must come at or after its last row.
    pub insert: Vec<Vec<Value>>,
    /// Rows that replace the rows with the same values in `key_columns`, which are deleted, or are added when there
    /// are none. Of several with one key, the last is kept. They are added after `insert`'s rows.
    pub upsert: Vec<Vec<Value>>,
    /// The columns whose values identify a row for `upsert`.
    pub key_columns: Vec<String>,
    /// The rows to delete: a filter (spec 9).
    pub delete: Option<Json>,
    /// Members that replace the metadata's, or are added to it.
    pub metadata: Option<Json>,
    /// The file's key, or its password: the new sections are encrypted with the file's keys.
    pub key: Option<String>,
    pub password: Option<String>,
    /// How the new chunks are compressed and cut: as for a new file when not given.
    pub codec: Option<Codec>,
    pub level: Option<u8>,
    pub chunk_rows: Option<usize>,
    pub chunk_bytes: Option<usize>,
}

/// What an append did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Appended {
    /// The table's rows afterwards, deleted rows left out.
    pub row_count: u64,
    /// Rows added: inserted, and upserted with a key the table did not have.
    pub inserted: u64,
    /// Keys whose rows an upserted row replaced.
    pub updated: u64,
    /// Rows the delete filter deleted.
    pub deleted: u64,
    /// The file's appends since it was last written whole, this one included.
    pub append_count: u64,
    /// The table's deleted rows, which stay in the file until it is written again whole.
    pub deleted_row_count: u64,
}

/// Appends to the file at `path` (spec 11.2) and gives what was done. One writer at a time: the file `<path>.lock` is
/// held while it works, and an append finds it there if another writer is at work. If anything fails, the file is as
/// it was.
///
/// Not yet in the core: files shared with access keys, tables with other text orders (spec 6.7), files with writer
/// features the core does not keep (spec 12), new columns or fields, and stored files added or removed. Such
/// appends are refused ([`Error::Unsupported`]).
pub fn append(path: impl AsRef<Path>, append: &Append) -> Result<Appended> {
    Appending::open(path, append.key.as_deref(), append.password.as_deref())?.apply(append)
}

/// An append in two steps: [`Appending::open`] takes the lock and opens the file, so its tables and their columns
/// are known (a binding turns its own values into rows with them); [`Appending::apply`] appends. The file is opened,
/// and a password's key derived, once; no other writer changes the file between the two. Dropped without
/// `apply`, it gives the lock back and changes nothing.
pub struct Appending {
    path: PathBuf,
    reader: Reader,
    _lock: WriterLock,
}

impl Appending {
    /// Takes `<path>.lock` and opens the file with its key or its password. Refuses what the core does not append to
    /// yet: files shared with access keys, and files with writer features the core does not keep.
    pub fn open(path: impl AsRef<Path>, key: Option<&str>, password: Option<&str>) -> Result<Appending> {
        let path = path.as_ref();
        let lock = WriterLock::take(path)?;
        let reader = opened(path, key, password)?;
        Ok(Appending {
            path: path.to_owned(),
            reader,
            _lock: lock,
        })
    }

    /// The file being appended to: its tables, columns and metadata. `append.table` names one of its tables.
    pub fn reader(&self) -> &Reader {
        &self.reader
    }

    /// Appends (the key and password of `append` are not used: the file is open), and gives the lock back.
    pub fn apply(self, append: &Append) -> Result<Appended> {
        appended(&self.path, &self.reader, append)
    }
}

fn opened(path: &Path, key: Option<&str>, password: Option<&str>) -> Result<Reader> {
    let options = match (key, password) {
        (Some(_), Some(_)) => return Err(Error::Validation("Give the file's key or its password, not both".into())),
        (Some(key), None) => OpenOptions::key(key),
        (None, Some(password)) => OpenOptions::password(password),
        (None, None) => OpenOptions::default(),
    };
    let reader = Reader::open_path_with(path, &options)?;
    if reader.is_shared() {
        return Err(Error::Unsupported(
            "The file is shared with access keys: appending to such a file is not in the core yet (the JavaScript and .NET libraries do it)".into(),
        ));
    }
    if let Some(feature) = not_kept(reader.writer_features()) {
        return Err(Error::Unsupported(format!(
            "The file has the writer feature '{feature}' (spec 12), which the core does not keep when it appends"
        )));
    }
    Ok(reader)
}

fn appended(path: &Path, reader: &Reader, append: &Append) -> Result<Appended> {
    let table = reader.table(append.table.as_deref())?;
    if table.has_text_order() {
        return Err(Error::Unsupported(format!(
            "{}: its order compares text in other ways (spec 6.7), which the core does not write yet",
            place(&table)
        )));
    }
    let plan = Plan::new(&table, append)?;
    let metadata = match &append.metadata {
        Some(_) => Some(merged_metadata(reader.metadata(), append.metadata.as_ref())?.map_or_else(|| "{}".to_owned(), |json| json.to_string())),
        None => None,
    };

    // Which rows go: those the delete filter matches, and those an upserted row replaces.
    let mut removed: HashSet<u64> = HashSet::new();
    if let Some(filter) = &append.delete {
        let query = Query {
            filter: Some(filter.clone()),
            select: Some(vec![table.columns()[0].name.clone()]),
            ..Query::default()
        };
        table.for_each_row_with_id(&query, |id, _| {
            removed.insert(id);
        })?;
    }
    let mut updated = 0;
    if !plan.upsert_keys.is_empty() {
        let query = Query {
            select: Some(plan.key_names.clone()),
            ..Query::default()
        };
        let mut matched: HashSet<&Vec<KeyPart>> = HashSet::new();
        table.for_each_row_with_id(&query, |id, row| {
            let key: Vec<KeyPart> = row.iter().map(KeyPart::of).collect();
            if let Some((known, _)) = plan.upsert_keys.get_key_value(&key) {
                removed.insert(id);
                matched.insert(known);
            }
        })?;
        updated = matched.len() as u64;
    }
    let deleted_now = removed.len() as u64 - updated;
    let deleted = if removed.is_empty() {
        None
    } else {
        let mut all: Vec<u64> = table.deleted_ids().to_vec();
        all.extend(removed.iter().copied());
        all.sort_unstable();
        all.dedup();
        Some(all)
    };
    let incoming = plan.rows();
    let done = Appended {
        row_count: table.row_count() - removed.len() as u64 + incoming.len() as u64,
        inserted: incoming.len() as u64 - updated,
        updated,
        deleted: deleted_now,
        append_count: reader.header().append_count + 1,
        deleted_row_count: deleted.as_ref().map_or(table.deleted_ids().len(), Vec::len) as u64,
    };

    let mut write = WriteOptions::default();
    if let Some(codec) = append.codec {
        write.codec = codec;
    }
    if let Some(level) = append.level {
        write.level = level;
    }
    if let Some(rows) = append.chunk_rows {
        write.chunk_rows = rows;
    }
    if let Some(bytes) = append.chunk_bytes {
        write.chunk_bytes = bytes;
    }
    let definition = WriteTable {
        name: table.name().to_owned(),
        columns: table.columns().to_vec(),
        indexes: table.indexes(),
        sorted_by: table.sorted_by().to_vec(),
        ..WriteTable::default()
    };
    let continued = Continued {
        table: table.number(),
        rows: table.definition().row_count,
        chunks: table.definition().chunk_count,
        segments: table.segment_count(),
        append: done.append_count,
        last_row: if table.sorted_by().is_empty() { None } else { table.last_written_row()? },
        reader: reader.clone(),
    };
    let end = AppendEnd {
        header: reader.header_message()?,
        deleted,
        metadata,
        modified: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64),
    };

    // The file is changed from here: the flag first, then the new sections after its version, then the trailer.
    // Whatever fails, it is cut back to that version and its flags.
    let (valid_end, flags) = (reader.valid_end(), reader.flags());
    let mut file = fs::OpenOptions::new().read(true).write(true).open(path)?;
    let written = (|| -> Result<()> {
        // An append that did not finish left bytes after the version: they go (spec 11.2).
        file.set_len(valid_end)?;
        write_flags(&mut file, flags | FLAG_APPENDED)?;
        file.seek(SeekFrom::Start(valid_end))?;
        let mut writer = Writer::continuing(BufWriter::new(&mut file), definition, &write, continued)?;
        for row in incoming {
            writer.write_row(row).map_err(|error| match error {
                Error::Validation(message) if message.contains("out of order") => Error::Validation(format!(
                    "{message}. Appended rows must sort at or after the table's last row; update the file to put them in the middle"
                )),
                other => other,
            })?;
        }
        let (out, trailer) = writer.finish_append(end)?;
        out.into_inner().map_err(|error| Error::Io(error.into_error()))?;
        // The sections reach the disk before the trailer that names them, and the trailer after (spec 11.2).
        file.sync_data()?;
        file.write_all(&trailer)?;
        file.sync_data()?;
        Ok(())
    })();
    if let Err(error) = written {
        let _ = file
            .set_len(valid_end)
            .and_then(|()| write_flags(&mut file, flags).map_err(std::io::Error::other));
        let _ = file.sync_data();
        return Err(error);
    }
    Ok(done)
}

fn write_flags(file: &mut File, flags: u16) -> Result<()> {
    file.seek(SeekFrom::Start(FLAGS_OFFSET))?;
    file.write_all(&flags.to_le_bytes())?;
    Ok(())
}

fn place(table: &Table) -> String {
    if table.name().is_empty() {
        "The table".to_owned()
    } else {
        format!("Table '{}'", table.name())
    }
}

/// The rows to add, checked before the file is touched.
struct Plan {
    insert: Vec<Vec<Value>>,
    /// The upserted rows kept (the last of each key), in the order of those last rows.
    upsert: Vec<Vec<Value>>,
    /// Their keys.
    upsert_keys: HashMap<Vec<KeyPart>, usize>,
    key_names: Vec<String>,
    /// The places of the columns of the sort order.
    sort: Vec<usize>,
}

impl Plan {
    fn new(table: &Table, append: &Append) -> Result<Plan> {
        let place = place(table);
        let columns = table.columns();
        let invalid = |message: String| Error::Validation(format!("{place}: {message}"));
        if !append.upsert.is_empty() && append.key_columns.is_empty() {
            return Err(invalid("upsert needs key_columns, the columns that identify a row".into()));
        }
        let mut keys = Vec::with_capacity(append.key_columns.len());
        for name in &append.key_columns {
            let at = columns
                .iter()
                .position(|column| column.name == *name)
                .ok_or_else(|| invalid(format!("key_columns: unknown column '{name}'")))?;
            if matches!(columns[at].column_type, Type::Binary | Type::Json | Type::List | Type::Object) {
                return Err(invalid(format!(
                    "key_columns: a {} column does not identify a row in the core",
                    columns[at].column_type.name()
                )));
            }
            keys.push(at);
        }
        for row in append.insert.iter().chain(&append.upsert) {
            if row.len() != columns.len() {
                return Err(invalid(format!("a row has {} values and the table {} columns", row.len(), columns.len())));
            }
            for (column, value) in columns.iter().zip(row) {
                check(column, value).map_err(|error| match error {
                    Error::Validation(message) => invalid(message),
                    other => other,
                })?;
            }
        }
        // Of several upserted rows with one key, the last is kept, at the place of that last row.
        let key_of = |row: &[Value]| keys.iter().map(|at| KeyPart::of(&row[*at])).collect::<Vec<KeyPart>>();
        let mut last: HashMap<Vec<KeyPart>, usize> = HashMap::new();
        for (i, row) in append.upsert.iter().enumerate() {
            last.insert(key_of(row), i);
        }
        let mut upsert = Vec::with_capacity(last.len());
        let mut upsert_keys = HashMap::with_capacity(last.len());
        for (i, row) in append.upsert.iter().enumerate() {
            let key = key_of(row);
            if last.get(&key) == Some(&i) {
                upsert_keys.insert(key, upsert.len());
                upsert.push(row.clone());
            }
        }
        let sort = table
            .sorted_by()
            .iter()
            .map(|name| {
                columns
                    .iter()
                    .position(|column| column.name == *name)
                    .ok_or_else(|| invalid(format!("sorted_by: unknown column '{name}'")))
            })
            .collect::<Result<Vec<usize>>>()?;
        Ok(Plan {
            insert: append.insert.clone(),
            upsert,
            upsert_keys,
            key_names: append.key_columns.clone(),
            sort,
        })
    }

    /// The rows in the order they are written: the inserted rows, then the upserted; in a sorted table, put in its
    /// order (a stable sort: rows equal in it keep the order they were given in).
    fn rows(&self) -> Vec<Vec<Value>> {
        let mut rows: Vec<Vec<Value>> = self.insert.iter().chain(&self.upsert).cloned().collect();
        if !self.sort.is_empty() {
            rows.sort_by(|a, b| {
                self.sort
                    .iter()
                    .map(|at| sort_order(&a[*at], &b[*at]))
                    .find(|order| order.is_ne())
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        rows
    }
}

/// The file `<path>.lock`, held while one writer changes the file (spec 11.2): another finds it there and stops.
/// Removed when dropped.
struct WriterLock {
    path: PathBuf,
}

impl WriterLock {
    fn take(path: &Path) -> Result<WriterLock> {
        let mut name = path.as_os_str().to_os_string();
        name.push(".lock");
        let lock = PathBuf::from(name);
        match fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
            Ok(_) => Ok(WriterLock { path: lock }),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!(
                    "Another writer is changing {} (lock file {} exists; delete it if no writer is running)",
                    path.display(),
                    lock.display()
                ),
            ))),
            Err(error) => Err(error.into()),
        }
    }
}

impl Drop for WriterLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::raw_fields;
    use crate::value::Column;

    /// The table's counts and deleted rows are replaced, not given twice: a reader takes the last of a field given
    /// twice, so only the header shows it.
    #[test]
    fn the_header_gives_each_count_once() {
        let path = std::env::temp_dir().join(format!("jazmin-append-unit-{}.jzm", std::process::id()));
        let columns = vec![Column {
            name: "id".into(),
            column_type: Type::Int,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        }];
        let mut writer = Writer::new(File::create(&path).unwrap(), columns, &WriteOptions::default()).unwrap();
        for id in 0..10 {
            writer.write_row(vec![Value::Int(id)]).unwrap();
        }
        writer.finish().unwrap();
        for (first, last) in [(10, 12), (12, 14)] {
            let given = Append {
                insert: (first..last).map(|id| vec![Value::Int(id)]).collect(),
                delete: Json::parse(&format!(r#"{{"id": {}}}"#, first - 9)),
                ..Append::default()
            };
            append(&path, &given).unwrap();
        }
        let reader = Reader::open_path(&path).unwrap();
        let header = reader.header_message().unwrap();
        let fields = raw_fields(&header).unwrap();
        let count = |fields: &[crate::proto::RawField], number| fields.iter().filter(|field| field.number == number).count();
        assert_eq!([4, 5].map(|number| count(&fields, number)), [1, 1], "modified and append_count");
        let table = fields.iter().find(|field| field.number == 7).and_then(|field| field.payload).unwrap();
        let table = raw_fields(table).unwrap();
        assert_eq!(
            [6, 7, 8, 12].map(|number| count(&table, number)),
            [1, 1, 1, 1],
            "row, deleted and chunk counts, deleted rows"
        );
        assert_eq!(count(&table, 9), 1, "one partition");
        let ids: Vec<i64> = reader
            .table(None)
            .unwrap()
            .rows(&Query::default())
            .unwrap()
            .rows
            .iter()
            .map(|row| match row[0] {
                Value::Int(id) => id,
                _ => panic!(),
            })
            .collect();
        assert_eq!(ids, [0, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]);
        drop(reader);
        let _ = fs::remove_file(&path);
    }
}
