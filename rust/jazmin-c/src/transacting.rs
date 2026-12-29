//! Transactions: several calls written as one append (docs/design/transactions.md). Each append flushes to disk twice
//! (spec 11.2) whatever its size, so one append for many calls costs about what one call does. The calls are written
//! in call order, and each call's delete and upsert see the file as the earlier calls leave it: the file ends up as
//! running the calls one after another would. A committed batch is byte-for-byte the file one `jazmin_append` with the
//! merged rows writes — no new kind of file: transactions are a runtime layer over the core's batched-append engine,
//! the format and spec unchanged.
//!
//! The core's `begin_append` takes rows already turned into values. Through C the rows come as Arrow IPC streams or as
//! CSV, JSON or XML text, which need the table's columns to read. A transaction takes no lock and opens no file until
//! commit, so it keeps each call's bytes as they are given and reads them into rows only at commit, once the file is
//! open and its columns (grown with any `columns` option) are known. The lock is held only while commit writes.

use std::fs::File;

use jazmin::{grown_columns, Append, AppendCall, Appended, Appending, ClashMode, Column, Error, Json, Value};

use crate::invalid;
use crate::request::json;
use crate::shared::Secrets;
use crate::write::{Input, Piece, RowsIn};

/// Where a transaction is in its life: open and taking calls, or ended (and refusing more). As the core's and the
/// reference libraries' transactions have it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Open,
    Committed,
    /// A commit was attempted and failed: the file is as it was, and the transaction has ended.
    Failed,
    RolledBack,
}

/// Which rows a call adds: inserted, or upserted by the batch's key columns.
pub enum How {
    Insert,
    Upsert,
}

/// A call's rows as they were given, kept until commit reads them with the file's columns. The bytes of one call are
/// whole: a whole Arrow IPC stream, or complete CSV, JSON or XML text (XML and JSON may instead be a file on disk,
/// read a block at a time at commit).
pub enum RowData {
    Arrow(Vec<u8>),
    Csv(Vec<u8>, char),
    Json(Source),
    Xml(Source),
}

/// JSON or XML given whole in one call: the caller's bytes, copied, or a file on disk read at commit.
pub enum Source {
    Bytes(Vec<u8>),
    Path(String),
}

impl Source {
    /// A reader over the source, for the core's streaming parser. A file is opened here, at commit.
    fn input(&self) -> Result<Input<'_>, Error> {
        match self {
            Source::Bytes(bytes) => Ok(Input::Bytes(bytes)),
            Source::Path(path) => Ok(Input::File(File::open(path)?)),
        }
    }
}

/// One call collected in a transaction, in the order it was added.
enum Call {
    Rows { how: How, data: RowData },
    Delete(Json),
}

/// Calls collected in memory and written by [`Transacting::commit`] as one append: all of them or none, with one pair
/// of flushes to disk. No lock is held and no file is opened until commit; dropping, or [`Transacting::rollback`],
/// discards the calls. A committed, failed or rolled-back transaction refuses further calls.
pub struct Transacting {
    path: String,
    /// The file's key or password, kept to open the file at commit (the core opens with these, not the options).
    key: Option<String>,
    password: Option<String>,
    /// The append-wide options (key columns, metadata, grants, codec, files, grown columns, …). Its insert, upsert
    /// and delete are empty — the rows come through the calls — and `apply_calls` ignores them.
    options: Append,
    calls: Vec<Call>,
    state: State,
}

impl Transacting {
    /// Reads the options and starts a transaction. Nothing is opened or locked: the key, the password and the options
    /// are only kept (grants in the options are resolved against the secrets now, so the secrets may be freed next).
    pub fn open(path: &str, key: Option<&str>, password: Option<&str>, secrets: Secrets, text: Option<&str>) -> Result<Transacting, Error> {
        let options = crate::appending::options(text, secrets)?;
        // Rows are per-call; a whole-batch delete has no meaning here (each delete is its own call).
        if options.delete.is_some() {
            return Err(invalid(
                "begin_append: a delete is a call of its own — give it through jazmin_transaction_delete, not the 'delete' option",
            ));
        }
        Ok(Transacting {
            path: path.to_owned(),
            key: key.map(str::to_owned),
            password: password.map(str::to_owned),
            options,
            calls: Vec::new(),
            state: State::Open,
        })
    }

    /// `Ok` while the transaction is open; otherwise the error a further call gets, as the reference libraries word it.
    fn still_open(&self) -> Result<(), Error> {
        match self.state {
            State::Open => Ok(()),
            State::Failed => Err(invalid("This transaction failed to commit and has ended: begin a new one")),
            State::Committed => Err(invalid("This transaction is already committed: begin a new one")),
            State::RolledBack => Err(invalid("This transaction is already rolled back: begin a new one")),
        }
    }

    /// A transaction is to one table: the one the options name, or the first (NULL). A per-call `table` must be NULL
    /// or that same name; a name with no `table` option (which means the first) cannot be checked without the file,
    /// so it is refused — pass NULL.
    fn same_table(&self, table: Option<&str>) -> Result<(), Error> {
        match (table, self.options.table.as_deref()) {
            (None, _) => Ok(()),
            (Some(given), Some(named)) if given == named => Ok(()),
            _ => Err(invalid(
                "A transaction is to one table: pass NULL for its table, or the name given to begin_append's options",
            )),
        }
    }

    /// Adds a call that inserts or upserts rows. The bytes are kept as they are and read at commit.
    pub fn rows(&mut self, table: Option<&str>, how: &str, data: RowData) -> Result<(), Error> {
        self.still_open()?;
        self.same_table(table)?;
        let how = match how {
            "insert" => How::Insert,
            "upsert" => How::Upsert,
            _ => return Err(invalid("how is \"insert\" or \"upsert\"")),
        };
        // Upsert needs the key columns, as the reference libraries check when upsert is called.
        if matches!(how, How::Upsert) && self.options.key_columns.is_empty() {
            return Err(invalid(
                "upsert needs keyColumns, the columns that identify a row, e.g. {\"keyColumns\": [\"id\"]}",
            ));
        }
        self.calls.push(Call::Rows { how, data });
        Ok(())
    }

    /// Adds a call that deletes the rows a filter matches (spec 9).
    pub fn delete(&mut self, table: Option<&str>, filter: &str) -> Result<(), Error> {
        self.still_open()?;
        self.same_table(table)?;
        let filter = json("filter_json", filter)?;
        if !matches!(filter, Json::Object(_)) {
            return Err(invalid("delete needs a filter: a JSON object, e.g. {\"id\": 1}"));
        }
        self.calls.push(Call::Delete(filter));
        Ok(())
    }

    /// Opens the file (taking its lock), reads each call's bytes into rows with the file's columns, and writes the
    /// whole batch as one append. On a clash the whole batch is refused (JAZMIN_VALIDATION) and the file is unchanged;
    /// either way the transaction ends. Gives what was done, as [`crate::appending::Appender::finish`] does.
    pub fn commit(&mut self) -> Result<Json, Error> {
        let (done, _) = self.write(ClashMode::Throw)?;
        Ok(done)
    }

    /// As [`Transacting::commit`], but in [`ClashMode::Split`] for the group writer: on a clash the calls before the
    /// first clashing call are written as one append and the returned count says how many were `taken` (always 1 or
    /// more, since the first call cannot clash). The rest are not written — begin a new transaction with them. Either
    /// way the transaction ends; a bad value or filter, or the file locked by another writer, leaves the file as it was.
    pub fn commit_splitting(&mut self) -> Result<(Json, usize), Error> {
        self.write(ClashMode::Split)
    }

    /// Writes the collected calls as one append, in `mode`: [`ClashMode::Throw`] refuses the whole batch on a clash and
    /// writes nothing (for `commit`), [`ClashMode::Split`] writes the calls before the first clash and returns how many
    /// were taken (for the group writer, `commit_splitting`). Either way the transaction ends: a commit that fails
    /// leaves a transaction that refuses more, as the core and the reference libraries do.
    fn write(&mut self, mode: ClashMode) -> Result<(Json, usize), Error> {
        self.still_open()?;
        self.state = State::Failed;
        let appending = Appending::open(&self.path, self.key.as_deref(), self.password.as_deref())?;
        let (table_name, columns) = {
            let table = appending.reader().table(self.options.table.as_deref())?;
            (table.name().to_owned(), grown_columns(table.columns(), &self.options.columns)?)
        };
        let mut calls = Vec::with_capacity(self.calls.len());
        for call in &self.calls {
            calls.push(match call {
                Call::Delete(filter) => AppendCall {
                    delete: Some(filter.clone()),
                    ..AppendCall::default()
                },
                Call::Rows { how, data } => {
                    let rows = read_rows(data, &columns)?;
                    match how {
                        How::Insert => AppendCall {
                            insert: rows,
                            ..AppendCall::default()
                        },
                        How::Upsert => AppendCall {
                            upsert: rows,
                            ..AppendCall::default()
                        },
                    }
                }
            });
        }
        let (done, taken) = appending.apply_calls(&self.options, &calls, mode)?;
        self.state = State::Committed;
        Ok((result(&table_name, &done), taken))
    }

    /// Discards the calls: nothing was written. The transaction ends.
    pub fn rollback(&mut self) -> Result<(), Error> {
        self.still_open()?;
        self.state = State::RolledBack;
        self.calls.clear();
        Ok(())
    }
}

/// Reads one call's whole bytes into rows, as values of `columns`, with the core's streaming reader. A call's data is
/// whole: an Arrow stream ended, CSV ended with its last record, or a complete JSON or XML document.
fn read_rows(data: &RowData, columns: &[Column]) -> Result<Vec<Vec<Value>>, Error> {
    let mut rows = Vec::new();
    let mut take = |mut cursor: RowsIn, piece: Piece| -> Result<RowsIn, Error> {
        cursor.take(piece, columns, &mut |row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(cursor)
    };
    let mut cursor = RowsIn::default();
    match data {
        RowData::Arrow(bytes) => cursor = take(cursor, Piece::Arrow(bytes))?,
        RowData::Csv(bytes, delimiter) => {
            cursor = take(cursor, Piece::Csv(Some(bytes), *delimiter))?;
            // CSV has no mark for its end: the last record is flushed here.
            cursor = take(cursor, Piece::Csv(None, *delimiter))?;
        }
        RowData::Json(source) => cursor = take(cursor, Piece::Json(source.input()?))?,
        RowData::Xml(source) => cursor = take(cursor, Piece::Xml(source.input()?))?,
    }
    // No part of an Arrow message may be left, and the CSV must have been ended: a call's bytes are whole.
    cursor.end()?;
    Ok(rows)
}

/// What a commit did, as JSON text, the same shape [`jazmin_writer_finish`](crate::jazmin_writer_finish) gives for an
/// append: one table, with its counts, the file's append count, its deleted rows and any expired grants removed.
fn result(table: &str, done: &Appended) -> Json {
    let number = |n: u64| Json::Number(n.to_string());
    Json::Array(vec![Json::Object(vec![
        ("table".to_owned(), Json::String(table.to_owned())),
        ("rowCount".to_owned(), number(done.row_count)),
        ("inserted".to_owned(), number(done.inserted)),
        ("updated".to_owned(), number(done.updated)),
        ("deleted".to_owned(), number(done.deleted)),
        ("appendCount".to_owned(), number(done.append_count)),
        ("deletedRowCount".to_owned(), number(done.deleted_row_count)),
        ("expiredGrantsRemoved".to_owned(), number(done.expired_grants_removed)),
    ])])
}
