//! A file being made (docs/design/c-header-writing.md): rows come as pieces of Arrow IPC streams or of CSV text, cut
//! anywhere, and the file is written beside its place and put there only when it is whole.

use std::fs::File;
use std::io::{BufWriter, Read};
use std::path::PathBuf;

use jazmin::{arrow_piece, ArrowPiece, ArrowSchema, Column, CsvPieces, CsvRows, Error, Json, JsonRows, Value, Writer, XmlRows};

use crate::create::Create;
use crate::{invalid, ProgressCb};

/// Where the XML or JSON of a table's rows is read from: the caller's bytes, or a file on disk, which is streamed a
/// block at a time so that a file of any size is never held. Either is a `Read` for the core's streaming reader.
pub enum Input<'a> {
    Bytes(&'a [u8]),
    File(File),
}

impl Read for Input<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Input::Bytes(bytes) => bytes.read(buf),
            Input::File(file) => file.read(buf),
        }
    }
}

/// A piece of a table's rows, as it was given. Not `Copy`: `Json` and `Xml` may own an open file.
pub enum Piece<'a> {
    /// Of an Arrow IPC stream.
    Arrow(&'a [u8]),
    /// Of CSV text with this delimiter; no bytes at all (NULL) is the end of the text.
    Csv(Option<&'a [u8]>, char),
    /// JSON (spec 10.1): an array of objects, JSON Lines, or one object — the bytes given whole in one call, or a
    /// file streamed a block at a time.
    Json(Input<'a>),
    /// XML (spec 10.3): the bytes given whole in one call, or a file streamed a block at a time.
    Xml(Input<'a>),
}

const NOT_ENDED: &str = "The CSV text was not ended: after its last piece, call jazmin_writer_csv with data NULL";

/// Rows that come a piece at a time, as an Arrow IPC stream or as CSV text, cut anywhere: a message, or a record,
/// need not be whole in one piece.
#[derive(Default)]
pub struct RowsIn {
    /// The schema of the stream that is being given.
    schema: Option<ArrowSchema>,
    /// Bytes of that stream that are not a whole message yet.
    pending: Vec<u8>,
    /// The CSV text that is being given, and its delimiter. CSV has no mark for its end: the caller says it.
    csv: Option<(CsvRows<CsvPieces>, char)>,
}

impl RowsIn {
    /// Takes a piece, and gives `row` each row that is whole now, as values of `columns`.
    pub fn take(&mut self, piece: Piece, columns: &[Column], row: &mut dyn FnMut(Vec<Value>) -> Result<(), Error>) -> Result<(), Error> {
        match piece {
            Piece::Arrow(data) if self.csv.is_some() && !data.is_empty() => Err(invalid(NOT_ENDED)),
            Piece::Arrow(data) => self.arrow(data, columns, row),
            Piece::Csv(None, _) => match self.csv.take() {
                Some((rows, _)) => rows.end(row),
                // Text of no bytes at all: as everywhere, CSV with no header is not CSV.
                None => Err(invalid("CSV has no header row")),
            },
            Piece::Csv(Some([]), _) => Ok(()),
            Piece::Csv(Some(data), delimiter) => {
                if self.csv.is_none() {
                    // Not in the middle of an Arrow message: a stream that was being given is at its end.
                    self.end()?;
                    // The header names the columns its fields are of, as an Arrow stream's schema does.
                    self.csv = Some((CsvRows::pieces(delimiter, columns.to_vec(), true)?, delimiter));
                }
                match &mut self.csv {
                    Some((rows, of)) if *of == delimiter => rows.take(data, row),
                    _ => Err(invalid("options_json: the delimiter is the same for every piece of a CSV text")),
                }
            }
            // JSON comes in one call, as bytes or as a file; the core streams it a block at a time, so a file of any
            // size is never held. Any Arrow or CSV being given must be at its end first, and the rows are all taken now.
            Piece::Json(input) => {
                self.end()?;
                let mut rows = JsonRows::new(input, columns.to_vec())?;
                while let Some(values) = rows.next_row()? {
                    row(values)?;
                }
                Ok(())
            }
            // XML comes in one call too, as bytes or as a file; the core streams it a block at a time, so a file of
            // any size is never held. Each element names one of the columns (by_name), as the JSON members do. Any
            // Arrow or CSV being given must be at its end first.
            Piece::Xml(input) => {
                self.end()?;
                let mut rows = XmlRows::new(input, columns.to_vec(), true)?;
                while let Some(values) = rows.next_row()? {
                    row(values)?;
                }
                Ok(())
            }
        }
    }

    /// A piece of an Arrow IPC stream.
    fn arrow(&mut self, data: &[u8], columns: &[Column], row: &mut dyn FnMut(Vec<Value>) -> Result<(), Error>) -> Result<(), Error> {
        // Whole messages are read where they are: only what is left of a piece is copied, to wait for the rest.
        if self.pending.is_empty() {
            let used = self.messages(data, columns, row)?;
            self.pending.extend_from_slice(&data[used..]);
        } else {
            let mut held = std::mem::take(&mut self.pending);
            held.extend_from_slice(data);
            let used = self.messages(&held, columns, row)?;
            held.drain(..used);
            self.pending = held;
        }
        Ok(())
    }

    /// Gives the rows of the whole messages at the front of `bytes`, and says how many bytes those were.
    fn messages(&mut self, bytes: &[u8], columns: &[Column], row: &mut dyn FnMut(Vec<Value>) -> Result<(), Error>) -> Result<usize, Error> {
        let mut at = 0;
        loop {
            match arrow_piece(&bytes[at..])? {
                ArrowPiece::More => return Ok(at),
                ArrowPiece::End(length) => {
                    self.schema = None;
                    at += length;
                }
                ArrowPiece::Schema(length) => {
                    self.schema = Some(ArrowSchema::read(&bytes[at..at + length])?);
                    at += length;
                }
                ArrowPiece::Batch(length) => {
                    let schema = self.schema.as_ref().ok_or_else(|| invalid("The Arrow data has rows before its schema"))?;
                    for values in schema.rows(&bytes[at..at + length], columns)? {
                        row(values?)?;
                    }
                    at += length;
                }
            }
        }
    }

    /// The rows are at an end: no part of an Arrow message may be left, and CSV text must have been ended.
    pub fn end(&mut self) -> Result<(), Error> {
        if self.csv.is_some() {
            return Err(invalid(NOT_ENDED));
        }
        if !self.pending.is_empty() {
            return Err(invalid("The Arrow data ends in the middle of a message"));
        }
        self.schema = None;
        Ok(())
    }
}

struct TableState {
    name: String,
    columns: Vec<Column>,
    rows: u64,
    /// Rows were given for another table after it: it takes no more.
    left: bool,
}

/// A new file. Until it is finished nothing is at its path that was not there before.
pub struct NewFile {
    /// `None` once it is finished, or has failed.
    writer: Option<Writer<BufWriter<File>>>,
    /// The file it is written to, beside its place. It is removed when the file is given up; None once it is in its
    /// place, or given up.
    beside: Option<jazmin::Beside>,
    tables: Vec<TableState>,
    current: usize,
    /// The Arrow stream, or the CSV text, that is being given for the current table.
    arrow: RowsIn,
    finished: bool,
}

impl NewFile {
    pub fn create(path: &str, create: Create) -> Result<NewFile, Error> {
        let path = PathBuf::from(path);
        let tables = create.tables.iter().map(|table| TableState {
            name: table.name.clone(),
            columns: table.columns.clone(),
            rows: 0,
            left: false,
        });
        let tables = tables.collect();
        // Beside the file that is there, and its writer's alone while it is written (spec 11).
        let (beside, file) = jazmin::Beside::create(&path, None)?;
        let out = BufWriter::new(file);
        let writer = if create.named {
            Writer::with_tables(out, create.tables, &create.options)
        } else {
            let columns = create.tables.into_iter().next().map(|table| table.columns).unwrap_or_default();
            Writer::new(out, columns, &create.options)
        };
        match writer {
            Ok(writer) => Ok(NewFile {
                writer: Some(writer),
                beside: Some(beside),
                tables,
                current: 0,
                arrow: RowsIn::default(),
                finished: false,
            }),
            // What the core refuses, it refuses before anything is written: nothing is left (the file beside is
            // removed when it is dropped).
            Err(error) => Err(error),
        }
    }

    /// Sets a progress callback on the core writer, before any rows are written, so the whole write is reported. None
    /// leaves the writer as it is (the core has no way to unset one).
    pub fn on_progress(&mut self, progress: Option<ProgressCb>) -> Result<(), Error> {
        let writer = self.open()?;
        if let Some(progress) = progress {
            writer.on_progress(progress.into_fn());
        }
        Ok(())
    }

    /// The writer, while the file can still be written to.
    fn open(&mut self) -> Result<&mut Writer<BufWriter<File>>, Error> {
        let finished = self.finished;
        self.writer.as_mut().ok_or_else(|| {
            invalid(if finished {
                "The writer is finished: it takes nothing more"
            } else {
                "The writer failed earlier, and takes nothing more: free it"
            })
        })
    }

    /// Gives the file up after an error: it takes nothing more, and what was written beside its place is removed.
    fn fail<T>(&mut self, error: Error) -> Result<T, Error> {
        self.writer = None; // closes the file
        self.beside = None; // and removes it
        Err(error)
    }

    /// Stores a file in the file (spec 6.8): the bytes given, or those of the file at `from`, which is read a block at
    /// a time. One that the core refuses as not fit to store is not stored, and the writer goes on; after any other
    /// error (the file at `from` can't be read, the disk is full) what was written is of no use, and it is given up.
    pub fn file(&mut self, file: &jazmin::StoreFile, data: &[u8], from: Option<&str>) -> Result<(), Error> {
        let writer = self.open()?;
        let stored = match from {
            Some(from) => match File::open(from) {
                Ok(mut source) => writer.add_file_from(file, &mut source),
                // Not there, or not to be opened: nothing was written, and the writer goes on.
                Err(error) => return Err(Error::Io(error)),
            },
            None => writer.add_file(file, data),
        };
        match stored {
            Ok(()) => Ok(()),
            // Not fit to store: nothing of it was written.
            Err(error @ Error::Validation(_)) => Err(error),
            Err(error) => self.fail(error),
        }
    }

    /// A piece of an Arrow IPC stream, or of CSV text, with rows for a table.
    pub fn rows(&mut self, table: Option<&str>, how: &str, data: Piece) -> Result<(), Error> {
        self.open()?;
        if how != "insert" {
            return Err(invalid("how is \"insert\" for a new file"));
        }
        let index = match table {
            None => 0,
            Some(name) => {
                let found = self.tables.iter().position(|table| table.name == name);
                found.ok_or_else(|| invalid(format!("The file has no table '{name}'")))?
            }
        };
        match self.take(index, data) {
            Ok(()) => Ok(()),
            Err(error) => self.fail(error),
        }
    }

    fn take(&mut self, index: usize, data: Piece) -> Result<(), Error> {
        if index != self.current {
            let name = self.tables[index].name.clone();
            if self.tables[index].left {
                return Err(invalid(format!(
                    "Table '{name}' was left when rows were given for another: a table's rows are given one after another"
                )));
            }
            self.arrow.end()?;
            self.open()?.start_table(&name)?;
            self.tables[self.current].left = true;
            self.current = index;
        }
        let Some(writer) = self.writer.as_mut() else {
            return Err(invalid("The writer takes nothing more"));
        };
        let TableState { columns, rows, .. } = &mut self.tables[self.current];
        self.arrow.take(data, columns, &mut |row| {
            writer.write_row(row)?;
            *rows += 1;
            Ok(())
        })
    }

    /// Ends the file and puts it in its place. Gives what was written, table by table.
    pub fn finish(&mut self) -> Result<Json, Error> {
        self.open()?;
        match self.end() {
            Ok(()) => {
                self.finished = true;
                let number = |n: u64| Json::Number(n.to_string());
                let tables = self.tables.iter().map(|table| {
                    Json::Object(vec![
                        ("table".to_owned(), Json::String(table.name.clone())),
                        ("rowCount".to_owned(), number(table.rows)),
                        ("inserted".to_owned(), number(table.rows)),
                        ("updated".to_owned(), number(0)),
                        ("deleted".to_owned(), number(0)),
                    ])
                });
                Ok(Json::Array(tables.collect()))
            }
            Err(error) => self.fail(error),
        }
    }

    fn end(&mut self) -> Result<(), Error> {
        self.arrow.end()?;
        let Some(writer) = self.writer.take() else {
            return Err(invalid("The writer takes nothing more"));
        };
        let file = writer.finish()?.into_inner().map_err(|error| Error::Io(error.into_error()))?;
        // On storage before it is reported written (spec 11), and closed before it is moved: Windows asks that.
        file.sync_all()?;
        drop(file);
        match self.beside.take() {
            Some(beside) => beside.put_in_place(),
            None => Err(invalid("The writer takes nothing more")),
        }
    }
}

impl Drop for NewFile {
    fn drop(&mut self) {
        if !self.finished {
            self.writer = None; // closes the file
            self.beside = None; // and removes it
        }
    }
}

/// The columns of a table made for Arrow data: those of the schema at the start of `bytes`.
pub fn arrow_columns(bytes: &[u8]) -> Result<Vec<Column>, Error> {
    match arrow_piece(bytes)? {
        ArrowPiece::Schema(length) => ArrowSchema::read(&bytes[..length])?.columns(),
        ArrowPiece::More => Err(invalid("The Arrow data does not hold its schema whole")),
        _ => Err(invalid("The Arrow data does not start with its schema")),
    }
}
