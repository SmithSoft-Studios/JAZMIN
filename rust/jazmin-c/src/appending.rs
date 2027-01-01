//! Rows added to a file after its last version (docs/design/c-header-writing.md): the file's lock is held from the
//! start, the rows come as pieces of Arrow IPC streams or of CSV text and are kept until the end, and the core appends
//! them then.
//! Until then the file is as it was.

use jazmin::{AddFile, Append, Appending, Codec, Column, Error, FileContent, Json, StoreFile};

use crate::create;
use crate::request::{json, object, string, whole, wrong};
use crate::shared::{self, Secrets};
use crate::write::{Piece, RowsIn};
use crate::{invalid, ProgressCb};

const NAME: &str = "options_json";
const KNOWN: [&str; 13] = [
    "table",
    "delete",
    "keyColumns",
    "metadata",
    "note",
    "removeFiles",
    "grants",
    "columns",
    "codec",
    "level",
    "chunkRows",
    "chunkBytes",
    "now",
];

/// An append that is being put together.
pub struct Appender {
    /// The file, open and locked. `None` once the append is done, or has failed.
    file: Option<Appending>,
    append: Append,
    /// The name of the table that is appended to.
    table: String,
    /// Its columns, with the fields the append gives them: the rows are values of these.
    columns: Vec<Column>,
    insert: RowsIn,
    upsert: RowsIn,
    /// Set by jazmin_writer_on_progress; given to the core when the append is applied.
    progress: Option<ProgressCb>,
    finished: bool,
}

/// How a new version is compressed and cut into chunks: `codec`, `level`, `chunkRows` or `chunkBytes`.
type Written<'a> = (&'a mut Option<Codec>, &'a mut Option<u8>, &'a mut Option<usize>, &'a mut Option<usize>);

pub(crate) fn written(name: &str, member: &str, value: &Json, (codec, level, chunk_rows, chunk_bytes): Written) -> Result<(), Error> {
    let number = whole(name, member, value).ok();
    match member {
        "codec" => {
            *codec = Some(match value.as_str() {
                Some("deflate") => Codec::Deflate,
                Some("none") => Codec::None,
                _ => return Err(wrong(name, "codec", "\"deflate\" or \"none\"")),
            })
        }
        "level" => {
            let fits = number.and_then(|level| u8::try_from(level).ok()).filter(|level| *level <= 10);
            *level = Some(fits.ok_or_else(|| wrong(name, "level", "0 (fastest) to 10 (smallest)"))?);
        }
        "chunkRows" => {
            let fits = number.and_then(|rows| usize::try_from(rows).ok()).filter(|rows| *rows > 0);
            *chunk_rows = Some(fits.ok_or_else(|| wrong(name, "chunkRows", "a whole number from 1"))?);
        }
        _ => {
            let fits = number.and_then(|bytes| usize::try_from(bytes).ok());
            *chunk_bytes = Some(fits.ok_or_else(|| wrong(name, "chunkBytes", "a whole number from 0"))?);
        }
    }
    Ok(())
}

/// What the options ask for. The rows, and the files to store, come afterwards. Shared with [`crate::transacting`],
/// which takes the same options for a transaction (its rows come through the transaction's calls, not here).
pub(crate) fn options(text: Option<&str>, secrets: Secrets) -> Result<Append, Error> {
    let mut out = Append::default();
    let Some(text) = text else {
        return Ok(out);
    };
    for (member, value) in object(NAME, json(NAME, text)?, &KNOWN)? {
        match member.as_str() {
            "table" => out.table = Some(string(NAME, "table", value)?),
            "delete" => match value {
                Json::Object(_) => out.delete = Some(value),
                _ => return Err(wrong(NAME, "delete", "a filter: a JSON object")),
            },
            "keyColumns" => out.key_columns = shared::names("keyColumns", value, "column names")?,
            "metadata" => match value {
                Json::Object(_) => out.metadata = Some(value),
                _ => return Err(wrong(NAME, "metadata", "a JSON object")),
            },
            "note" => match value {
                Json::String(note) => out.note = (!note.is_empty()).then_some(note),
                _ => return Err(wrong(NAME, "note", "a string (this version's note, spec 11.3)")),
            },
            "removeFiles" => out.remove_files = shared::names("removeFiles", value, "stored paths")?,
            "now" => {
                let ms = match &value {
                    Json::Number(text) => text.parse::<i64>().ok(),
                    _ => None,
                };
                out.now = Some(ms.ok_or_else(|| wrong(NAME, "now", "a whole number of milliseconds since 1970"))?);
            }
            "grants" => out.grants = shared::grants("grants", value, secrets)?,
            "columns" => {
                let (columns, indexes, masks) = create::columns("columns", value)?;
                if !indexes.is_empty() || !masks.is_empty() {
                    return Err(invalid("columns: an append gives no column an index or a mask"));
                }
                out.columns = columns;
            }
            _ => written(
                NAME,
                &member,
                &value,
                (&mut out.codec, &mut out.level, &mut out.chunk_rows, &mut out.chunk_bytes),
            )?,
        }
    }
    Ok(out)
}

impl Appender {
    /// Takes the file's lock and opens it. The options are read first: what is wrong with them is said before the
    /// lock is asked for.
    pub fn open(path: &str, key: Option<&str>, password: Option<&str>, secrets: Secrets, text: Option<&str>) -> Result<Appender, Error> {
        let append = options(text, secrets)?;
        let file = Appending::open(path, key, password)?;
        let (table, columns) = {
            let table = file.reader().table(append.table.as_deref())?;
            (table.name().to_owned(), jazmin::grown_columns(table.columns(), &append.columns)?)
        };
        Ok(Appender {
            file: Some(file),
            append,
            table,
            columns,
            insert: RowsIn::default(),
            upsert: RowsIn::default(),
            progress: None,
            finished: false,
        })
    }

    /// Sets, or clears, the progress callback the append is applied with.
    pub fn on_progress(&mut self, progress: Option<ProgressCb>) {
        self.progress = progress;
    }

    /// Refuses when the append is done, or has failed.
    fn open_still(&self) -> Result<(), Error> {
        match (&self.file, self.finished) {
            (Some(_), _) => Ok(()),
            (None, true) => Err(invalid("The writer is finished: it takes nothing more")),
            (None, false) => Err(invalid("The writer failed earlier, and takes nothing more: free it")),
        }
    }

    /// Gives the append up after an error: the lock is given back, and the file is as it was.
    fn fail<T>(&mut self, error: Error) -> Result<T, Error> {
        self.file = None;
        self.append = Append::default();
        Err(error)
    }

    /// A piece of an Arrow IPC stream, or of CSV text, with rows to insert, or to upsert by the options' key columns.
    pub fn rows(&mut self, table: Option<&str>, how: &str, data: Piece) -> Result<(), Error> {
        self.open_still()?;
        if table.is_some_and(|table| table != self.table) {
            return Err(invalid("An append is to one table: the one its options name, or the first"));
        }
        let (stream, rows) = match how {
            "insert" => (&mut self.insert, &mut self.append.insert),
            "upsert" => (&mut self.upsert, &mut self.append.upsert),
            _ => return Err(invalid("how is \"insert\" or \"upsert\"")),
        };
        let taken = stream.take(data, &self.columns, &mut |row| {
            rows.push(row);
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
        self.append.add_files.push(AddFile { file, content });
        Ok(())
    }

    /// Appends, and gives the lock back. Gives what was done.
    pub fn finish(&mut self) -> Result<Json, Error> {
        self.open_still()?;
        if let Err(error) = self.insert.end().and_then(|()| self.upsert.end()) {
            return self.fail(error);
        }
        let Some(file) = self.file.take() else {
            return Err(invalid("The writer takes nothing more"));
        };
        let file = match self.progress.take() {
            Some(progress) => file.on_progress(progress.into_fn()),
            None => file,
        };
        let done = file.apply(&self.append);
        // The rows are of no more use, whatever came of it.
        self.append = Append::default();
        let done = done?;
        self.finished = true;
        let number = |n: u64| Json::Number(n.to_string());
        Ok(Json::Array(vec![Json::Object(vec![
            ("table".to_owned(), Json::String(self.table.clone())),
            ("rowCount".to_owned(), number(done.row_count)),
            ("inserted".to_owned(), number(done.inserted)),
            ("updated".to_owned(), number(done.updated)),
            ("deleted".to_owned(), number(done.deleted)),
            ("appendCount".to_owned(), number(done.append_count)),
            ("deletedRowCount".to_owned(), number(done.deleted_row_count)),
            ("expiredGrantsRemoved".to_owned(), number(done.expired_grants_removed)),
        ])]))
    }
}
