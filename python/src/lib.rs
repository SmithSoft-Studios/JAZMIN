//! The Python module of JAZMIN: the Rust core (`rust/jazmin`) behind Python objects.
//!
//! Nothing of the format is decided here. This file opens files through the core, turns its values into Python
//! values and its errors into Python exceptions, and lets other Python threads run while the core reads.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::io::{BufWriter, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use pyo3::exceptions::{PyFutureWarning, PyImportError, PyOverflowError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyByteArray, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};

use ::jazmin as core;
use core::{
    Access, AccessState, AddFile, Codec, Column, ColumnGroup, Cursor, EditLimit, EditSettings, FileContent, FileLock, Grant, Granted, GroupFileActions,
    GroupPage, Index, JazminReaderCache, Json, Mask, MaskSettings, MaskShow, MaskedView, Online, OpenOptions, Package, Page, PdfMargin, PdfSettings, Query,
    Reveal, RevealMasked, SaveShape, ShapeOptions, StoreFile, Table, Type, Value, WriteOptions, WriteTable,
};

pyo3::create_exception!(
    jazmin,
    JazminError,
    pyo3::exceptions::PyException,
    "Any error of this library that is about a file or a request."
);
pyo3::create_exception!(jazmin, JazminFormatError, JazminError, "The file is not a JAZMIN file, or is damaged.");
pyo3::create_exception!(
    jazmin,
    JazminKeyError,
    JazminError,
    "No key, the wrong key or password, or a key for a file that has none."
);
pyo3::create_exception!(
    jazmin,
    JazminUnlockRequiredError,
    JazminKeyError,
    "The key is an online key: it opens the file only with an unlock token from the owner's key service."
);
pyo3::create_exception!(
    jazmin,
    JazminAccessExpiredError,
    JazminKeyError,
    "The key has expired, or the clock is behind the time the file was written."
);
pyo3::create_exception!(
    jazmin,
    JazminFileLockedError,
    JazminKeyError,
    "The embedded file is behind a lock that has not been opened: see Reader.unlock."
);
pyo3::create_exception!(
    jazmin,
    JazminValidationError,
    JazminError,
    "The request is wrong: an unknown column, table or operator, a row number out of range."
);
pyo3::create_exception!(
    jazmin,
    JazminUnsupportedError,
    JazminError,
    "This version of the library does not read this kind of file yet."
);

/// The core's error as a Python exception: one class for each kind, and the system's own for a file that cannot be
/// read (`FileNotFoundError`, `PermissionError` and the rest of `OSError`).
fn raise(error: core::Error) -> PyErr {
    match error {
        core::Error::Io(e) => e.into(),
        core::Error::Format(m) => JazminFormatError::new_err(m),
        core::Error::Key(m) => JazminKeyError::new_err(m),
        core::Error::UnlockRequired(m) => JazminUnlockRequiredError::new_err(m),
        core::Error::AccessExpired(m) => JazminAccessExpiredError::new_err(m),
        core::Error::FileLocked(m) => JazminFileLockedError::new_err(m),
        core::Error::Validation(m) => JazminValidationError::new_err(m),
        core::Error::Unsupported(m) => JazminUnsupportedError::new_err(m),
    }
}

fn invalid(message: impl Into<String>) -> PyErr {
    JazminValidationError::new_err(message.into())
}

/// An open file. Every reader of the file (one for each table asked for) and every iterator over its rows holds
/// this, so that `close()` on any reader closes the file for all of them.
struct File {
    reader: core::Reader,
    /// The tables asked for so far, by name: a table keeps what it has read of its own lists.
    tables: Mutex<HashMap<String, Arc<Table>>>,
}

impl File {
    fn table(&self, name: &str) -> PyResult<Arc<Table>> {
        let mut tables = self.tables.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(table) = tables.get(name) {
            return Ok(table.clone());
        }
        let table = Arc::new(self.reader.table(Some(name)).map_err(raise)?);
        tables.insert(name.to_owned(), table.clone());
        Ok(table)
    }
}

#[derive(Clone)]
struct Shared(Arc<Mutex<Option<Arc<File>>>>);

impl Shared {
    fn file(&self) -> PyResult<Arc<File>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| PyValueError::new_err("The file is closed"))
    }

    fn close(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
    }

    fn is_closed(&self) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).is_none()
    }
}

/// What turning values into Python values needs of Python's own library, looked up for each query when the first
/// value that needs it is made: a program that reads no decimal or time does not import `decimal` or `datetime`.
struct Convert {
    decimal: OnceLock<Py<PyAny>>,
    /// `datetime.timedelta`, and the start of 1970 in UTC.
    time: OnceLock<(Py<PyAny>, Py<PyAny>)>,
}

impl Convert {
    fn new(_py: Python<'_>) -> PyResult<Convert> {
        Ok(Convert {
            decimal: OnceLock::new(),
            time: OnceLock::new(),
        })
    }

    fn decimal<'a>(&'a self, py: Python<'_>) -> PyResult<&'a Py<PyAny>> {
        if let Some(decimal) = self.decimal.get() {
            return Ok(decimal);
        }
        let decimal = py.import("decimal")?.getattr("Decimal")?.unbind();
        Ok(self.decimal.get_or_init(|| decimal))
    }

    fn time<'a>(&'a self, py: Python<'_>) -> PyResult<&'a (Py<PyAny>, Py<PyAny>)> {
        if let Some(time) = self.time.get() {
            return Ok(time);
        }
        let datetime = py.import("datetime")?;
        let utc = datetime.getattr("timezone")?.getattr("utc")?;
        let time = (
            datetime.getattr("timedelta")?.unbind(),
            datetime.getattr("datetime")?.call1((1970, 1, 1, 0, 0, 0, 0, utc))?.unbind(),
        );
        Ok(self.time.get_or_init(|| time))
    }

    /// A value of a file as a Python value: `int`, `float`, `bool`, `str`, `bytes`, `decimal.Decimal`, a `datetime`
    /// in UTC, a `list`, a `dict` (an object by its fields' names; a `json` value as `json.loads` gives it), `None`.
    fn value<'py>(&self, py: Python<'py>, column: &Column, value: Value) -> PyResult<Bound<'py, PyAny>> {
        Ok(match value {
            Value::Null => py.None().into_bound(py),
            Value::Bool(b) => PyBool::new(py, b).to_owned().into_any(),
            Value::Int(i) => i.into_pyobject(py)?.into_any(),
            Value::Float(f) => PyFloat::new(py, f).into_any(),
            Value::Decimal(text) => self.decimal(py)?.bind(py).call1((text,))?,
            Value::String(text) => PyString::new(py, &text).into_any(),
            Value::DateTime(ms) => {
                // Whole numbers only, so that no millisecond is lost to rounding.
                let days = ms.div_euclid(86_400_000);
                let of_day = ms.rem_euclid(86_400_000);
                let (timedelta, epoch) = self.time(py)?;
                let since = timedelta.bind(py).call1((days, of_day / 1000, of_day % 1000 * 1000))?;
                epoch.bind(py).add(since).map_err(|_| {
                    PyOverflowError::new_err(format!(
                        "Column '{}' holds {}: Python's datetime holds the years 1 to 9999 only",
                        column.name,
                        core::datetime_text(ms)
                    ))
                })?
            }
            Value::Binary(bytes) => PyBytes::new(py, &bytes).into_any(),
            Value::Json(json) => json_value(py, &json)?,
            Value::List(items) => {
                let item = column.item.as_deref().unwrap_or(column);
                let list = PyList::empty(py);
                for value in items {
                    list.append(self.value(py, item, value)?)?;
                }
                list.into_any()
            }
            Value::Object(values) => {
                let object = PyDict::new(py);
                for (field, value) in column.fields.iter().zip(values) {
                    object.set_item(&field.name, self.value(py, field, value)?)?;
                }
                object.into_any()
            }
        })
    }
}

/// A JSON value as Python's `json.loads` gives it. A number with no fraction and no exponent is an `int` of any size.
fn json_value<'py>(py: Python<'py>, json: &Json) -> PyResult<Bound<'py, PyAny>> {
    Ok(match json {
        Json::Null => py.None().into_bound(py),
        Json::Bool(b) => PyBool::new(py, *b).to_owned().into_any(),
        Json::Number(text) if text.contains(['.', 'e', 'E']) => PyFloat::new(py, text.parse::<f64>().unwrap_or(f64::NAN)).into_any(),
        Json::Number(text) => match text.parse::<i64>() {
            Ok(i) => i.into_pyobject(py)?.into_any(),
            Err(_) => py.get_type::<PyInt>().call1((text.as_str(),))?,
        },
        Json::String(text) => PyString::new(py, text).into_any(),
        Json::Array(items) => {
            let list = PyList::empty(py);
            for item in items {
                list.append(json_value(py, item)?)?;
            }
            list.into_any()
        }
        Json::Object(members) => {
            let object = PyDict::new(py);
            for (name, value) in members {
                object.set_item(name, json_value(py, value)?)?;
            }
            object.into_any()
        }
    })
}

/// Values nested deeper than this in a filter are refused: a filter that holds itself would never end.
const MAX_FILTER_DEPTH: usize = 64;

/// A filter (spec 9), or a value in one, from Python. A `Decimal` goes as its digits, a `datetime` as its moment
/// (it must say its time zone, as text in a filter must), a `date` as that day.
fn filter_json(value: &Bound<'_, PyAny>, depth: usize) -> PyResult<Json> {
    if depth > MAX_FILTER_DEPTH {
        return Err(invalid("The filter is nested too deeply"));
    }
    if value.is_none() {
        return Ok(Json::Null);
    }
    if let Ok(b) = value.cast::<PyBool>() {
        return Ok(Json::Bool(b.is_true()));
    }
    if value.is_instance_of::<PyInt>() {
        return Ok(Json::Number(value.str()?.to_string()));
    }
    if let Ok(f) = value.cast::<PyFloat>() {
        let f = f.value();
        return if f.is_finite() {
            Ok(Json::Number(format!("{f:?}")))
        } else {
            Err(invalid("A filter cannot compare with NaN or an infinity"))
        };
    }
    if let Ok(text) = value.cast::<PyString>() {
        return Ok(Json::String(text.to_cow()?.into_owned()));
    }
    if let Ok(members) = value.cast::<PyDict>() {
        let mut out = Vec::with_capacity(members.len());
        for (name, member) in members.iter() {
            let name = name
                .cast::<PyString>()
                .map_err(|_| invalid("The names in a filter must be text"))?
                .to_cow()?
                .into_owned();
            out.push((name, filter_json(&member, depth + 1)?));
        }
        return Ok(Json::Object(out));
    }
    if value.is_instance_of::<PyList>() || value.is_instance_of::<PyTuple>() {
        return value
            .try_iter()?
            .map(|item| filter_json(&item?, depth + 1))
            .collect::<PyResult<_>>()
            .map(Json::Array);
    }
    let py = value.py();
    if value.is_instance(&py.import("decimal")?.getattr("Decimal")?)? {
        return Ok(Json::String(value.call_method1("__format__", ("f",))?.extract()?));
    }
    let datetime = py.import("datetime")?;
    if value.is_instance(&datetime.getattr("datetime")?)? {
        if value.call_method0("utcoffset")?.is_none() {
            return Err(invalid("A datetime in a filter must have a time zone (for example tzinfo=timezone.utc)"));
        }
        let utc = datetime.getattr("timezone")?.getattr("utc")?;
        let since = value.sub(datetime.getattr("datetime")?.call1((1970, 1, 1, 0, 0, 0, 0, utc))?)?;
        let part = |name: &str| since.getattr(name)?.extract::<i64>();
        return Ok(Json::Number(
            (part("days")? * 86_400_000 + part("seconds")? * 1000 + part("microseconds")? / 1000).to_string(),
        ));
    }
    if value.is_instance(&datetime.getattr("date")?)? {
        return Ok(Json::String(value.call_method0("isoformat")?.extract()?));
    }
    Err(PyTypeError::new_err(format!(
        "A filter cannot hold a value of type {}",
        value.get_type().name()?
    )))
}

/// The rows and columns a caller asks for. `offset` and `limit` are whole numbers that are not negative (spec 9.6):
/// a negative one is refused as the other libraries refuse it, and not with Python's error for a number that does not
/// fit (`OverflowError`), which is what it gave when these were taken as unsigned.
fn query(filter: Option<&Bound<'_, PyAny>>, select: Option<Vec<String>>, offset: i64, limit: Option<i64>, reverse: bool) -> PyResult<Query> {
    let rows = |given: i64, name: &str| u64::try_from(given).map_err(|_| invalid(format!("{name} must be a whole number that is not negative")));
    let (offset, limit) = (rows(offset, "offset")?, limit.map(|limit| rows(limit, "limit")).transpose()?);
    let filter = match filter {
        Some(filter) if !filter.is_none() => {
            if !filter.is_instance_of::<PyDict>() {
                return Err(PyTypeError::new_err("A filter is a dict, for example {'country': 'ZA', 'score': {'gt': 100}}"));
            }
            Some(filter_json(filter, 0)?)
        }
        _ => None,
    };
    Ok(Query {
        select,
        filter,
        offset,
        limit,
        reverse,
    })
}

/// A column as Python sees it: its name, type and whether it may be null; a list's item, an object's fields, and the
/// description and attributes when the file has them.
fn column_dict<'py>(py: Python<'py>, column: &Column) -> PyResult<Bound<'py, PyDict>> {
    let out = PyDict::new(py);
    out.set_item("name", &column.name)?;
    out.set_item("type", column.column_type.name())?;
    out.set_item("nullable", column.nullable)?;
    if let Some(description) = &column.description {
        out.set_item("description", description)?;
    }
    if let Some(attributes) = &column.attributes {
        out.set_item("attributes", json_value(py, attributes)?)?;
    }
    if let Some(item) = &column.item {
        out.set_item("item", column_dict(py, item)?)?;
    }
    if column.column_type == Type::Object {
        let fields = PyList::empty(py);
        for field in &column.fields {
            fields.append(column_dict(py, field)?)?;
        }
        out.set_item("fields", fields)?;
    }
    Ok(out)
}

/// The rows of a query. They are read a chunk of the table at a time, as they are asked for, so a large table does
/// not have to fit in memory.
#[pyclass(module = "jazmin")]
struct Rows {
    shared: Shared,
    /// The table as it was when the rows were asked for: the cursor is its own. A masked column unlocked since
    /// is a column of the tables taken after, not of these rows.
    table: Arc<Table>,
    cursor: Cursor,
    /// Each masked column as one column, when that was asked for and the table has any.
    view: Option<MaskedView>,
    columns: Vec<Column>,
    names: Vec<Py<PyString>>,
    python: Convert,
    /// The rows of the chunk last read that were not given yet.
    ready: std::vec::IntoIter<Vec<Value>>,
}

/// How masked columns are given: `masked` is 'merge' (each as one column, as viewers show it) or 'raw' (as the file
/// stores them, `None` here), and `reveal` says which unlocked ones give their values: True (all), False (none: what
/// they show) or the names of some.
fn reveal_of(masked: &str, reveal: Option<&Bound<'_, PyAny>>) -> PyResult<Option<RevealMasked>> {
    let all = || PyTypeError::new_err("reveal_masked is True, False or a list of column names");
    match masked {
        "raw" => Ok(None),
        "merge" => Ok(Some(match reveal {
            Some(given) if !given.is_none() => match given.cast::<PyBool>() {
                Ok(every) if every.is_true() => RevealMasked::All,
                Ok(_) => RevealMasked::Nothing,
                Err(_) if given.is_instance_of::<PyString>() => return Err(all()),
                Err(_) => RevealMasked::Only(given.extract::<Vec<String>>().map_err(|_| all())?),
            },
            _ => RevealMasked::All,
        })),
        _ => Err(invalid("masked is 'merge' (each masked column as one column) or 'raw' (as stored)")),
    }
}

impl Rows {
    /// `reveal`: each masked column as one column (see `reveal_of`); `None`: the columns as the file stores them.
    fn new(py: Python<'_>, reader: &Reader, query: &Query, reveal: Option<&RevealMasked>) -> PyResult<Rows> {
        let table = reader.shared.file()?.table(&reader.table)?;
        let view = match reveal {
            Some(reveal) => table.masked_view(query.select.as_deref(), reveal).map_err(raise)?,
            None => None,
        };
        let cursor = match &view {
            Some(view) => table.cursor(&view.query(query)),
            None => table.cursor(query),
        };
        let cursor = cursor.map_err(raise)?;
        let columns = match &view {
            Some(view) => view.columns().to_vec(),
            None => cursor.columns().to_vec(),
        };
        Ok(Rows {
            view,
            shared: reader.shared.clone(),
            table,
            names: columns.iter().map(|c| PyString::intern(py, &c.name).unbind()).collect(),
            columns,
            cursor,
            python: Convert::new(py)?,
            ready: Vec::new().into_iter(),
        })
    }

    /// The next chunk's rows, read while other Python threads run. `false` after the last.
    fn read(&mut self, py: Python<'_>) -> PyResult<bool> {
        // A closed file gives no more rows.
        let _open = self.shared.file()?;
        let (table, cursor) = (&self.table, &mut self.cursor);
        match py.detach(|| table.next_rows(cursor)).map_err(raise)? {
            Some(rows) => {
                self.ready = rows.into_iter();
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// A row as it is given: through the view, when each masked column is one column.
    fn given(&self, values: Vec<Value>) -> Vec<Value> {
        match &self.view {
            Some(view) => view.row(values),
            None => values,
        }
    }
}

#[pymethods]
impl Rows {
    /// The names of the columns of each row, in order.
    #[getter]
    fn columns(&self) -> Vec<String> {
        self.columns.iter().map(|c| c.name.clone()).collect()
    }

    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__<'py>(&mut self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        loop {
            if let Some(values) = self.ready.next() {
                let values = self.given(values);
                let row = PyDict::new(py);
                for ((name, column), value) in self.names.iter().zip(&self.columns).zip(values) {
                    row.set_item(name.bind(py), self.python.value(py, column, value)?)?;
                }
                return Ok(Some(row));
            }
            if !self.read(py)? {
                return Ok(None);
            }
        }
    }
}

/// A single embedded file streamed block by block, as `Reader.open_file` gives it: an iterator whose items are
/// the file's blocks as `bytes`, in order. Only about one block is held in memory at a time. The file's SHA-256 is
/// checked after the last block, so a damaged file raises `JazminFormatError` at the end of the stream.
#[pyclass(module = "jazmin")]
struct FileBlocks(Mutex<core::FileBlocks>);

#[pymethods]
impl FileBlocks {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyBytes>>> {
        let next = py
            .detach(|| self.0.lock().unwrap_or_else(PoisonError::into_inner).next().transpose())
            .map_err(raise)?;
        Ok(next.map(|bytes| PyBytes::new(py, &bytes)))
    }
}

/// A lock as `Reader.locks` gives it.
fn lock_dict<'py>(py: Python<'py>, lock: &core::LockInfo) -> PyResult<Bound<'py, PyDict>> {
    let out = PyDict::new(py);
    out.set_item("id", &lock.id)?;
    out.set_item("kind", lock.kind.name())?;
    out.set_item("unlocked", lock.unlocked)?;
    out.set_item("key_service", &lock.key_service)?;
    Ok(out)
}

/// One table of an open file.
#[pyclass(module = "jazmin")]
struct Reader {
    shared: Shared,
    table: String,
}

impl Reader {
    /// A shape run to JSON, or with `root` to XML under a root element of that name.
    fn run_shape(&self, py: Python<'_>, shape: &Bound<'_, PyAny>, filter: Option<&Bound<'_, PyAny>>, pretty: bool, root: Option<&str>) -> PyResult<String> {
        let (file, table) = self.open_table()?;
        let options = ShapeOptions {
            filter: query(filter, None, 0, None, false)?.filter,
            pretty,
        };
        if shape.is_instance_of::<PyString>() {
            let name: String = shape.extract()?;
            let run = || match root {
                Some(root) => file.reader.saved_shape_xml(&name, &options, root),
                None => file.reader.saved_shape_json(&name, &options),
            };
            return py.detach(run).map_err(raise);
        }
        if !shape.is_instance_of::<PyDict>() {
            return Err(PyTypeError::new_err(
                "A shape is a dict, for example {'$rows': {'id': 'id'}, '$limit': 10}, or the name of a saved shape",
            ));
        }
        // The dict as JSON text, by Python's own json module: members stay in their order.
        let arguments = PyDict::new(py);
        arguments.set_item("allow_nan", false)?;
        let text: String = py.import("json")?.call_method("dumps", (shape,), Some(&arguments))?.extract()?;
        let shape = Json::parse(&text).ok_or_else(|| PyValueError::new_err("The shape could not be read as JSON"))?;
        let run = || match root {
            Some(root) => table.shape_xml(&shape, &options, root),
            None => table.shape_json(&shape, &options),
        };
        py.detach(run).map_err(raise)
    }

    fn open_table(&self) -> PyResult<(Arc<File>, Arc<Table>)> {
        let file = self.shared.file()?;
        let table = file.table(&self.table)?;
        Ok((file, table))
    }

    /// The rows of a query as an Arrow IPC stream; with `masked` 'merge', each masked column as one column (see
    /// `reveal_of`).
    #[allow(clippy::too_many_arguments)]
    fn arrow_stream(
        &self,
        py: Python<'_>,
        filter: Option<&Bound<'_, PyAny>>,
        select: Option<Vec<String>>,
        offset: i64,
        limit: Option<i64>,
        reverse: bool,
        masked: &str,
        reveal_masked: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Vec<u8>> {
        let reveal = reveal_of(masked, reveal_masked)?;
        let (_file, table) = self.open_table()?;
        let query = query(filter, select, offset, limit, reverse)?;
        py.detach(|| match &reveal {
            Some(reveal) => table.arrow_merged(&query, reveal),
            None => table.arrow(&query),
        })
        .map_err(raise)
    }
}

#[pymethods]
impl Reader {
    /// The names of the file's tables, in order. A file with one unnamed table gives `[""]`.
    #[getter]
    fn tables(&self) -> PyResult<Vec<String>> {
        Ok(self.shared.file()?.reader.tables().into_iter().map(str::to_owned).collect())
    }

    /// The name of this reader's table.
    #[getter]
    fn name(&self) -> &str {
        &self.table
    }

    /// The table's columns in order: each a dict with `name`, `type` and `nullable`; `item` for a list, `fields` for
    /// an object, and `description` and `attributes` when the file has them.
    #[getter]
    fn columns<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let (_, table) = self.open_table()?;
        let out = PyList::empty(py);
        for column in table.columns() {
            out.append(column_dict(py, column)?)?;
        }
        Ok(out)
    }

    /// How many rows the table has, deleted rows left out.
    #[getter]
    fn row_count(&self) -> PyResult<u64> {
        Ok(self.open_table()?.1.row_count())
    }

    /// The file's metadata, as `json.loads` gives it.
    #[getter]
    fn metadata<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_value(py, self.shared.file()?.reader.metadata())
    }

    /// The links the file declares between its tables (spec 6.6): a list of dicts `{"name", "from": {"table",
    /// "columns"}, "to": {"table", "columns"}}`, `table` `""` for a file's one unnamed table. Empty when it has none.
    #[getter]
    fn links<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_value(py, &core::Link::list_json(&self.shared.file()?.reader.links()))
    }

    /// Each declared link checked against the rows this key sees: a list of dicts with `name`, `from`, `to`,
    /// `rows` (the rows of `from`), `empty` (rows with no value to link by), `missing` (rows whose link finds no
    /// row), `examples` (the link values of the first `limit` of them, each a list), `duplicate_targets` (target
    /// keys more than one row has), `duplicate_examples` and `method`: `"merge"` when both tables are sorted by
    /// the link and were read side by side, else `"hash"`. Only the link columns are read, a chunk at a time.
    #[pyo3(signature = (limit=10))]
    fn check_links<'py>(&self, py: Python<'py>, limit: usize) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let file = self.shared.file()?;
        let reader = &file.reader;
        let checks = py.detach(|| reader.check_links(limit)).map_err(raise)?;
        let convert = Convert::new(py)?;
        checks
            .into_iter()
            .map(|check| {
                let out = PyDict::new(py);
                let side = |side: &core::LinkSide| -> PyResult<Bound<'py, PyDict>> {
                    let out = PyDict::new(py);
                    out.set_item("table", &side.table)?;
                    out.set_item("columns", &side.columns)?;
                    Ok(out)
                };
                // Values as the rows give them, by the columns of the side they are of.
                let values = |side: &core::LinkSide, rows: Vec<Vec<Value>>| -> PyResult<Vec<Vec<Bound<'py, PyAny>>>> {
                    let table = reader.table(Some(&side.table)).map_err(raise)?;
                    let columns: Vec<Column> = side
                        .columns
                        .iter()
                        .map(|name| table.columns().iter().find(|column| column.name == *name).cloned().expect("a link's column"))
                        .collect();
                    rows.into_iter()
                        .map(|row| row.into_iter().zip(&columns).map(|(value, column)| convert.value(py, column, value)).collect())
                        .collect()
                };
                out.set_item("name", &check.link.name)?;
                out.set_item("from", side(&check.link.from)?)?;
                out.set_item("to", side(&check.link.to)?)?;
                out.set_item("rows", check.rows)?;
                out.set_item("empty", check.empty)?;
                out.set_item("missing", check.missing)?;
                out.set_item("examples", values(&check.link.from, check.examples)?)?;
                out.set_item("duplicate_targets", check.duplicate_targets)?;
                out.set_item("duplicate_examples", values(&check.link.to, check.duplicate_examples)?)?;
                out.set_item("method", check.method.name())?;
                Ok(out)
            })
            .collect()
    }

    /// The file's versions, newest first (spec 11.3): each a dict with `version` (0 is the full write, *k* the file
    /// after *k* appends), `written_at` (a `datetime` with a time zone), `note` (the version's note, or None) and
    /// `rows` (a list of `{"table", "rows"}` dicts, each table's live row count). Open an earlier version with
    /// `jazmin.open(..., as_of=k)`. For an access-controlled file this needs the owner key.
    fn versions<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let file = self.shared.file()?;
        let versions = py.detach(|| file.reader.versions()).map_err(raise)?;
        let convert = Convert::new(py)?;
        versions
            .into_iter()
            .map(|version| {
                let out = PyDict::new(py);
                out.set_item("version", version.version)?;
                out.set_item("written_at", moment_or_none(py, &convert, Some(version.written_at))?)?;
                out.set_item("note", version.note)?;
                let rows = PyList::empty(py);
                for (table, count) in version.rows {
                    let entry = PyDict::new(py);
                    entry.set_item("table", table)?;
                    entry.set_item("rows", count)?;
                    rows.append(entry)?;
                }
                out.set_item("rows", rows)?;
                Ok(out)
            })
            .collect()
    }

    /// Whether the file needs a key or a password.
    #[getter]
    fn encrypted(&self) -> PyResult<bool> {
        Ok(self.shared.file()?.reader.is_encrypted())
    }

    /// The PBKDF2 rounds of a file encrypted with a password (spec 7.2); None for any other file.
    #[getter]
    fn kdf_iterations(&self) -> PyResult<Option<u32>> {
        Ok(self.shared.file()?.reader.password_iterations())
    }

    /// The columns the table is sorted by; empty when it has none. With another text order, the keys before the
    /// first that compares text in another way.
    #[getter]
    fn sorted_by(&self) -> PyResult<Vec<String>> {
        Ok(self.open_table()?.1.sorted_by().to_vec())
    }

    /// The table's order when it compares text in other ways (spec 6.7): each key a dict with its `column`, and
    /// `nocase` and `natural` when they are true. Empty when the order is `sorted_by`'s.
    #[getter]
    fn sort<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let (_, table) = self.open_table()?;
        let out = PyList::empty(py);
        for key in table.sort() {
            let entry = PyDict::new(py);
            entry.set_item("column", &key.column)?;
            if key.nocase {
                entry.set_item("nocase", true)?;
            }
            if key.natural {
                entry.set_item("natural", true)?;
            }
            out.append(entry)?;
        }
        Ok(out)
    }

    /// The table's indexes: each a dict with `column` and `kind` (`sorted` or `trigram`).
    #[getter]
    fn indexes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let (_, table) = self.open_table()?;
        let out = PyList::empty(py);
        for index in table.indexes() {
            let entry = PyDict::new(py);
            entry.set_item("column", index.column)?;
            entry.set_item("kind", index.kind)?;
            out.append(entry)?;
        }
        Ok(out)
    }

    /// What a reader must understand to read the file (spec 12).
    #[getter]
    fn reader_features(&self) -> PyResult<Vec<String>> {
        Ok(self.shared.file()?.reader.reader_features().to_vec())
    }

    /// What a writer must understand to add to the file (spec 12).
    #[getter]
    fn writer_features(&self) -> PyResult<Vec<String>> {
        Ok(self.shared.file()?.reader.writer_features().to_vec())
    }

    /// Whether `close()` was called on this reader, or on another reader of the same file.
    #[getter]
    fn closed(&self) -> bool {
        self.shared.is_closed()
    }

    /// A reader of another table of the same file (the first without a name). Closing either closes the file.
    #[pyo3(signature = (name=None))]
    fn table(&self, name: Option<&str>) -> PyResult<Reader> {
        let file = self.shared.file()?;
        let name = match name {
            Some(name) => name.to_owned(),
            None => file.reader.tables().first().map(|n| (*n).to_owned()).unwrap_or_default(),
        };
        file.table(&name)?;
        Ok(Reader {
            shared: self.shared.clone(),
            table: name,
        })
    }

    /// Whether the file at this reader's path is no longer the version it opened (spec 11.2): an append added a
    /// version, or `update`, `compact` or a key rotation replaced it, or a copy with another version was put in its
    /// place. A file that is gone counts as changed; an unfinished append does not. Cheap: the file's id, size, last
    /// 44 bytes and header are compared with what the reader opened. A reader opened from bytes has no path and
    /// raises `JazminValidationError`.
    fn changed(&self, py: Python<'_>) -> PyResult<bool> {
        let file = self.shared.file()?;
        py.detach(|| file.reader.changed()).map_err(raise)
    }

    /// This reader when the file is unchanged (see `changed`); otherwise a new reader of the new version, opened from
    /// the same path with the same options and reading the same table. This reader keeps its version until it is
    /// closed. A refresh that cannot open the new version (a revoked or expired key, a damaged file) raises what
    /// `open` would and leaves this reader working. A reader opened from bytes raises `JazminValidationError`.
    fn refresh(slf: Bound<'_, Self>) -> PyResult<Py<Reader>> {
        let py = slf.py();
        let (file, table) = {
            let this = slf.borrow();
            (this.shared.file()?, this.table.clone())
        };
        if !py.detach(|| file.reader.changed()).map_err(raise)? {
            return Ok(slf.unbind()); // the same reader object, as JavaScript and .NET return
        }
        let refreshed = py.detach(|| file.reader.refresh()).map_err(raise)?;
        let new_file = Arc::new(File {
            reader: refreshed,
            tables: Mutex::new(HashMap::new()),
        });
        new_file.table(&table)?;
        Py::new(
            py,
            Reader {
                shared: Shared(Arc::new(Mutex::new(Some(new_file)))),
                table,
            },
        )
    }

    /// Every row, as a dict by column name, in file order. `select` names the columns to give; `offset` and `limit`
    /// count rows; `reverse=True` gives the last row first. With `masked='merge'` each masked column is one column,
    /// as viewers show it (see `masked_view`), and `reveal_masked` says which unlocked ones give their values: True
    /// (all), False (none) or a list of names. The default, `masked='raw'`, gives the columns as the file stores them.
    #[pyo3(signature = (*, select=None, offset=0, limit=None, reverse=false, masked="raw", reveal_masked=None))]
    #[allow(clippy::too_many_arguments)]
    fn rows(
        &self,
        py: Python<'_>,
        select: Option<Vec<String>>,
        offset: i64,
        limit: Option<i64>,
        reverse: bool,
        masked: &str,
        reveal_masked: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Rows> {
        let reveal = reveal_of(masked, reveal_masked)?;
        Rows::new(py, self, &query(None, select, offset, limit, reverse)?, reveal.as_ref())
    }

    /// The table with each masked column as one column, as viewers show it and `to_csv` writes it: None when the key
    /// was granted none of the table's masked columns, else `{'columns': [...], 'select': [...]}`. `columns` are the
    /// columns of that view, as `columns` gives a table's: a masked column where it was defined, as text unless its
    /// lock is open and it is revealed; its shown and unmasked columns are not among them. `select` names the stored
    /// columns the view reads. A row's value in a masked column is its unmasked value when it has one, else its
    /// value when the column is unlocked and revealed, else what it shows (its shown column, or '••••'). `select`
    /// here names the view's columns, in the order wanted; `reveal` is True, False or a list of column names.
    /// `find(..., masked='merge')` and `rows(masked='merge')` give the rows.
    #[pyo3(signature = (select=None, reveal=None))]
    fn masked_view<'py>(&self, py: Python<'py>, select: Option<Vec<String>>, reveal: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let (_, table) = self.open_table()?;
        let reveal = reveal_of("merge", reveal)?.unwrap_or_default();
        let Some(view) = table.masked_view(select.as_deref(), &reveal).map_err(raise)? else {
            return Ok(None);
        };
        let columns = PyList::empty(py);
        for column in view.columns() {
            columns.append(column_dict(py, column)?)?;
        }
        let out = PyDict::new(py);
        out.set_item("columns", columns)?;
        out.set_item("select", view.select())?;
        Ok(Some(out))
    }

    /// The rows a filter selects (the format's filter language, as a dict), in file order. See `rows` for the rest.
    /// A filter names the columns as the file stores them, also with `masked='merge'`.
    #[pyo3(signature = (filter=None, *, select=None, offset=0, limit=None, reverse=false, masked="raw", reveal_masked=None))]
    #[allow(clippy::too_many_arguments)]
    fn find(
        &self,
        py: Python<'_>,
        filter: Option<&Bound<'_, PyAny>>,
        select: Option<Vec<String>>,
        offset: i64,
        limit: Option<i64>,
        reverse: bool,
        masked: &str,
        reveal_masked: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Rows> {
        let reveal = reveal_of(masked, reveal_masked)?;
        Rows::new(py, self, &query(filter, select, offset, limit, reverse)?, reveal.as_ref())
    }

    /// How many rows a filter selects; every row without one.
    #[pyo3(signature = (filter=None))]
    fn count(&self, py: Python<'_>, filter: Option<&Bound<'_, PyAny>>) -> PyResult<u64> {
        let (_, table) = self.open_table()?;
        let filter = query(filter, None, 0, None, false)?.filter;
        py.detach(|| table.count(filter.as_ref())).map_err(raise)
    }

    /// One row by its number, from 0. A deleted row, or a number past the end, is a `JazminValidationError`.
    fn get<'py>(&self, py: Python<'py>, row: u64) -> PyResult<Bound<'py, PyDict>> {
        let (_, table) = self.open_table()?;
        let values = py.detach(|| table.get(row)).map_err(raise)?;
        let python = Convert::new(py)?;
        let out = PyDict::new(py);
        for (column, value) in table.columns().iter().zip(values) {
            out.set_item(&column.name, python.value(py, column, value)?)?;
        }
        Ok(out)
    }

    /// Runs an export shape (spec 10.4) and gives its JSON as text: a template, as a dict, that turns this table's
    /// rows into nested JSON, with lists, groups, sorts, limits and totals; or the name of a saved shape (see
    /// `shapes`), which reads the table it was saved for. `filter` narrows the rows the shape is given. With
    /// `pretty` the text is indented by two spaces and ends with a line break. The shape is checked before any row is
    /// read: a mistake is a `JazminValidationError` that names its place. Numbers are written exactly (an int of any
    /// size, a decimal with its digits), so `json.loads(text, parse_float=decimal.Decimal)` loses nothing. A shape
    /// can link to the file's other tables (`$from`): each is read once, with the same key.
    #[pyo3(signature = (shape, *, filter=None, pretty=false))]
    fn to_json(&self, py: Python<'_>, shape: &Bound<'_, PyAny>, filter: Option<&Bound<'_, PyAny>>, pretty: bool) -> PyResult<String> {
        self.run_shape(py, shape, filter, pretty, None)
    }

    /// Runs an export shape (spec 10.4) and gives its XML as text: as `to_json`, with the same shapes. After the
    /// XML declaration, an element named `root` holds the shape's value: an object's members are child elements, a
    /// list is an element whose items are child elements (`item`, or the list's `$xmlItem`), and other values are
    /// text. A null, a float that is not finite and a `$one` that links no row are left out. A name that is not an
    /// XML name is written as `<field name="...">`. A value with a character XML 1.0 cannot hold, and a `root` that
    /// is not an XML name, are a `JazminValidationError`.
    #[pyo3(signature = (shape, *, filter=None, root="export"))]
    fn to_xml(&self, py: Python<'_>, shape: &Bound<'_, PyAny>, filter: Option<&Bound<'_, PyAny>>, root: &str) -> PyResult<String> {
        self.run_shape(py, shape, filter, false, Some(root))
    }

    /// A JSON Schema (draft 2020-12), as a dict, describing the JSON `to_json` gives for a shape (spec 5.4, 10.4):
    /// the shape as a dict, or the name of a saved shape (see `shapes`). No row is read: the shape is checked as
    /// `to_json` checks it (a mistake is a `JazminValidationError` that names its place), then its output is
    /// described. Objects list every member as required and allow no others; a column's value has the column's JSON
    /// type, plus null when the column is nullable, when it is a float (a value that is not finite is null), or when
    /// it is read from a set that may be empty (the root). A link (`$from`) is described from the linked table.
    fn shape_schema<'py>(&self, py: Python<'py>, shape: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let (file, table) = self.open_table()?;
        if shape.is_instance_of::<PyString>() {
            let name: String = shape.extract()?;
            let schema = py.detach(|| file.reader.saved_shape_schema(&name)).map_err(raise)?;
            return json_value(py, &schema);
        }
        if !shape.is_instance_of::<PyDict>() {
            return Err(PyTypeError::new_err(
                "A shape is a dict, for example {'$rows': {'id': 'id'}, '$limit': 10}, or the name of a saved shape",
            ));
        }
        // The dict as JSON text, by Python's own json module: members stay in their order.
        let arguments = PyDict::new(py);
        arguments.set_item("allow_nan", false)?;
        let text: String = py.import("json")?.call_method("dumps", (shape,), Some(&arguments))?.extract()?;
        let shape = Json::parse(&text).ok_or_else(|| PyValueError::new_err("The shape could not be read as JSON"))?;
        let schema = py.detach(|| table.shape_schema(&shape)).map_err(raise)?;
        json_value(py, &schema)
    }

    /// A JSON Schema (draft 2020-12), as a dict, describing one row of this table from its columns (spec 5.4): a
    /// property per column, nested lists and objects walked, every non-nullable column in `required`, and a nullable
    /// column (or a float, which is null when not finite) with null added to its type. Derived from the columns the
    /// key sees: no row is read and no shape is checked. The same schema in every JAZMIN library.
    fn json_schema<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let (_file, table) = self.open_table()?;
        let schema = py.detach(|| table.json_schema());
        json_value(py, &schema)
    }

    /// The rows as CSV (spec 10.2, RFC 4180): a header of the columns' names, then a record for each row. Given
    /// as text; with `path` it is written to that file as UTF-8, a block at a time whatever the number of rows, and
    /// the number of rows is given. `filter`, `select`, `offset`, `limit` and `reverse` choose the rows and columns
    /// as `find` does. A null is an empty field and the empty text is `""`; a field is in quotes when it has a
    /// quote, a line end, the delimiter or white space at an end. A datetime is ISO 8601 in UTC, binary is Base64,
    /// and a json, list or object value is JSON text. `delimiter` is one character and `newline` ends each record.
    /// A masked column is written as one column, as viewers show it (`masked='merge'`, see `masked_view`): an
    /// unlocked one with its values, or with `reveal_masked=False` (or a list of the columns to reveal) with what
    /// they show. `masked='raw'` writes the columns as the file stores them.
    #[pyo3(signature = (path=None, *, filter=None, select=None, offset=0, limit=None, reverse=false, delimiter=",", newline="\r\n", masked="merge", reveal_masked=None))]
    #[allow(clippy::too_many_arguments)]
    fn to_csv<'py>(
        &self,
        py: Python<'py>,
        path: Option<PathBuf>,
        filter: Option<&Bound<'_, PyAny>>,
        select: Option<Vec<String>>,
        offset: i64,
        limit: Option<i64>,
        reverse: bool,
        delimiter: &str,
        newline: &str,
        masked: &str,
        reveal_masked: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        csv_delimiter(delimiter)?;
        let reveal = reveal_of(masked, reveal_masked)?;
        let (_, table) = self.open_table()?;
        let query = query(filter, select, offset, limit, reverse)?;
        match path {
            None => {
                let text = py.detach(|| {
                    let mut out = Vec::new();
                    core::write_csv(&table, &query, delimiter, newline, reveal.as_ref(), &mut out)?;
                    Ok(String::from_utf8(out).expect("CSV made of text is text"))
                });
                Ok(text.map_err(raise)?.into_pyobject(py)?.into_any())
            }
            Some(path) => {
                let rows = py.detach(|| {
                    let mut out = LazyFile::new(&path);
                    match core::write_csv(&table, &query, delimiter, newline, reveal.as_ref(), &mut out) {
                        Ok(rows) => out.done().map(|()| rows),
                        Err(error) => {
                            out.give_up(); // the file that was there stays, and none is left where none was
                            Err(error)
                        }
                    }
                });
                Ok(rows.map_err(raise)?.into_pyobject(py)?.into_any())
            }
        }
    }

    /// The saved export shapes this key can use (spec 6.8), in the order of their names: a list of dicts with
    /// `name`, `description` (or `None`), `default` (whether it is the one to offer first), `table` (the table it
    /// reads; `None` is the file's first table) and `shape`, the export shape as a dict. Empty when the file has
    /// none. A shape that uses a column this key cannot see is left out.
    #[getter]
    fn shapes<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let file = self.shared.file()?;
        let shapes = py.detach(|| file.reader.shapes().map(<[jazmin::SavedShape]>::to_vec)).map_err(raise)?;
        shapes
            .iter()
            .map(|s| {
                let out = PyDict::new(py);
                out.set_item("name", &s.name)?;
                out.set_item("description", s.description.as_deref())?;
                out.set_item("default", s.default)?;
                out.set_item("table", s.table.as_deref())?;
                out.set_item("shape", json_value(py, &s.shape)?)?;
                Ok(out)
            })
            .collect()
    }

    /// The file's package settings (spec 6.8), a dict as the file holds them: what a viewer shows and how
    /// (`entry`, `title`, `pages`, page settings for PDFs and more). `None` for a file with none. Every key reads them.
    #[getter]
    fn package<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        let file = self.shared.file()?;
        let settings = py.detach(|| file.reader.package()).map_err(raise)?;
        settings.map(|settings| json_value(py, &settings)).transpose()
    }

    /// The embedded files this key sees, in the order of their paths: a list of dicts with `path`, `type` (the
    /// media type), `size` in bytes, `sha256` (hex) and `actions`: what viewers may do with the file, a dict of
    /// `open`, `save`, `print`, `image`, `list` (each `True` or `False`) and `pdf` (`True`, `False` or page
    /// settings). An action that is not there is allowed. `lock` is the id of the lock the file is behind, or
    /// `None`: a locked file is read once `unlock` has opened its lock. For a shared file the owner also reads
    /// `groups` (the file's groups; present too for files that are not shared, where `*` means everyone) and, when
    /// the groups' actions differ, `group_actions` (a dict of each group's actions by its name); any key that sees
    /// a page file reads its `page` (spec 6.8). These keys are left out when they are not set. Empty when the file
    /// has none.
    #[getter]
    fn files<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let file = self.shared.file()?;
        let files = py.detach(|| file.reader.files()).map_err(raise)?;
        files
            .iter()
            .map(|f| {
                let out = PyDict::new(py);
                out.set_item("path", &f.path)?;
                out.set_item("type", &f.media_type)?;
                out.set_item("size", f.size)?;
                out.set_item("sha256", &f.sha256)?;
                out.set_item("actions", json_value(py, &f.actions)?)?;
                out.set_item("lock", &f.lock)?;
                if let Some(groups) = &f.groups {
                    out.set_item("groups", groups)?;
                }
                if let Some(group_actions) = &f.group_actions {
                    out.set_item("group_actions", json_value(py, group_actions)?)?;
                }
                if let Some(page) = &f.page {
                    out.set_item("page", json_value(py, page)?)?;
                }
                Ok(out)
            })
            .collect()
    }

    /// The locks this key sees, in the order of their ids: those of the embedded files it sees and of the
    /// masked columns it was granted. A list of dicts with `id`, `kind` (`"password"`, `"online"` or `"both"`),
    /// `unlocked` (always `True` with the owner key) and `key_service`: for a lock that needs an unlock token,
    /// the address a viewer gets it from, or `None`.
    #[getter]
    fn locks<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let file = self.shared.file()?;
        let locks = py.detach(|| file.reader.locks()).map_err(raise)?;
        locks.iter().map(|l| lock_dict(py, l)).collect()
    }

    /// How this table is shared with access keys, as the key that opened the file is told: `None` for a file that is
    /// not shared. Else a dict with `is_owner`, `partition_by`, `column_groups`, `visible_partitions` and
    /// `visible_column_groups`. With an access key also `key_id` (its id, as the owner's grants list it),
    /// `online`, `expires` (a `datetime` or `None`), `edit` (its limit on what it sends back: a dict of
    /// `columns`, `add` and `delete`, those it has, or `None`) and `edit_lost`. With the owner key also
    /// `grants`, a list of dicts with `key_id`, `rows`, `columns` and `files` (each `'*'` or a list of names;
    /// `files` is `None` when the grant names none), `label`, `mode` (`'offline'` or `'online'`), `expires`,
    /// `edit`, `edit_lost` and `edit_unreadable`; and `group_columns`, the columns of each column group. A grant
    /// is named by its key's id (see `access_key_id`): no key is ever given.
    #[getter]
    fn access<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let (_file, table) = self.open_table()?;
        let Some(info) = py.detach(|| table.access()).map_err(raise)? else {
            return Ok(None);
        };
        let python = Convert::new(py)?;
        let granted = |granted: &Granted| -> PyResult<Bound<'py, PyAny>> {
            match granted {
                Granted::All => Ok(PyString::new(py, "*").into_any()),
                Granted::Named(names) => Ok(PyList::new(py, names)?.into_any()),
            }
        };
        let limit = |limit: &Option<EditLimit>| -> PyResult<Option<Bound<'py, PyDict>>> {
            let Some(limit) = limit else { return Ok(None) };
            let out = PyDict::new(py);
            if let Some(columns) = &limit.columns {
                out.set_item("columns", columns)?;
            }
            if let Some(add) = limit.add {
                out.set_item("add", add)?;
            }
            if let Some(delete) = limit.delete {
                out.set_item("delete", delete)?;
            }
            Ok(Some(out))
        };
        let out = PyDict::new(py);
        out.set_item("is_owner", info.is_owner)?;
        out.set_item("partition_by", info.partition_by.as_deref())?;
        out.set_item("column_groups", &info.column_groups)?;
        out.set_item("visible_partitions", &info.visible_partitions)?;
        out.set_item("visible_column_groups", &info.visible_column_groups)?;
        if let Some(key) = &info.key {
            out.set_item("key_id", &key.key_id)?;
            out.set_item("online", key.online)?;
            out.set_item("expires", moment_or_none(py, &python, key.expires)?)?;
            out.set_item("edit", limit(&key.edit)?)?;
            out.set_item("edit_lost", key.edit_lost)?;
        }
        if let Some(owner) = &info.owner {
            let grants = PyList::empty(py);
            for grant in &owner.grants {
                let one = PyDict::new(py);
                one.set_item("key_id", &grant.key_id)?;
                one.set_item("rows", granted(&grant.rows)?)?;
                one.set_item("columns", granted(&grant.columns)?)?;
                one.set_item("label", grant.label.as_deref())?;
                one.set_item("mode", if grant.online { "online" } else { "offline" })?;
                one.set_item("expires", moment_or_none(py, &python, grant.expires)?)?;
                one.set_item("files", grant.files.as_ref().map(&granted).transpose()?)?;
                one.set_item("edit", limit(&grant.edit)?)?;
                one.set_item("edit_lost", grant.edit_lost)?;
                one.set_item("edit_unreadable", grant.edit_unreadable)?;
                grants.append(one)?;
            }
            out.set_item("grants", grants)?;
            let groups = PyDict::new(py);
            for (group, columns) in &owner.group_columns {
                groups.set_item(group, columns)?;
            }
            out.set_item("group_columns", groups)?;
        }
        Ok(Some(out))
    }

    /// This table's masked columns that the key was granted, in the order of the table's columns: a list of
    /// dicts with `column`, `type`, `group` (the column group it is kept in), `lock` (a dict as in `locks`),
    /// `shown` (the column with what its values show, or `None`), `unmasked` (the column with its values in the
    /// rows that are not masked, or `None`) and `at` (its place among `columns`, now or once unlocked). A masked
    /// column is not in `columns`, and rows do not have it, until `unlock` opens its lock.
    #[getter]
    fn masked<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let (_file, table) = self.open_table()?;
        let masked = py.detach(|| table.masked()).map_err(raise)?;
        masked
            .iter()
            .map(|m| {
                let out = PyDict::new(py);
                out.set_item("column", &m.column)?;
                out.set_item("type", &m.type_name)?;
                out.set_item("group", &m.group)?;
                out.set_item("lock", lock_dict(py, &m.lock)?)?;
                out.set_item("shown", &m.shown)?;
                out.set_item("unmasked", &m.unmasked)?;
                out.set_item("at", m.at)?;
                Ok(out)
            })
            .collect()
    }

    /// Opens a lock for as long as the file is open: with `password` for a password lock, `unlock_token`
    /// (`jzf1-...`, from the file owner's key service) for an online one, and both for a lock of both kinds.
    /// The embedded files behind it can then be read, and its masked columns are columns of their tables, in
    /// every reader of this file. A lock this key does not see, or that is given less than it needs, raises
    /// `JazminValidationError`; a wrong password or token raises `JazminKeyError`.
    #[pyo3(signature = (lock, *, password=None, unlock_token=None))]
    fn unlock(&self, py: Python<'_>, lock: &str, password: Option<&str>, unlock_token: Option<&str>) -> PyResult<()> {
        let file = self.shared.file()?;
        py.detach(|| file.reader.unlock(lock, password, unlock_token)).map_err(raise)?;
        // A table is taken again when it is next asked for: a masked column that was unlocked is now one of its
        // columns. Rows that are being read keep the columns they started with.
        file.tables.lock().unwrap_or_else(PoisonError::into_inner).clear();
        Ok(())
    }

    /// A whole embedded file as bytes, checked against its SHA-256. A path this key does not see raises
    /// `JazminValidationError`, as a path the file does not have.
    fn read_file<'py>(&self, py: Python<'py>, path: &str) -> PyResult<Bound<'py, PyBytes>> {
        let file = self.shared.file()?;
        let bytes = py.detach(|| file.reader.read_file(path)).map_err(raise)?;
        Ok(PyBytes::new(py, &bytes))
    }

    /// Bytes `start` up to, not including, `end` of an embedded file (`end` left out: to its end). Only the parts
    /// of the file that hold them are read.
    #[pyo3(signature = (path, start=0, end=None))]
    fn read_file_range<'py>(&self, py: Python<'py>, path: &str, start: u64, end: Option<u64>) -> PyResult<Bound<'py, PyBytes>> {
        let file = self.shared.file()?;
        let bytes = py.detach(|| file.reader.read_file_range(path, start, end)).map_err(raise)?;
        Ok(PyBytes::new(py, &bytes))
    }

    /// Streams a single embedded file block by block, holding only about one block in memory at a time rather than
    /// the whole file (which `read_file` does). Returns an iterator of `bytes`: iterating it yields each block in
    /// order, and the blocks join back to `read_file(path)`. The file's SHA-256 is checked once the last block has
    /// been read, so a file that does not match it raises `JazminFormatError` at the end of the stream. A path this
    /// key does not see, or a file behind a lock that is not open, raises here, before the first block.
    fn open_file(&self, py: Python<'_>, path: &str) -> PyResult<FileBlocks> {
        let file = self.shared.file()?;
        let blocks = py.detach(|| file.reader.open_file(path)).map_err(raise)?;
        Ok(FileBlocks(Mutex::new(blocks)))
    }

    /// Reads and checks every part of the file. Raises `JazminFormatError` if any of it was changed or damaged.
    /// Gives a dict: `checked_by` (`checksum`; `encryption` for a file with a key; `signature` for a shared file,
    /// which only its owner key can check), `sections`, `bytes`,
    /// `unused_bytes` and `publisher_bytes`.
    ///
    /// `quick` (a plain file only; a file with a key or password, and a shared file, are checked the same either
    /// way): each section's CRC-32 and envelope, without decompressing it, several times faster. A changed
    /// decompressed length in a compressed section's envelope is then left to the query that reads the section.
    #[pyo3(signature = (*, quick=false))]
    fn verify<'py>(&self, py: Python<'py>, quick: bool) -> PyResult<Bound<'py, PyDict>> {
        let file = self.shared.file()?;
        let verified = py
            .detach(|| if quick { file.reader.verify_quick() } else { file.reader.verify() })
            .map_err(raise)?;
        let out = PyDict::new(py);
        out.set_item("checked_by", verified.checked_by.name())?;
        out.set_item("sections", verified.sections)?;
        out.set_item("bytes", verified.bytes)?;
        out.set_item("unused_bytes", verified.unused_bytes)?;
        out.set_item("publisher_bytes", verified.publisher_bytes)?;
        Ok(out)
    }

    /// The rows of a query as a dict of lists, one list for each column: what `to_pandas` is made from. With
    /// `masked='merge'` each masked column is one column, as viewers show it and `find` gives it so (see
    /// `masked_view`): `select` then names columns of that view, and `reveal_masked` says which unlocked ones give
    /// their values: True (all), False (none) or a list of names. The default, `masked='raw'`, gives the columns as
    /// the file stores them.
    #[pyo3(signature = (filter=None, *, select=None, offset=0, limit=None, reverse=false, masked="raw", reveal_masked=None))]
    #[allow(clippy::too_many_arguments)]
    fn to_columns<'py>(
        &self,
        py: Python<'py>,
        filter: Option<&Bound<'py, PyAny>>,
        select: Option<Vec<String>>,
        offset: i64,
        limit: Option<i64>,
        reverse: bool,
        masked: &str,
        reveal_masked: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let reveal = reveal_of(masked, reveal_masked)?;
        let mut rows = Rows::new(py, self, &query(filter, select, offset, limit, reverse)?, reveal.as_ref())?;
        let lists: Vec<Bound<'py, PyList>> = rows.columns.iter().map(|_| PyList::empty(py)).collect();
        while rows.read(py)? {
            while let Some(values) = rows.ready.next() {
                for ((list, column), value) in lists.iter().zip(&rows.columns).zip(rows.given(values)) {
                    list.append(rows.python.value(py, column, value)?)?;
                }
            }
        }
        let out = PyDict::new(py);
        for (name, list) in rows.names.iter().zip(lists) {
            out.set_item(name.bind(py), list)?;
        }
        Ok(out)
    }

    /// The rows of a query as an Arrow IPC stream, in `bytes`: the schema, then a record batch for each chunk of
    /// the table that has rows to give. Any Arrow library reads it, and no Python value is made for a cell.
    /// `int` is int64, `float` double, `datetime` a timestamp in milliseconds (UTC), `list` a list and `object`
    /// a struct; a `decimal` is its text (`"12.50"`) and a `json` value its JSON text. Needs no other package.
    /// `masked` and `reveal_masked` are `to_columns`': with `masked='merge'` each masked column is one column of
    /// the stream, which is text unless its lock is open and it is revealed.
    #[pyo3(signature = (filter=None, *, select=None, offset=0, limit=None, reverse=false, masked="raw", reveal_masked=None))]
    #[allow(clippy::too_many_arguments)]
    fn to_arrow_ipc<'py>(
        &self,
        py: Python<'py>,
        filter: Option<&Bound<'py, PyAny>>,
        select: Option<Vec<String>>,
        offset: i64,
        limit: Option<i64>,
        reverse: bool,
        masked: &str,
        reveal_masked: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let stream = self.arrow_stream(py, filter, select, offset, limit, reverse, masked, reveal_masked)?;
        Ok(PyBytes::new(py, &stream))
    }

    /// A positioned window of live rows as one Arrow IPC stream, in `bytes`: the `count` live rows that begin at the
    /// `start`-th live row. A convenience for a data grid or table viewer that shows a page of rows and scrolls to
    /// any position, matching the other bindings (`arrow_rows`/`GetRows`/`getRows`/`jazmin_get_rows`). It is exactly
    /// `to_arrow_ipc(offset=start, limit=count)`: the same schema, rows, order and bytes. The positions are
    /// *logical* (live rows), as a query's `offset` and `limit` are, so deleted rows are not counted and not given;
    /// this is unlike `get`, which takes a *stored* row number. A `start` at or past the live row count gives a
    /// valid empty stream, and `count` is clamped to the live rows from `start` on, so an overrun never errors.
    #[pyo3(signature = (*, start, count))]
    fn get_rows<'py>(&self, py: Python<'py>, start: i64, count: i64) -> PyResult<Bound<'py, PyBytes>> {
        let stream = self.arrow_stream(py, None, None, start, Some(count), false, "raw", None)?;
        Ok(PyBytes::new(py, &stream))
    }

    /// The rows of a query as a pyarrow `Table`. Needs pyarrow: `pip install jazmin[arrow]`. `masked` and
    /// `reveal_masked` are `to_columns`'.
    #[pyo3(signature = (filter=None, *, select=None, offset=0, limit=None, reverse=false, masked="raw", reveal_masked=None))]
    #[allow(clippy::too_many_arguments)]
    fn to_arrow<'py>(
        &self,
        py: Python<'py>,
        filter: Option<&Bound<'py, PyAny>>,
        select: Option<Vec<String>>,
        offset: i64,
        limit: Option<i64>,
        reverse: bool,
        masked: &str,
        reveal_masked: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let pyarrow = py
            .import("pyarrow")
            .map_err(|_| PyImportError::new_err("to_arrow needs pyarrow, which is not installed: pip install jazmin[arrow]"))?;
        let stream = self.arrow_stream(py, filter, select, offset, limit, reverse, masked, reveal_masked)?;
        // pyarrow is given the core's buffer itself, kept alive by the object that owns it: the stream is not copied
        // into a `bytes`, and the table's columns are that buffer.
        let (address, size) = (stream.as_ptr() as usize, stream.len());
        let owner = Bound::new(py, ArrowStream { _bytes: stream })?;
        let buffer = pyarrow.call_method1("foreign_buffer", (address, size, owner))?;
        let reader = pyarrow.getattr("ipc")?.call_method1("open_stream", (buffer,))?;
        reader.call_method0("read_all")
    }

    /// The rows of a query as a pandas `DataFrame`. Needs pandas: `pip install jazmin[pandas]`. `masked` and
    /// `reveal_masked` are `to_columns`'.
    #[pyo3(signature = (filter=None, *, select=None, offset=0, limit=None, reverse=false, masked="raw", reveal_masked=None))]
    #[allow(clippy::too_many_arguments)]
    fn to_pandas<'py>(
        &self,
        py: Python<'py>,
        filter: Option<&Bound<'py, PyAny>>,
        select: Option<Vec<String>>,
        offset: i64,
        limit: Option<i64>,
        reverse: bool,
        masked: &str,
        reveal_masked: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let pandas = py
            .import("pandas")
            .map_err(|_| PyImportError::new_err("to_pandas needs pandas, which is not installed: pip install jazmin[pandas]"))?;
        pandas
            .getattr("DataFrame")?
            .call1((self.to_columns(py, filter, select, offset, limit, reverse, masked, reveal_masked)?,))
    }

    /// Closes the file, for every reader of it. Rows that were not read yet can no longer be read.
    fn close(&self) {
        self.shared.close();
    }

    fn __iter__(&self, py: Python<'_>) -> PyResult<Rows> {
        Rows::new(py, self, &Query::default(), None)
    }

    fn __len__(&self) -> PyResult<usize> {
        Ok(self.row_count()? as usize)
    }

    fn __enter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    #[pyo3(signature = (*_error))]
    fn __exit__(&self, _error: &Bound<'_, PyTuple>) {
        self.shared.close();
    }

    fn __repr__(&self) -> String {
        match self.open_table() {
            Ok((_, table)) => format!(
                "<jazmin.Reader table '{}': {} rows, {} columns>",
                self.table,
                table.row_count(),
                table.columns().len()
            ),
            Err(_) => "<jazmin.Reader closed>".to_owned(),
        }
    }
}

/// Opens a file by its path, or from its bytes, and one of its tables (the first without `table`).
///
/// `key` is the file's key as text (`jzk1-...`, or an access key `jza1-...`), `password` its password: give the
/// one the file was written with. An online access key also needs `unlock_token` (`jzu1-...`), which the file
/// owner's key service gives out. `now` is the time a key that expires is checked against, a `datetime` with a
/// time zone: the system clock when it is not given. A key that expires keeps a record of when it last opened the
/// file, so that a clock set back is noticed: `access_state` is the folder for it (by default one of the user's
/// own, shared with the JavaScript and .NET libraries), or `False` to keep none. Use the reader in a `with`
/// block, or call its `close()`.
/// A cache of open readers (the Rust core's `JazminReaderCache`): a server that keeps one file per tenant keeps the
/// readers open across requests instead of opening a file each time. One per process; `open()` leases a reader.
#[pyclass(module = "jazmin")]
struct ReaderCache {
    cache: JazminReaderCache,
}

#[pymethods]
impl ReaderCache {
    /// A cache keeping at most `max` readers open (the least recently used dropped first); `max` below 1 is refused.
    #[new]
    #[pyo3(signature = (max=100))]
    fn new(max: usize) -> PyResult<ReaderCache> {
        Ok(ReaderCache {
            cache: JazminReaderCache::new(max).map_err(raise)?,
        })
    }

    /// Leases a reader of the file at `path`, opened as `open` opens it (the same `key`, `password`, `table`,
    /// `unlock_token`, `now` and `access_state`). On a cache hit the reader is checked and refreshed if its file
    /// changed; on a miss the file is opened and cached. A key that cannot open the file raises what `open` would.
    /// The lease is a context manager: `with cache.open(path, key=...) as reader:` reads through `reader` and returns
    /// the reader to the cache at the end of the block. The cache opens files by path, not from bytes.
    #[pyo3(signature = (path, *, key=None, password=None, table=None, unlock_token=None, now=None, access_state=None))]
    #[allow(clippy::too_many_arguments)]
    fn open(
        &self,
        py: Python<'_>,
        path: PathBuf,
        key: Option<String>,
        password: Option<String>,
        table: Option<&str>,
        unlock_token: Option<String>,
        now: Option<&Bound<'_, PyAny>>,
        access_state: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<ReaderLease> {
        // The cache leases readers of the current version; open an earlier one with jazmin.open(as_of=...).
        let options = open_options(key, password, unlock_token, now, access_state, None)?;
        let lease = py.detach(|| self.cache.open(&path, &options)).map_err(raise)?;
        // A handle over a clone of the leased reader, so every Reader method works; it shares the one open file with
        // the lease, so an unlock through it is seen when the lease is released (the entry is then not kept).
        let file = Arc::new(File {
            reader: lease.reader().clone(),
            tables: Mutex::new(HashMap::new()),
        });
        let name = match table {
            Some(name) => name.to_owned(),
            None => file.reader.tables().first().map(|n| (*n).to_owned()).unwrap_or_default(),
        };
        file.table(&name)?;
        let reader = Py::new(
            py,
            Reader {
                shared: Shared(Arc::new(Mutex::new(Some(file)))),
                table: name,
            },
        )?;
        Ok(ReaderLease { lease: Some(lease), reader })
    }

    /// Drops every reader the cache holds; one a lease still holds is dropped when its lease is released. The cache
    /// stays usable.
    fn clear(&self) {
        self.cache.clear();
    }

    /// Drops every reader and refuses later `open()`s. A lease still open goes on working and is released on its own.
    fn close(&self) {
        self.cache.close();
    }

    /// The most readers the cache keeps open.
    #[getter]
    fn max(&self) -> usize {
        self.cache.max()
    }

    /// The number of readers the cache holds now.
    fn __len__(&self) -> usize {
        self.cache.len()
    }
}

/// A reader leased from a `ReaderCache`, used as a context manager (`with cache.open(...) as reader:`). Leaving the
/// block, or calling `release()`, returns the reader to the cache for the next request.
#[pyclass(module = "jazmin")]
struct ReaderLease {
    /// The core lease; taken (and so released) on `release()` or `__exit__`, and dropped with this object otherwise.
    lease: Option<core::Lease>,
    reader: Py<Reader>,
}

#[pymethods]
impl ReaderLease {
    /// The leased reader, for the read methods. Valid until the lease is released; do not use it afterwards.
    #[getter]
    fn reader(&self, py: Python<'_>) -> Py<Reader> {
        self.reader.clone_ref(py)
    }

    /// Returns the reader to the cache for the next request. Called again, or after `__exit__`, does nothing.
    fn release(&mut self, py: Python<'_>) {
        if let Some(lease) = self.lease.take() {
            py.detach(|| drop(lease));
        }
    }

    fn __enter__(&self, py: Python<'_>) -> Py<Reader> {
        self.reader.clone_ref(py)
    }

    #[pyo3(signature = (*_args))]
    fn __exit__(&mut self, py: Python<'_>, _args: &Bound<'_, PyTuple>) -> bool {
        self.release(py);
        false
    }
}

/// The open options for `open` and `ReaderCache.open`: `access_state` is a folder, `False` (keep no record) or the
/// default; `now` is a moment or `None`.
fn open_options(
    key: Option<String>,
    password: Option<String>,
    unlock_token: Option<String>,
    now: Option<&Bound<'_, PyAny>>,
    access_state: Option<&Bound<'_, PyAny>>,
    as_of: Option<u64>,
) -> PyResult<OpenOptions> {
    let access_state = match access_state {
        Some(state) if !state.is_none() => match state.cast::<PyBool>() {
            Ok(keep) if !keep.is_true() => AccessState::Off,
            Ok(_) => {
                return Err(PyTypeError::new_err(
                    "access_state is a folder (str or os.PathLike), or False to keep no record",
                ))
            }
            Err(_) => AccessState::Directory(
                state
                    .extract::<PathBuf>()
                    .map_err(|_| PyTypeError::new_err("access_state is a folder (str or os.PathLike), or False to keep no record"))?,
            ),
        },
        _ => AccessState::Default,
    };
    let now = match now {
        Some(now) if !now.is_none() => Some(moment_of(now, "now")?),
        _ => None,
    };
    Ok(OpenOptions {
        key,
        password,
        unlock_token,
        now,
        access_state,
        // Open the file as of an earlier version (spec 11.3): the version number from versions().
        as_of,
    })
}

#[pyfunction]
#[pyo3(signature = (file, *, key=None, password=None, table=None, unlock_token=None, now=None, access_state=None, as_of=None))]
#[allow(clippy::too_many_arguments)]
fn open(
    py: Python<'_>,
    file: &Bound<'_, PyAny>,
    key: Option<String>,
    password: Option<String>,
    table: Option<&str>,
    unlock_token: Option<String>,
    now: Option<&Bound<'_, PyAny>>,
    access_state: Option<&Bound<'_, PyAny>>,
    as_of: Option<u64>,
) -> PyResult<Reader> {
    let options = open_options(key, password, unlock_token, now, access_state, as_of)?;
    // The file's id (spec 5.1), for the error an online key gets: from the bytes given, or read from the path.
    let id_in = |bytes: &[u8]| bytes.get(8..24).map(|id| id.iter().map(|byte| format!("{byte:02x}")).collect::<String>());
    let (reader, file_id) = if let Ok(bytes) = file.cast::<PyBytes>() {
        let bytes = bytes.as_bytes().to_vec();
        let file_id = id_in(&bytes);
        (py.detach(|| core::Reader::open_with(bytes, &options)), file_id)
    } else if let Ok(bytes) = file.cast::<PyByteArray>() {
        let bytes = bytes.to_vec();
        let file_id = id_in(&bytes);
        (py.detach(|| core::Reader::open_with(bytes, &options)), file_id)
    } else {
        let path: PathBuf = file
            .extract()
            .map_err(|_| PyTypeError::new_err("open() takes a path (str or os.PathLike) or the file's bytes"))?;
        let opened = py.detach(|| core::Reader::open_path_with(&path, &options));
        let file_id = match &opened {
            Err(core::Error::UnlockRequired(_)) => core::inspect(&path).ok().map(|info| info.file_id),
            _ => None,
        };
        (opened, file_id)
    };
    let reader = match reader {
        Ok(reader) => reader,
        // What the holder of an online key sends to the owner's key service: the file's id and the key's.
        Err(error @ core::Error::UnlockRequired(_)) => {
            let key_id = options.key.as_deref().and_then(|key| core::access_key_id(key).ok());
            let error = raise(error);
            let value = error.value(py);
            value.setattr("file_id", file_id)?;
            value.setattr("key_id", key_id)?;
            return Err(error);
        }
        Err(error) => return Err(raise(error)),
    };
    let file = Arc::new(File {
        reader,
        tables: Mutex::new(HashMap::new()),
    });
    let name = match table {
        Some(name) => name.to_owned(),
        None => file.reader.tables().first().map(|n| (*n).to_owned()).unwrap_or_default(),
    };
    file.table(&name)?;
    Ok(Reader {
        shared: Shared(Arc::new(Mutex::new(Some(file)))),
        table: name,
    })
}

/// How deep a `json` value may be nested to be written.
const MAX_JSON_DEPTH: usize = 100;

/// A Python value as JSON, for a `json` column, a column's attributes or a file's metadata: what `json.dumps` takes
/// (None, bool, int, float, str, list, tuple, and dict with text for names), and no number that JSON has not.
fn json_of(value: &Bound<'_, PyAny>, depth: usize) -> Result<Json, String> {
    let failed = |error: PyErr| error.to_string();
    if depth > MAX_JSON_DEPTH {
        return Err(format!("the value is nested too deep (more than {MAX_JSON_DEPTH} levels)"));
    }
    if value.is_none() {
        return Ok(Json::Null);
    }
    if let Ok(b) = value.cast::<PyBool>() {
        return Ok(Json::Bool(b.is_true()));
    }
    if value.is_instance_of::<PyInt>() {
        return Ok(Json::Number(value.str().map_err(failed)?.to_string()));
    }
    if let Ok(f) = value.cast::<PyFloat>() {
        let f = f.value();
        return if f.is_finite() {
            Ok(Json::Number(format!("{f:?}")))
        } else {
            Err("JSON has no NaN and no infinity".into())
        };
    }
    if let Ok(text) = value.cast::<PyString>() {
        return Ok(Json::String(text.to_cow().map_err(failed)?.into_owned()));
    }
    if let Ok(members) = value.cast::<PyDict>() {
        let mut out = Vec::with_capacity(members.len());
        for (name, member) in members.iter() {
            let name = name.cast::<PyString>().map_err(|_| "the names in a JSON object must be text".to_string())?;
            out.push((name.to_cow().map_err(failed)?.into_owned(), json_of(&member, depth + 1)?));
        }
        return Ok(Json::Object(out));
    }
    if value.is_instance_of::<PyList>() || value.is_instance_of::<PyTuple>() {
        let mut out = Vec::new();
        for item in value.try_iter().map_err(failed)? {
            out.push(json_of(&item.map_err(failed)?, depth + 1)?);
        }
        return Ok(Json::Array(out));
    }
    let name = value.get_type().name().map_err(failed)?;
    Err(format!("a value of type {name} is not JSON"))
}

/// A column to write, from a dict as `Reader.columns` gives one: `name`, `type`, and when wanted `nullable` (True
/// when left out), `description` and `attributes`; a list's `item` (a column, whose name may be left out) and an
/// object's `fields` (a list of columns). A name the library does not know is refused, not passed over: it is most
/// often a mistyped one. `is_item`: a list's item; `depth`: the lists and objects around it.
fn column_of(given: &Bound<'_, PyAny>, is_item: bool, depth: usize) -> PyResult<Column> {
    let given = given
        .cast::<PyDict>()
        .map_err(|_| PyTypeError::new_err("A column is a dict, for example {'name': 'id', 'type': 'int', 'nullable': False}"))?;
    // The core refuses more than 64 levels; this is not to go further into what Python gave before it can.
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
    let (mut named, mut typed) = (false, false);
    for (member, value) in given.iter() {
        let member = member.cast::<PyString>().map_err(|_| invalid("The names in a column's dict must be text"))?;
        let member = member.to_cow()?;
        let text = |what: &str| {
            value
                .extract::<String>()
                .map_err(|_| PyTypeError::new_err(format!("A column's {what} is text")))
        };
        match &*member {
            "name" => {
                column.name = text("name")?;
                named = true;
            }
            "type" => {
                let name = text("type")?;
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
                column.column_type = types.into_iter().find(|known| known.name() == name).ok_or_else(|| {
                    invalid(format!(
                        "'{name}' is not a column type: bool, int, float, decimal, string, datetime, binary or json"
                    ))
                })?;
                typed = true;
            }
            "nullable" => {
                column.nullable = value
                    .cast::<PyBool>()
                    .map_err(|_| PyTypeError::new_err("A column's nullable is True or False"))?
                    .is_true();
            }
            "description" if value.is_none() => {}
            "description" => column.description = Some(text("description")?),
            "attributes" if value.is_none() => {}
            "attributes" => {
                column.attributes = Some(json_of(&value, 0).map_err(|why| invalid(format!("A column's attributes: {why}")))?);
            }
            // Whether they are where they may be (a list's item, an object's fields) is for the core to say.
            "item" if value.is_none() => {}
            "item" => {
                if !value.is_instance_of::<PyDict>() {
                    return Err(PyTypeError::new_err("A list's item is a dict, for example {'type': 'string'}"));
                }
                column.item = Some(Box::new(column_of(&value, true, depth + 1)?));
            }
            "fields" if value.is_none() => {}
            "fields" => {
                if !(value.is_instance_of::<PyList>() || value.is_instance_of::<PyTuple>()) {
                    return Err(PyTypeError::new_err("An object's fields are a list of columns"));
                }
                for field in value.try_iter()? {
                    column.fields.push(column_of(&field?, false, depth + 1)?);
                }
            }
            other => {
                return Err(invalid(format!(
                    "'{other}' is not part of a column: name, type, nullable, description, attributes, item, fields"
                )))
            }
        }
    }
    if !named && !is_item {
        return Err(invalid("A column needs a name"));
    }
    if !typed {
        return Err(invalid(format!("Column '{}' needs a type", column.name)));
    }
    Ok(column)
}

/// Where a value is, for a message: a column, an item of a list (`tags[]`) or a field of an object (`head.name`).
enum Place<'a> {
    Column(&'a str),
    Item(&'a Place<'a>),
    Field(&'a Place<'a>, &'a str),
}

impl std::fmt::Display for Place<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Place::Column(name) => f.write_str(name),
            Place::Item(list) => write!(f, "{list}[]"),
            Place::Field(object, name) => write!(f, "{object}.{name}"),
        }
    }
}

/// A file being written, or what became of it.
enum Writing {
    Open(Box<core::Writer<BufWriter<Output>>>),
    Finished,
    Aborted,
}

/// A table a writer was given: a dict with its `name` and `columns`, and when wanted its `indexes` and `sorted_by`.
fn table_of(given: &Bound<'_, PyAny>) -> PyResult<WriteTable> {
    let unfit = || PyTypeError::new_err("A table is a dict, for example {'name': 'people', 'columns': [...]}");
    let given = given.cast::<PyDict>().map_err(|_| unfit())?;
    let mut table = WriteTable::default();
    let mut columns = false;
    for (member, value) in given.iter() {
        let member = member.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
        match member.as_str() {
            "name" => {
                let name = value.cast::<PyString>().map_err(|_| PyTypeError::new_err("A table's name is text"))?;
                table.name = name.to_cow()?.into_owned();
            }
            "columns" => {
                (table.columns, table.masks) = columns_of(&value)?;
                columns = true;
            }
            "indexes" => table.indexes = indexes_of(Some(&value))?,
            "sorted_by" => (table.sorted_by, table.sort) = sorted_by_of(Some(&value))?,
            "partition_by" => table.partition_by = partition_by_of(&value)?,
            "column_groups" => table.column_groups = column_groups_of(&value)?,
            other => {
                return Err(invalid(format!(
                    "A table has its name, columns, indexes, sorted_by, partition_by and column_groups: '{other}' is not known"
                )))
            }
        }
    }
    if !columns && !table.name.is_empty() {
        return Err(invalid(format!("Table '{}' needs its columns", table.name)));
    }
    Ok(table)
}

/// A partition column: its name, or None.
fn partition_by_of(given: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    if given.is_none() {
        return Ok(None);
    }
    let name = given
        .cast::<PyString>()
        .map_err(|_| PyTypeError::new_err("partition_by is the name of a column"))?;
    Ok(Some(name.to_cow()?.into_owned()))
}

/// Names in a list or tuple: of columns, of column groups.
fn names_of(given: &Bound<'_, PyAny>, unfit: &dyn Fn() -> PyErr) -> PyResult<Vec<String>> {
    // Text is an iterable too, of its letters: it is not a list of names.
    if given.is_instance_of::<PyString>() || given.is_instance_of::<PyBytes>() {
        return Err(unfit());
    }
    let mut names = Vec::new();
    for name in given.try_iter().map_err(|_| unfit())? {
        names.push(name?.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned());
    }
    Ok(names)
}

/// A member of the settings that is text. `place` names it in an error.
fn setting_text(value: &Bound<'_, PyAny>, place: &str) -> PyResult<String> {
    let text = value.cast::<PyString>().map_err(|_| PyTypeError::new_err(format!("{place} is text")))?;
    Ok(text.to_cow()?.into_owned())
}

/// A member of the settings that is True or False.
fn setting_bool(value: &Bound<'_, PyAny>, place: &str) -> PyResult<bool> {
    Ok(value
        .cast::<PyBool>()
        .map_err(|_| PyTypeError::new_err(format!("{place} is True or False")))?
        .is_true())
}

/// A member of the settings that is a dict: its members by name, those that are None left out.
fn setting_members<'py>(value: &Bound<'py, PyAny>, place: &str, example: &str) -> PyResult<Vec<(String, Bound<'py, PyAny>)>> {
    let unfit = || PyTypeError::new_err(format!("{place} is a dict, for example {example}"));
    let mut members = Vec::new();
    for (name, value) in value.cast::<PyDict>().map_err(|_| unfit())?.iter() {
        let name = name.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
        if !value.is_none() {
            members.push((name, value));
        }
    }
    Ok(members)
}

/// A member of the settings that is a list or a tuple, not text.
fn setting_items<'py>(value: &Bound<'py, PyAny>, place: &str, of: &str) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let unfit = || PyTypeError::new_err(format!("{place} is a list of {of}"));
    if !(value.is_instance_of::<PyList>() || value.is_instance_of::<PyTuple>()) {
        return Err(unfit());
    }
    value.try_iter().map_err(|_| unfit())?.collect()
}

/// Page settings for PDFs (spec 6.8), as they are stored: `format`, `landscape`, `margin`, `scale`,
/// `printBackground` and `preferCSSPageSize`.
fn pdf_of(given: &Bound<'_, PyAny>, place: &str) -> PyResult<PdfSettings> {
    let mut pdf = PdfSettings::default();
    for (name, value) in setting_members(given, place, "{'format': 'A4', 'landscape': True}")? {
        let place = format!("{place}.{name}");
        match name.as_str() {
            "format" => pdf.format = Some(setting_text(&value, &place)?),
            "landscape" => pdf.landscape = Some(setting_bool(&value, &place)?),
            "printBackground" => pdf.print_background = Some(setting_bool(&value, &place)?),
            "preferCSSPageSize" => pdf.prefer_css_page_size = Some(setting_bool(&value, &place)?),
            "scale" => {
                // True is a number to Python: it is not a scale.
                let number = || PyTypeError::new_err(format!("{place} is a number from 0.1 to 2"));
                if value.is_instance_of::<PyBool>() || !(value.is_instance_of::<PyFloat>() || value.is_instance_of::<PyInt>()) {
                    return Err(number());
                }
                pdf.scale = Some(value.extract::<f64>().map_err(|_| number())?);
            }
            "margin" => {
                let mut margin = PdfMargin::default();
                for (side, length) in setting_members(&value, &place, "{'top': '12mm'}")? {
                    let length = Some(setting_text(&length, &format!("{place}.{side}"))?);
                    match side.as_str() {
                        "top" => margin.top = length,
                        "right" => margin.right = length,
                        "bottom" => margin.bottom = length,
                        "left" => margin.left = length,
                        other => return Err(invalid(format!("{place}: unknown side '{other}' (top, right, bottom, left)"))),
                    }
                }
                pdf.margin = Some(margin);
            }
            _ => {
                let known = "format, landscape, margin, scale, printBackground, preferCSSPageSize";
                return Err(invalid(format!("{place}: unknown setting ({known})")));
            }
        }
    }
    Ok(pdf)
}

/// The actions of a file that are allowed or not, and the page settings given as its `pdf` action.
type FileActions = (Vec<(String, bool)>, Option<PdfSettings>);

/// What viewers may do with an embedded file: a dict of actions, each allowed or not; `pdf` may be page settings
/// for the file's PDFs instead.
fn actions_of(given: &Bound<'_, PyAny>) -> PyResult<FileActions> {
    let unfit = || PyTypeError::new_err("actions is a dict of what viewers may do, each True or False, for example {'save': False}");
    let (mut actions, mut pdf) = (Vec::new(), None);
    for (action, allowed) in given.cast::<PyDict>().map_err(|_| unfit())?.iter() {
        let action = action.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
        if action == "pdf" && allowed.is_instance_of::<PyDict>() {
            pdf = Some(pdf_of(&allowed, "actions.pdf")?);
            continue;
        }
        actions.push((action, allowed.cast::<PyBool>().map_err(|_| unfit())?.is_true()));
    }
    Ok((actions, pdf))
}

/// Per-group actions for a shared file (spec 6.8): a dict of each file group's actions by its name, in place of the
/// file's `actions` for that group. Each group's actions are the same shape as `actions` (a dict, `pdf` may be page
/// settings). The file must be access-controlled, and each group named must be one of the file's `groups`; the core
/// checks both when the file is added.
fn group_actions_of(given: &Bound<'_, PyAny>) -> PyResult<Vec<(String, GroupFileActions)>> {
    let unfit =
        || PyTypeError::new_err("group_actions is a dict of each group's actions by its name, for example {'hr': {'save': True}, 'staff': {'save': False}}");
    let mut groups = Vec::new();
    for (name, value) in given.cast::<PyDict>().map_err(|_| unfit())?.iter() {
        let name = name.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
        let (actions, pdf) = actions_of(&value)?;
        groups.push((name, GroupFileActions { actions, pdf }));
    }
    Ok(groups)
}

/// A page of the document in a file group's directory (spec 6.8): a dict `{title, online, table, pdf, actions,
/// order}`, as [`GroupPage`]. The file is the page itself (there is no `path`); `order` is where its tab goes, after
/// the document's pages. Only for a shared file; the core refuses it otherwise.
fn group_page_of(given: &Bound<'_, PyAny>) -> PyResult<GroupPage> {
    let mut page = GroupPage::default();
    let mut has_title = false;
    for (name, value) in setting_members(given, "page", "{'title': 'Report', 'order': 2}")? {
        let place = format!("page.{name}");
        match name.as_str() {
            "title" => {
                page.title = setting_text(&value, &place)?;
                has_title = true;
            }
            "online" => page.online = Some(online_of(&value, &place)?),
            "table" => page.table = Some(setting_text(&value, &place)?),
            "pdf" => page.pdf = Some(pdf_of(&value, &place)?),
            "actions" => {
                for (action, allowed) in setting_members(&value, &place, "{'print': False}")? {
                    page.actions.push((action.clone(), setting_bool(&allowed, &format!("{place}.{action}"))?));
                }
            }
            "order" => {
                // True is a number to Python: it is not an order.
                let number = || PyTypeError::new_err(format!("{place} is a whole number from 0"));
                if value.is_instance_of::<PyBool>() || !value.is_instance_of::<PyInt>() {
                    return Err(number());
                }
                page.order = Some(value.extract::<u32>().map_err(|_| number())?);
            }
            _ => return Err(invalid(format!("{place}: unknown setting (title, online, table, pdf, actions, order)"))),
        }
    }
    if !has_title {
        return Err(invalid("page: a page has a title".to_owned()));
    }
    Ok(page)
}

/// Export shapes for the file to keep by name (spec 6.8): a list of dicts as `Reader.shapes` gives them, each with
/// its `name` and `shape`, and when wanted `description`, `default`, `table` and `groups`. `option`: the argument they are.
fn shapes_of(option: &str, given: &Bound<'_, PyAny>) -> PyResult<Vec<SaveShape>> {
    let example = "{'name': 'By country', 'shape': {'$groupBy': 'country', '$rows': {...}}}";
    let mut shapes = Vec::new();
    for (n, given) in setting_items(given, option, &format!("saved shapes, each a dict such as {example}"))?
        .iter()
        .enumerate()
    {
        let place = format!("{option}[{n}]");
        let (mut name, mut shape) = (None, None);
        let mut kept = SaveShape::new("", Json::Null);
        for (member, value) in setting_members(given, &place, example)? {
            let place = format!("{place}.{member}");
            match member.as_str() {
                "name" => name = Some(setting_text(&value, &place)?),
                "shape" => {
                    if !value.is_instance_of::<PyDict>() {
                        return Err(PyTypeError::new_err(format!("{place} is a dict: an export shape")));
                    }
                    shape = Some(json_of(&value, 0).map_err(|why| invalid(format!("{place}: {why}")))?);
                }
                "description" => kept.description = Some(setting_text(&value, &place)?),
                "default" => kept.default = setting_bool(&value, &place)?,
                "table" => kept.table = Some(setting_text(&value, &place)?),
                "groups" => {
                    for group in setting_items(&value, &place, "the names of file groups")? {
                        kept.groups.push(setting_text(&group, &format!("{place}: a group"))?);
                    }
                }
                _ => return Err(invalid(format!("{place}: unknown member (name, shape, description, default, table, groups)"))),
            }
        }
        kept.name = name.ok_or_else(|| invalid(format!("{place}: a saved shape has a name")))?;
        kept.shape = shape.ok_or_else(|| invalid(format!("{place}: a saved shape has a shape")))?;
        shapes.push(kept);
    }
    Ok(shapes)
}

fn online_of(value: &Bound<'_, PyAny>, place: &str) -> PyResult<Online> {
    match setting_text(value, place)?.as_str() {
        "required" => Ok(Online::Required),
        "optional" => Ok(Online::Optional),
        _ => Err(invalid(format!("{place} is 'required' or 'optional'"))),
    }
}

/// What a document may change (spec 7.9): `{'key': [...], 'columns': [...], 'add': True, 'delete': False}`, and
/// `table` when it is not the first.
fn edit_of(given: &Bound<'_, PyAny>) -> PyResult<EditSettings> {
    let mut edit = EditSettings::default();
    let example = "{'key': ['claim'], 'columns': ['status'], 'add': True}";
    let names = |value: &Bound<'_, PyAny>, place: &str| -> PyResult<Vec<String>> {
        setting_items(value, place, "column names")?
            .iter()
            .map(|name| setting_text(name, &format!("{place}: a column")))
            .collect()
    };
    for (name, value) in setting_members(given, "package.edit", example)? {
        let place = format!("package.edit.{name}");
        match name.as_str() {
            "table" => edit.table = Some(setting_text(&value, &place)?),
            "key" => edit.key = names(&value, &place)?,
            "columns" => edit.columns = names(&value, &place)?,
            "add" => edit.add = Some(setting_bool(&value, &place)?),
            "delete" => edit.delete = Some(setting_bool(&value, &place)?),
            _ => return Err(invalid(format!("package.edit: unknown setting '{name}' (table, key, columns, add, delete)"))),
        }
    }
    Ok(edit)
}

/// A grant's limit on what its key may send back (spec 7.9.1): `{'columns': [...], 'add': False, 'delete': False}`,
/// each member when wanted. `place` names it in errors.
fn edit_limit_of(given: &Bound<'_, PyAny>, place: &str) -> PyResult<EditLimit> {
    let mut limit = EditLimit::default();
    let example = "{'columns': ['ackNote'], 'add': False, 'delete': False}";
    for (name, value) in setting_members(given, place, example)? {
        let at = format!("{place}.{name}");
        match name.as_str() {
            "columns" => {
                let names = setting_items(&value, &at, "column names")?
                    .iter()
                    .map(|name| setting_text(name, &format!("{at}: a column")))
                    .collect::<PyResult<Vec<String>>>()?;
                limit.columns = Some(names);
            }
            "add" => limit.add = Some(setting_bool(&value, &at)?),
            "delete" => limit.delete = Some(setting_bool(&value, &at)?),
            _ => return Err(invalid(format!("{place}: unknown setting '{name}' (columns, add, delete)"))),
        }
    }
    Ok(limit)
}

/// How viewers show masked columns' revealed values (spec 7.6.8): a dict of each column's settings by its name.
fn masks_of(given: &Bound<'_, PyAny>) -> PyResult<Vec<(String, MaskSettings)>> {
    let example = "{'card': {'reveal': 'value', 'seconds': 30}}";
    let mut masks = Vec::new();
    for (column, settings) in setting_members(given, "package.masks", example)? {
        let mut kept = MaskSettings::default();
        let seconds = |value: &Bound<'_, PyAny>, place: &str| -> PyResult<u32> {
            if value.is_instance_of::<PyBool>() || !value.is_instance_of::<PyInt>() {
                return Err(PyTypeError::new_err(format!("{place} is a whole number of seconds")));
            }
            value
                .extract::<u32>()
                .ok()
                .filter(|seconds| *seconds <= 86_400)
                .ok_or_else(|| invalid(format!("{place}: a whole number of seconds from 0 to 86400")))
        };
        for (name, value) in setting_members(&settings, &format!("package.masks.{column}"), "{'reveal': 'value'}")? {
            let place = format!("package.masks.{column}.{name}");
            match name.as_str() {
                "reveal" => {
                    kept.reveal = Some(match setting_text(&value, &place)?.as_str() {
                        "value" => Reveal::Value,
                        "column" => Reveal::Column,
                        _ => return Err(invalid(format!("{place}: 'value' or 'column'"))),
                    })
                }
                "seconds" => kept.seconds = Some(seconds(&value, &place)?),
                "whenHidden" => kept.when_hidden = Some(setting_bool(&value, &place)?),
                "idleSeconds" => kept.idle_seconds = Some(seconds(&value, &place)?),
                "export" => kept.export = Some(setting_bool(&value, &place)?),
                _ => {
                    return Err(invalid(format!(
                        "package.masks.{column}: unknown setting '{name}' (reveal, seconds, whenHidden, idleSeconds, export)"
                    )))
                }
            }
        }
        masks.push((column, kept));
    }
    Ok(masks)
}

/// The settings of a file that is a document (spec 6.8): a dict as `Reader.package` gives it, with `entry`,
/// `title`, `allowedOrigins`, `allowWasm`, `online`, `pdf`, `pages`, `files`, `keyService`, `edit` and `masks`.
fn package_of(given: &Bound<'_, PyAny>) -> PyResult<Package> {
    let mut package = Package::default();
    for (name, value) in setting_members(given, "package", "{'entry': 'index.html', 'title': 'Report'}")? {
        let place = format!("package.{name}");
        match name.as_str() {
            "entry" => package.entry = Some(setting_text(&value, &place)?),
            "title" => package.title = Some(setting_text(&value, &place)?),
            "allowWasm" => package.allow_wasm = Some(setting_bool(&value, &place)?),
            "keyService" => package.key_service = Some(setting_text(&value, &place)?),
            "online" => package.online = Some(online_of(&value, &place)?),
            "pdf" => package.pdf = Some(pdf_of(&value, &place)?),
            "edit" => package.edit = Some(edit_of(&value)?),
            "masks" => package.masks = masks_of(&value)?,
            "allowedOrigins" => {
                for origin in setting_items(&value, &place, "https origins, for example ['https://api.example.com']")? {
                    package.allowed_origins.push(setting_text(&origin, &format!("{place}: an origin"))?);
                }
            }
            "files" => {
                for own in setting_items(&value, &place, "stored paths, and folders that end in /")? {
                    package.files.push(setting_text(&own, &format!("{place}: a path"))?);
                }
            }
            "pages" => {
                for (n, given) in setting_items(&value, &place, "pages, each a dict with its path and title")?.iter().enumerate() {
                    let place = format!("package.pages[{n}]");
                    let mut page = Page::default();
                    for (name, value) in setting_members(given, &place, "{'path': 'index.html', 'title': 'Summary'}")? {
                        let place = format!("{place}.{name}");
                        match name.as_str() {
                            "path" => page.path = setting_text(&value, &place)?,
                            "title" => page.title = setting_text(&value, &place)?,
                            "online" => page.online = Some(online_of(&value, &place)?),
                            "table" => page.table = Some(setting_text(&value, &place)?),
                            "pdf" => page.pdf = Some(pdf_of(&value, &place)?),
                            "actions" => {
                                for (action, allowed) in setting_members(&value, &place, "{'print': False}")? {
                                    let allowed = setting_bool(&allowed, &format!("{place}.{action}"))?;
                                    page.actions.push((action, allowed));
                                }
                            }
                            _ => return Err(invalid(format!("{place}: unknown setting (path, title, online, table, pdf, actions)"))),
                        }
                    }
                    package.pages.push(page);
                }
            }
            _ => {
                let known = "entry, title, allowedOrigins, allowWasm, online, pdf, pages, files, keyService, edit, masks";
                return Err(invalid(format!("{place} is not written by this version ({known})")));
            }
        }
    }
    Ok(package)
}

/// Column groups: a dict of each group's columns by its name.
fn column_groups_of(given: &Bound<'_, PyAny>) -> PyResult<Vec<ColumnGroup>> {
    if given.is_none() {
        return Ok(Vec::new());
    }
    let unfit = || PyTypeError::new_err("column_groups is a dict of lists of column names by group name: {'pay': ['salary', 'bonus']}");
    let given = given.cast::<PyDict>().map_err(|_| unfit())?;
    let mut groups = Vec::with_capacity(given.len());
    for (name, columns) in given.iter() {
        groups.push(ColumnGroup {
            name: name.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned(),
            columns: names_of(&columns, &unfit)?,
        });
    }
    Ok(groups)
}

/// What a grant opens: "*" or left out for all, or a list of names. A partition may be named by its value: 7 is "7".
fn granted_of(given: Option<Bound<'_, PyAny>>, values: bool, unfit: &dyn Fn() -> PyErr) -> PyResult<Granted> {
    let Some(given) = given.filter(|given| !given.is_none()) else {
        return Ok(Granted::All);
    };
    if let Ok(text) = given.cast::<PyString>() {
        return if text.to_cow()? == "*" { Ok(Granted::All) } else { Err(unfit()) };
    }
    if given.is_instance_of::<PyBytes>() {
        return Err(unfit());
    }
    let mut names = Vec::new();
    for name in given.try_iter().map_err(|_| unfit())? {
        let name = name?;
        if let Ok(text) = name.cast::<PyString>() {
            names.push(text.to_cow()?.into_owned());
        } else if values && name.is_exact_instance_of::<PyInt>() {
            names.push(name.str()?.to_cow()?.into_owned());
        } else {
            return Err(unfit());
        }
    }
    Ok(Granted::Named(names))
}

/// A moment from a datetime with a time zone, in milliseconds since 1970 UTC: microseconds are left off.
fn moment_of(given: &Bound<'_, PyAny>, what: &str) -> PyResult<i64> {
    let datetime = given.py().import("datetime")?;
    if !given.is_instance(&datetime.getattr("datetime")?)? || given.call_method0("utcoffset")?.is_none() {
        return Err(PyTypeError::new_err(format!(
            "{what} is a datetime with a time zone (for example tzinfo=timezone.utc)"
        )));
    }
    let utc = datetime.getattr("timezone")?.getattr("utc")?;
    let since = given.sub(datetime.getattr("datetime")?.call1((1970, 1, 1, 0, 0, 0, 0, utc))?)?;
    let part = |name: &str| since.getattr(name)?.extract::<i64>();
    Ok(part("days")? * 86_400_000 + part("seconds")? * 1000 + part("microseconds")? / 1000)
}

/// Said of a grant that leaves out its rows or its columns (TASKS H-74). It opens them all (spec 7.6), which a line
/// left out by mistake does too, so the next major version refuses it. A FutureWarning at the caller's line: Python
/// shows it once for a line, and as an error (`-W error::FutureWarning`) it refuses such a grant now.
fn warn_open_grant(py: Python<'_>) -> PyResult<()> {
    let said = c"A grant did not say its rows, or its columns, and so opens all of them. Say '*' for rows and for columns when that is meant, or list them. The next major version of JAZMIN refuses a grant that leaves either out.";
    PyErr::warn(py, &py.get_type::<PyFutureWarning>(), said, 1)
}

/// Whether a shared file has a grant for an access key whose time has not passed, as `grant_access` finds it. `None`
/// when that cannot be read (the wrong key, a file that is not shared): the call itself then says what is wrong.
fn holds_grant(py: Python<'_>, file: &std::path::Path, owner_key: &str, access_key: &str) -> Option<bool> {
    let id = core::access_key_id(access_key).ok()?;
    let open = OpenOptions {
        key: Some(owner_key.to_owned()),
        ..OpenOptions::default()
    };
    let access = py
        .detach(|| core::Reader::open_path_with(file, &open).and_then(|reader| reader.table(None)?.access()))
        .ok()??;
    let now = i64::try_from(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis()).ok()?;
    let held = |grant: &core::GrantInfo| grant.key_id == id && grant.expires.is_none_or(|expires| expires > now);
    Some(access.owner?.grants.iter().any(held))
}

/// The grants of a shared file: a list of dicts, each with its `key`.
fn grants_of(given: &Bound<'_, PyAny>) -> PyResult<Vec<Grant>> {
    let a_grant = || PyTypeError::new_err("A grant is a dict, for example {'key': 'jza1-...', 'rows': ['ZA'], 'columns': '*', 'label': 'Thandi'}");
    let a_token = || PyTypeError::new_err("A grant's unlock_token is text: 'jzu1-...', from jazmin.generate_unlock_token()");
    let mut grants = Vec::new();
    let mut open = false; // a grant left out its rows or its columns: None is nothing said, as a member left out is
    if given.is_instance_of::<PyString>() || given.is_instance_of::<PyBytes>() || given.is_instance_of::<PyDict>() {
        return Err(a_grant());
    }
    for (n, grant) in given.try_iter().map_err(|_| a_grant())?.enumerate() {
        let grant = grant?;
        let grant = grant.cast::<PyDict>().map_err(|_| a_grant())?;
        let (mut key, mut label) = (None, None);
        let (mut expires, mut unlock_token) = (None, None);
        let (mut rows, mut columns, mut files, mut edit) = (None, None, None, None);
        for (member, value) in grant.iter() {
            let member = member.cast::<PyString>().map_err(|_| a_grant())?.to_cow()?.into_owned();
            match member.as_str() {
                "key" => key = Some(value.cast::<PyString>().map_err(|_| a_grant())?.to_cow()?.into_owned()),
                "label" if value.is_none() => {}
                "label" => label = Some(value.cast::<PyString>().map_err(|_| a_grant())?.to_cow()?.into_owned()),
                "expires" if value.is_none() => {}
                "expires" => expires = Some(moment_of(&value, "A grant's expires")?),
                "unlock_token" if value.is_none() => {}
                "unlock_token" => unlock_token = Some(value.cast::<PyString>().map_err(|_| a_token())?.to_cow()?.into_owned()),
                "rows" => rows = Some(value),
                "columns" => columns = Some(value),
                "files" if value.is_none() => {}
                "files" if value.is_instance_of::<PyDict>() => {
                    return Err(PyTypeError::new_err("A grant's files are '*' or a list of file groups: ['template']"))
                }
                "files" => files = Some(value),
                "edit" if value.is_none() => {}
                "edit" => edit = Some(edit_limit_of(&value, &format!("grant {n}: edit"))?),
                other => {
                    return Err(invalid(format!(
                        "A grant has its key, rows, columns, files, label, expires, unlock_token and edit: '{other}' is not known"
                    )))
                }
            }
        }
        let rows_unfit = || PyTypeError::new_err("A grant's rows are '*' or a list of partitions: ['ZA', 'NA']");
        let columns_unfit = || PyTypeError::new_err("A grant's columns are '*' or a list of column groups: ['*', 'pay']");
        let files_unfit = || PyTypeError::new_err("A grant's files are '*' or a list of file groups: ['template']");
        let said = |value: &Option<Bound<'_, PyAny>>| value.as_ref().is_some_and(|value| !value.is_none());
        open |= !said(&rows) || !said(&columns);
        grants.push(Grant {
            key: key.ok_or_else(|| invalid("A grant needs its key: an access key (jza1-...)"))?,
            rows: granted_of(rows, true, &rows_unfit)?,
            columns: granted_of(columns, false, &columns_unfit)?,
            label,
            expires,
            unlock_token,
            files: files.map(|files| granted_of(Some(files), false, &files_unfit)).transpose()?,
            edit,
        });
    }
    if open {
        warn_open_grant(given.py())?;
    }
    Ok(grants)
}

/// What makes a file shared: a dict with `partition_by`, `column_groups` and `grants`, each when wanted.
fn access_of(given: &Bound<'_, PyAny>) -> PyResult<Access> {
    let unfit = || PyTypeError::new_err("access is a dict, for example {'partition_by': 'country', 'grants': [{'key': 'jza1-...', 'rows': ['ZA']}]}");
    let given = given.cast::<PyDict>().map_err(|_| unfit())?;
    let mut access = Access::default();
    for (member, value) in given.iter() {
        let member = member.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
        match member.as_str() {
            "partition_by" => access.partition_by = partition_by_of(&value)?,
            "column_groups" => access.column_groups = column_groups_of(&value)?,
            "grants" => {
                if value.is_none() {
                    continue;
                }
                access.grants = grants_of(&value)?;
            }
            other => return Err(invalid(format!("access has partition_by, column_groups and grants: '{other}' is not known"))),
        }
    }
    Ok(access)
}

/// The columns a writer or a table was given, each a dict, and the masks of those that have a `mask`.
fn columns_of(given: &Bound<'_, PyAny>) -> PyResult<(Vec<Column>, Vec<Mask>)> {
    let unfit = || PyTypeError::new_err("A column is a dict, for example {'name': 'id', 'type': 'int', 'nullable': False}");
    if given.is_instance_of::<PyString>() || given.is_instance_of::<PyBytes>() {
        return Err(unfit());
    }
    let (mut columns, mut masks) = (Vec::new(), Vec::new());
    for column in given.try_iter().map_err(|_| unfit())? {
        let column = column?;
        // A column's mask is not a part of the column: the column is read from a copy without it.
        match column.cast::<PyDict>().ok().map(|given| given.get_item("mask")).transpose()?.flatten() {
            Some(mask) => {
                let rest = column.cast::<PyDict>()?.copy()?;
                rest.del_item("mask")?;
                let made = column_of(rest.as_any(), false, 0)?;
                if !mask.is_none() {
                    masks.push(mask_of(&made.name, &mask)?);
                }
                columns.push(made);
            }
            None => columns.push(column_of(&column, false, 0)?),
        }
    }
    Ok((columns, masks))
}

/// A column's mask (spec 7.6.8): a dict with the `lock` that opens it, and when wanted `show` and `rows`.
fn mask_of(column: &str, given: &Bound<'_, PyAny>) -> PyResult<Mask> {
    let place = format!("Column '{column}': mask");
    let unfit = || PyTypeError::new_err(format!("{place} is a dict, for example {{'lock': 'pay', 'show': {{'last': 4}}}}"));
    let given = given.cast::<PyDict>().map_err(|_| unfit())?;
    let mut mask = Mask::new(column, "");
    let mut locked = false;
    for (member, value) in given.iter() {
        let member = member.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
        match member.as_str() {
            "lock" => {
                let lock = value
                    .cast::<PyString>()
                    .map_err(|_| PyTypeError::new_err(format!("{place}: lock is the id of one of locks")))?;
                mask.lock = lock.to_cow()?.into_owned();
                locked = true;
            }
            "show" => mask.show = show_of(&value, &place)?,
            "rows" if value.is_none() => {}
            "rows" => mask.rows = Some(filter_json(&value, 0)?),
            other => return Err(invalid(format!("{place}: '{other}' is not known (lock, show, rows)"))),
        }
    }
    if !locked {
        return Err(invalid(format!("{place} needs the lock that opens it (one of locks)")));
    }
    Ok(mask)
}

/// What a masked value shows: "none", or a dict with `last`; `first` and `last`; `keep_format` and `last`; or
/// `column`, the column the owner gives the shown values in.
fn show_of(given: &Bound<'_, PyAny>, place: &str) -> PyResult<MaskShow> {
    let kinds = "'none', {'last': 4}, {'first': 1, 'last': 2}, {'keep_format': True, 'last': 4} or {'column': 'name'}";
    if given.is_none() {
        return Ok(MaskShow::None);
    }
    if let Ok(text) = given.cast::<PyString>() {
        return if text.to_cow()? == "none" {
            Ok(MaskShow::None)
        } else {
            Err(invalid(format!("{place}: show is {kinds}")))
        };
    }
    let given = given.cast::<PyDict>().map_err(|_| PyTypeError::new_err(format!("{place}: show is {kinds}")))?;
    let count = |value: &Bound<'_, PyAny>, name: &str| -> PyResult<u32> {
        if !value.is_exact_instance_of::<PyInt>() {
            return Err(PyTypeError::new_err(format!("{place}: show.{name} is a whole number from 0 to 64")));
        }
        // The core refuses more than 64: a number that does not fit (below 0 too) is given as one it refuses.
        Ok(value.extract::<u32>().unwrap_or(u32::MAX))
    };
    let (mut first, mut last, mut keep, mut column) = (None, None, None, None);
    for (member, value) in given.iter() {
        let member = member
            .cast::<PyString>()
            .map_err(|_| PyTypeError::new_err(format!("{place}: show is {kinds}")))?
            .to_cow()?
            .into_owned();
        match member.as_str() {
            "first" => first = Some(count(&value, "first")?),
            "last" => last = Some(count(&value, "last")?),
            "keep_format" => {
                let flag = value
                    .cast::<PyBool>()
                    .map_err(|_| PyTypeError::new_err(format!("{place}: show.keep_format is True")))?;
                keep = Some(flag.is_true());
            }
            "column" => {
                let name = value
                    .cast::<PyString>()
                    .map_err(|_| PyTypeError::new_err(format!("{place}: show.column is the name of a column")))?;
                column = Some(name.to_cow()?.into_owned());
            }
            other => {
                return Err(invalid(format!(
                    "{place}: show option '{other}' is not known (last, first, keep_format, column)"
                )))
            }
        }
    }
    match (column, keep, first, last) {
        (Some(column), None, None, None) => Ok(MaskShow::Column(column)),
        (Some(_), ..) => Err(invalid(format!(
            "{place}: show {{'column': name}} names the column the owner gives the shown values in, alone"
        ))),
        (None, Some(true), None, last) => Ok(MaskShow::KeepFormat { last: last.unwrap_or(4) }),
        (None, Some(_), ..) => Err(invalid(format!("{place}: show is {{'keep_format': True, 'last': n}}"))),
        (None, None, Some(first), last) => Ok(MaskShow::FirstLast {
            first,
            last: last.unwrap_or(0),
        }),
        (None, None, None, Some(last)) => Ok(MaskShow::Last(last)),
        (None, None, None, None) => Err(invalid(format!("{place}: show needs last, first, keep_format or column"))),
    }
}

/// The locks of stored files and masked columns (spec 6.8.1): each a dict with its `id`, its `password`, its
/// `unlock_token` or both, and when wanted `iterations` and `key_service`.
fn locks_of(given: &Bound<'_, PyAny>) -> PyResult<Vec<FileLock>> {
    let unfit = || PyTypeError::new_err("locks is a list of dicts, for example [{'id': 'contracts', 'password': '...'}]");
    if given.is_instance_of::<PyString>() || given.is_instance_of::<PyBytes>() || given.is_instance_of::<PyDict>() {
        return Err(unfit());
    }
    let mut locks = Vec::new();
    for lock in given.try_iter().map_err(|_| unfit())? {
        let lock = lock?;
        let lock = lock.cast::<PyDict>().map_err(|_| unfit())?;
        let mut made = FileLock::new("");
        let mut named = false;
        for (member, value) in lock.iter() {
            let member = member.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
            let text = |what: &str| -> PyResult<String> {
                let text = value.cast::<PyString>().map_err(|_| PyTypeError::new_err(format!("A lock's {what} is text")))?;
                Ok(text.to_cow()?.into_owned())
            };
            match member.as_str() {
                "id" => {
                    made.id = text("id")?;
                    named = true;
                }
                "password" if value.is_none() => {}
                "password" => made.password = Some(text("password")?),
                "unlock_token" if value.is_none() => {}
                "unlock_token" => made.unlock_token = Some(text("unlock_token ('jzf1-...', from jazmin.generate_file_unlock_token())")?),
                "online" if value.is_none() => {}
                "online" => {
                    made.online = value.extract::<bool>().map_err(|_| PyTypeError::new_err("A lock's online is True or False"))?;
                }
                "iterations" if value.is_none() => {}
                "iterations" => {
                    if !value.is_exact_instance_of::<PyInt>() {
                        return Err(PyTypeError::new_err("A lock's iterations are a whole number: 1,000 to 10,000,000"));
                    }
                    // What does not fit is refused by the core as out of range.
                    made.iterations = value.extract::<u32>().unwrap_or(0);
                }
                "key_service" if value.is_none() => {}
                "key_service" => made.key_service = Some(text("key_service (an https address)")?),
                other => {
                    return Err(invalid(format!(
                        "A lock has its id, password, unlock_token, online, iterations and key_service: '{other}' is not known"
                    )))
                }
            }
        }
        if !named {
            return Err(invalid("A lock needs its id"));
        }
        locks.push(made);
    }
    Ok(locks)
}

/// The file a writer writes to (spec 11), opened before the core is asked, so that a folder that is not there is the
/// system's error at once.
///
/// Where a file with something in it is at the path already, the new one is written beside it, in the same folder,
/// and takes its place when it is whole (`done`): a writer that is refused, fails, is given up or is let go leaves the
/// file that was there as it was, and what was written beside it goes when this is dropped. Otherwise the path itself
/// is written to. A file that is there then (one that holds nothing; a device or a pipe; a file in a folder that
/// takes no new file) is emptied only when the core first writes: a writer the core refuses leaves it as it was, and
/// the core checks the options, and makes the key from a password, once.
struct Output {
    /// None once it is closed.
    file: Option<std::fs::File>,
    /// Still to be emptied: nothing was written to it yet.
    fresh: bool,
    /// Written beside the file that was there: the file that is written, which takes its place when it is whole.
    beside: Option<core::Beside>,
}

/// What `Output::open` opened.
struct Opened {
    out: Output,
    /// The file was made now, at the path: it is removed if the writer is refused.
    made: bool,
    /// A file at the path itself is written to: what is written is removed if the writer fails or is given up.
    in_place: bool,
}

impl Output {
    fn open(path: &std::path::Path) -> std::io::Result<Opened> {
        let there = std::fs::metadata(path).ok(); // through a symbolic link: what the link names
        if let Some(out) = Output::over(path, there.as_ref())? {
            return Ok(Opened {
                out,
                made: false,
                in_place: false,
            });
        }
        let in_place = there.is_none_or(|was| was.is_file()); // and not a device or a pipe, which is never removed
        let (file, made) = match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(file) => (file, true),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (std::fs::OpenOptions::new().write(true).open(path)?, false),
            Err(error) => return Err(error),
        };
        let out = Output {
            file: Some(file),
            fresh: !made,
            beside: None,
        };
        Ok(Opened { out, made, in_place })
    }

    /// Where a file with something in it is at `path` (`there`: what is at it), a new file beside it, to take its
    /// place when it is whole. None where the path itself is written to: nothing is at it, or a file that holds
    /// nothing, or what is no file, or no file can be made beside it (a folder that takes no new file), as it was
    /// before files were written beside.
    fn over(path: &std::path::Path, there: Option<&std::fs::Metadata>) -> std::io::Result<Option<Output>> {
        if !there.is_some_and(|was| was.is_file() && was.len() > 0) {
            return Ok(None);
        }
        let place = match std::fs::symlink_metadata(path)?.file_type().is_symlink() {
            true => std::fs::canonicalize(path)?,
            false => path.to_owned(),
        };
        // As before, a file that may not be written to is not written over: the system refuses it here.
        let mut options = std::fs::OpenOptions::new();
        options.write(true);
        // Windows: held so that it is not moved or removed while its new version is written. A new version that
        // cannot be given its access list is written through this open file (the core's replace.rs).
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0x1 | 0x2);
        }
        let old = options.open(&place)?;
        Ok(Output::beside(&place, &old))
    }

    /// A new file beside `place`, where the open file `old` is; None when none can be made there.
    fn beside(place: &std::path::Path, old: &std::fs::File) -> Option<Output> {
        // Its writer's alone while it is written; it is given the permissions, owner and group of the open file that
        // was there, and not of what is under its name by then, when it takes the place (spec 11).
        let (beside, file) = core::Beside::create(place, Some(old)).ok()?;
        Some(Output {
            file: Some(file),
            fresh: false,
            beside: Some(beside),
        })
    }

    fn file(&mut self) -> std::io::Result<&mut std::fs::File> {
        self.file.as_mut().ok_or_else(|| std::io::Error::other("The file is closed"))
    }

    /// The file is whole: it is put on storage (spec 11) and closed, and one written beside the file that was there
    /// takes its place.
    fn done(mut self) -> core::Result<()> {
        self.file()?.sync_all()?;
        self.file = None; // closed before it is moved: Windows asks that
        match self.beside.take() {
            Some(beside) => beside.put_in_place(),
            None => Ok(()),
        }
    }
}

impl Drop for Output {
    /// What was written beside a file that was there goes, unless it took the file's place.
    fn drop(&mut self) {
        self.file = None;
        self.beside = None; // removed, where it is still under its name
    }
}

impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.fresh {
            self.file()?.set_len(0)?;
            self.fresh = false;
        }
        self.file()?.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file()?.flush()
    }
}

/// An Arrow stream the core wrote, owned while a pyarrow buffer over it lives (`pyarrow.foreign_buffer`'s base).
#[pyclass(frozen, module = "jazmin._core")]
struct ArrowStream {
    _bytes: Vec<u8>,
}

/// The core's writer of a file of one table with no name, or of the tables that were given.
fn core_writer<W: std::io::Write>(out: W, named: bool, tables: &[WriteTable], options: &WriteOptions) -> core::Result<core::Writer<W>> {
    if named {
        core::Writer::with_tables(out, tables.to_vec(), options)
    } else {
        core::Writer::new(out, tables[0].columns.clone(), options)
    }
}

/// The indexes a writer was given: each a dict with `column` and `kind`, or the two as a pair.
fn indexes_of(given: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<Index>> {
    let Some(given) = given.filter(|given| !given.is_none()) else {
        return Ok(Vec::new());
    };
    let unfit = || PyTypeError::new_err("An index is a dict, for example {'column': 'name', 'kind': 'sorted'}, or a pair: ('name', 'sorted')");
    let part = || invalid("An index has its column and its kind");
    // Text is an iterable too, of its letters: it is not a list of indexes.
    if given.is_instance_of::<PyString>() || given.is_instance_of::<PyBytes>() {
        return Err(unfit());
    }
    let mut indexes = Vec::new();
    for index in given.try_iter().map_err(|_| unfit())? {
        let index = index?;
        let (mut column, mut kind) = (None, None);
        if let Ok(dict) = index.cast::<PyDict>() {
            for (member, value) in dict.iter() {
                let member = member.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
                let text = Some(value.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned());
                match member.as_str() {
                    "column" => column = text,
                    "kind" => kind = text,
                    other => return Err(invalid(format!("An index has its column and its kind: '{other}' is not known"))),
                }
            }
        } else if index.is_instance_of::<PyString>() || index.is_instance_of::<PyBytes>() {
            return Err(unfit());
        } else {
            let mut parts = index.try_iter().map_err(|_| unfit())?;
            let mut text = || -> PyResult<Option<String>> {
                match parts.next() {
                    Some(part) => Ok(Some(part?.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned())),
                    None => Ok(None),
                }
            };
            column = text()?;
            kind = text()?;
            if text()?.is_some() {
                return Err(part());
            }
        }
        indexes.push(Index {
            column: column.ok_or_else(part)?,
            kind: kind.ok_or_else(part)?,
        });
    }
    Ok(indexes)
}

/// The order a writer was told its rows come in: a list of column names, or of keys `{column, nocase, natural}`
/// (spec 6.7). Gives the core's `sorted_by` when every key is plain, else its `sort`.
fn sorted_by_of(given: Option<&Bound<'_, PyAny>>) -> PyResult<(Vec<String>, Vec<core::SortKey>)> {
    let Some(given) = given.filter(|given| !given.is_none()) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let unfit = || {
        PyTypeError::new_err("sorted_by is a list of column names or of {column, nocase, natural}, for example ['country', {'column': 'name', 'nocase': True}]")
    };
    if given.is_instance_of::<PyString>() || given.is_instance_of::<PyBytes>() {
        return Err(unfit());
    }
    let mut keys = Vec::new();
    for entry in given.try_iter().map_err(|_| unfit())? {
        let entry = entry?;
        if let Ok(name) = entry.cast::<PyString>() {
            keys.push(core::SortKey::new(name.to_cow()?.into_owned()));
            continue;
        }
        let entry = entry.cast::<PyDict>().map_err(|_| unfit())?;
        let mut key = core::SortKey::new(String::new());
        let mut column = false;
        for (name, value) in entry.iter() {
            match name.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.as_ref() {
                "column" => {
                    key.column = value.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
                    column = true;
                }
                flag @ ("nocase" | "natural") => {
                    let on = value
                        .cast::<PyBool>()
                        .map_err(|_| PyTypeError::new_err(format!("sorted_by: {flag} must be True or False")))?
                        .is_true();
                    if flag == "nocase" {
                        key.nocase = on;
                    } else {
                        key.natural = on;
                    }
                }
                other => return Err(invalid(format!("sorted_by: unknown option '{other}' (column, nocase, natural)"))),
            }
        }
        if !column {
            return Err(unfit());
        }
        keys.push(key);
    }
    Ok(if keys.iter().all(|key| !key.nocase && !key.natural) {
        (keys.into_iter().map(|key| key.column).collect(), Vec::new())
    } else {
        (Vec::new(), keys)
    })
}

/// Writes a file of one table, a row at a time.
///
/// `file` is the path of the file to make (one that is there is replaced). `columns` is a list of dicts, as
/// `Reader.columns` gives them: `name`, `type` (bool, int, float, decimal, string, datetime, binary or json), and
/// when wanted `nullable` (True when left out), `description` and `attributes`. `metadata` is a dict kept in the
/// file. Rows are held until a chunk is full (`chunk_rows`, or about `chunk_bytes`), so a file of any size is
/// written with one chunk in memory. `codec` is "deflate" or "none"; `level` is 0 (fastest) to 10 (smallest).
///
/// `indexes` is a list of the table's indexes, as `Reader.indexes` gives them: each a dict with `column` and
/// `kind` ("sorted" or "trigram"), or the pair `(column, kind)`. They are built in memory while the rows are
/// written. `sorted_by` is a list of the names of the columns the rows come sorted by, nulls first: a row that
/// is out of that order is refused. A key may be a dict `{column, nocase, natural}` instead (spec 6.7): a string
/// column sorted ignoring case and accents (`nocase`), with the numbers inside it by value (`natural`), or both.
///
/// Use it in a `with` block: the file is finished when the block ends, and removed if the block fails. Without
/// one, call `finish()`: a file that was not finished is not a JAZMIN file.
///
/// This version writes files with no key.
#[pyclass(module = "jazmin")]
struct Writer {
    state: Mutex<Writing>,
    /// What `progress` raised, which stopped the writing: given on as it is, in place of the core's error.
    stopped: Arc<Mutex<Option<PyErr>>>,
    path: PathBuf,
    /// A file at the path itself is written to, and not one beside a file that was there: what is written of it is
    /// removed if the writer fails or is given up.
    in_place: bool,
    /// The file's tables as they were declared (one, with no name, in a file of one table), each with its
    /// columns' names as Python text, to look up in a row that is a dict; and the one rows go to.
    tables: Vec<(WriteTable, Vec<Py<PyString>>)>,
    current: AtomicUsize,
    /// The rows written to the table rows go to.
    rows: AtomicU64,
    values: Values,
}

/// What turns Python values into a table's values, for a writer and an update.
struct Values {
    /// `decimal.Decimal`, looked up for the first value of a decimal column that is not text or an `int`.
    decimal: OnceLock<Py<PyAny>>,
    /// `datetime.datetime` and the start of 1970 in UTC, looked up for the first value of a time column: a writer of
    /// neither imports neither module.
    time: OnceLock<(Py<PyAny>, Py<PyAny>)>,
}

impl Values {
    fn new(_py: Python<'_>) -> PyResult<Values> {
        Ok(Values {
            decimal: OnceLock::new(),
            time: OnceLock::new(),
        })
    }

    fn decimal<'a>(&'a self, py: Python<'_>) -> PyResult<&'a Py<PyAny>> {
        if let Some(decimal) = self.decimal.get() {
            return Ok(decimal);
        }
        let decimal = py.import("decimal")?.getattr("Decimal")?.unbind();
        Ok(self.decimal.get_or_init(|| decimal))
    }

    fn time<'a>(&'a self, py: Python<'_>) -> PyResult<&'a (Py<PyAny>, Py<PyAny>)> {
        if let Some(time) = self.time.get() {
            return Ok(time);
        }
        let datetime = py.import("datetime")?;
        let utc = datetime.getattr("timezone")?.getattr("utc")?;
        let class = datetime.getattr("datetime")?;
        let time = (class.clone().unbind(), class.call1((1970, 1, 1, 0, 0, 0, 0, utc))?.unbind());
        Ok(self.time.get_or_init(|| time))
    }

    /// A Python value as the value of a column, of a list's item or of an object's field: only the Python type of
    /// its type, and for some a second that loses nothing (an `int` in a float or a decimal column, text of digits
    /// in a decimal column). A list is a list or a tuple; an object is a dict by its fields' names, where a field
    /// left out is null and a name it has not is refused. `place` names it in a message.
    fn value(&self, py: Python<'_>, column: &Column, value: &Bound<'_, PyAny>, place: &Place<'_>) -> PyResult<Value> {
        if value.is_none() {
            return Ok(Value::Null);
        }
        let unfit = || -> PyErr {
            let given = value.get_type().name().map(|name| name.to_string()).unwrap_or_default();
            invalid(format!(
                "Column '{place}' is {}: a value of type {given} cannot be written to it",
                column.column_type.name()
            ))
        };
        let is_bool = value.is_instance_of::<PyBool>();
        Ok(match column.column_type {
            Type::Bool => Value::Bool(value.cast::<PyBool>().map_err(|_| unfit())?.is_true()),
            Type::Int if !is_bool && value.is_instance_of::<PyInt>() => Value::Int(
                value
                    .extract::<i64>()
                    .map_err(|_| invalid(format!("Column '{place}': {value} does not fit in 64 bits")))?,
            ),
            Type::Float if !is_bool => match value.cast::<PyFloat>() {
                Ok(f) => Value::Float(f.value()),
                Err(_) if value.is_instance_of::<PyInt>() => Value::Float(
                    value
                        .extract::<f64>()
                        .map_err(|_| invalid(format!("Column '{place}': {value} is too large for a float")))?,
                ),
                Err(_) => return Err(unfit()),
            },
            Type::Decimal if !is_bool => {
                if let Ok(text) = value.cast::<PyString>() {
                    Value::Decimal(text.to_cow()?.into_owned())
                } else if value.is_instance_of::<PyInt>() {
                    Value::Decimal(value.str()?.to_string())
                } else if value.is_instance(self.decimal(py)?.bind(py))? {
                    // Its digits with no exponent: as str() gives them, which is quicker, unless that has one. What is
                    // not a number (NaN, Infinity) is refused by the core.
                    let text = value.str()?;
                    let text = text.to_cow()?;
                    if text.contains(['E', 'e']) {
                        Value::Decimal(value.call_method1("__format__", ("f",))?.extract()?)
                    } else {
                        Value::Decimal(text.into_owned())
                    }
                } else {
                    return Err(unfit());
                }
            }
            Type::String => Value::String(value.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned()),
            Type::DateTime => {
                let (datetime, epoch) = self.time(py)?;
                if !value.is_instance(datetime.bind(py))? {
                    return Err(unfit());
                }
                if value.call_method0("utcoffset")?.is_none() {
                    return Err(invalid(format!(
                        "Column '{place}': a datetime must have a time zone (for example tzinfo=timezone.utc)"
                    )));
                }
                // Whole numbers only: the milliseconds since 1970, and what is less than one is cut off.
                let since = value.sub(epoch.bind(py))?;
                let part = |name: &str| since.getattr(name)?.extract::<i64>();
                Value::DateTime(part("days")? * 86_400_000 + part("seconds")? * 1000 + part("microseconds")? / 1000)
            }
            Type::Binary => {
                if let Ok(bytes) = value.cast::<PyBytes>() {
                    Value::Binary(bytes.as_bytes().to_vec())
                } else if let Ok(bytes) = value.cast::<PyByteArray>() {
                    Value::Binary(bytes.to_vec())
                } else {
                    return Err(unfit());
                }
            }
            Type::Json => Value::Json(json_of(value, 0).map_err(|why| invalid(format!("Column '{place}': {why}")))?),
            Type::List => {
                let Some(item) = column.item.as_deref() else {
                    return Err(unfit());
                };
                if !(value.is_instance_of::<PyList>() || value.is_instance_of::<PyTuple>()) {
                    return Err(unfit());
                }
                let place = Place::Item(place);
                let mut items = Vec::with_capacity(value.len()?);
                for value in value.try_iter()? {
                    items.push(self.value(py, item, &value?, &place)?);
                }
                Value::List(items)
            }
            Type::Object => {
                let by_name = value.cast::<PyDict>().map_err(|_| unfit())?;
                let mut values = Vec::with_capacity(column.fields.len());
                let mut found = 0;
                for field in &column.fields {
                    match by_name.get_item(field.name.as_str())? {
                        Some(value) => {
                            found += 1;
                            values.push(self.value(py, field, &value, &Place::Field(place, &field.name))?);
                        }
                        None => values.push(Value::Null),
                    }
                }
                if found != by_name.len() {
                    for name in by_name.keys() {
                        let known = match name.cast::<PyString>() {
                            Ok(name) => column.fields.iter().any(|field| *field.name == *name.to_cow().unwrap_or_default()),
                            Err(_) => false,
                        };
                        if !known {
                            return Err(invalid(format!("Column '{place}' has no field {}", name.repr()?)));
                        }
                    }
                }
                Value::Object(values)
            }
            _ => return Err(unfit()),
        })
    }

    /// A row from Python: a dict by the columns' names (a name left out is null, a name the table has not is
    /// refused), or a list or tuple of values in the order of the columns.
    fn row(&self, py: Python<'_>, columns: &[Column], names: &[Py<PyString>], row: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
        let mut values = Vec::with_capacity(columns.len());
        if let Ok(by_name) = row.cast::<PyDict>() {
            let mut found = 0;
            for (column, name) in columns.iter().zip(names) {
                match by_name.get_item(name.bind(py))? {
                    Some(value) => {
                        found += 1;
                        values.push(self.value(py, column, &value, &Place::Column(&column.name))?);
                    }
                    None => values.push(Value::Null),
                }
            }
            if found != by_name.len() {
                for name in by_name.keys() {
                    let known = match name.cast::<PyString>() {
                        Ok(name) => columns.iter().any(|column| *column.name == *name.to_cow().unwrap_or_default()),
                        Err(_) => false,
                    };
                    if !known {
                        return Err(invalid(format!("The table has no column {}", name.repr()?)));
                    }
                }
            }
        } else if row.is_instance_of::<PyList>() || row.is_instance_of::<PyTuple>() {
            let given = row.len()?;
            if given != columns.len() {
                return Err(invalid(format!("A row has {given} values and the table {} columns", columns.len())));
            }
            for (column, value) in columns.iter().zip(row.try_iter()?) {
                values.push(self.value(py, column, &value?, &Place::Column(&column.name))?);
            }
        } else {
            return Err(PyTypeError::new_err(
                "A row is a dict by the columns' names, or a list or tuple of values in the order of the columns",
            ));
        }
        Ok(values)
    }

    /// Rows from Python: a list, tuple or other iterable of rows (see `row`). `what` names them in a message.
    fn rows(&self, py: Python<'_>, columns: &[Column], names: &[Py<PyString>], rows: &Bound<'_, PyAny>, what: &str) -> PyResult<Vec<Vec<Value>>> {
        if rows.is_instance_of::<PyDict>() || rows.is_instance_of::<PyString>() || rows.is_instance_of::<PyBytes>() {
            return Err(PyTypeError::new_err(format!(
                "{what} is a list of rows: dicts by the columns' names, or tuples"
            )));
        }
        let mut out = Vec::new();
        if is_table(rows)? {
            Source::open(py, rows, Some(columns))?
                .rows(py, self, columns, |rows| {
                    for row in rows {
                        out.push(row.map_err(raise)?);
                    }
                    Ok(())
                })
                .map_err(|error| prefixed(py, error, what))?;
            return Ok(out);
        }
        let rows = rows
            .try_iter()
            .map_err(|_| PyTypeError::new_err(format!("{what} is a list of rows: dicts by the columns' names, or tuples")))?;
        for row in rows {
            out.push(self.row(py, columns, names, &row?).map_err(|error| prefixed(py, error, what))?);
        }
        Ok(out)
    }
}

/// Whether this is a table of another package, to be written by its columns: one that gives Arrow data (pyarrow,
/// polars, pandas from 2.2), or a pandas `DataFrame`.
fn is_table(data: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(data.hasattr("__arrow_c_stream__")? || data.hasattr("__arrow_c_array__")? || (data.hasattr("iloc")? && data.hasattr("columns")?))
}

/// A table of another package as Arrow record batches (`jazmin/_tables.py`).
struct Source<'py> {
    source: Bound<'py, PyAny>,
    schema: core::ArrowSchema,
}

impl<'py> Source<'py> {
    /// `columns` are those it is written to, when they are known.
    fn open(py: Python<'py>, data: &Bound<'py, PyAny>, columns: Option<&[Column]>) -> PyResult<Source<'py>> {
        let targets = PyDict::new(py);
        for column in columns.unwrap_or_default() {
            targets.set_item(&column.name, column.column_type.name())?;
        }
        let source = py.import("jazmin._tables")?.getattr("Source")?.call1((data, targets))?;
        let schema = Source::read(&source, "schema")?;
        Ok(Source { source, schema })
    }

    fn read(source: &Bound<'py, PyAny>, name: &str) -> PyResult<core::ArrowSchema> {
        core::ArrowSchema::read(source.getattr(name)?.cast::<PyBytes>()?.as_bytes()).map_err(raise)
    }

    /// The columns of a table made for it.
    fn columns(&self) -> PyResult<Vec<Column>> {
        Source::read(&self.source, "types")?.columns().map_err(raise)
    }

    /// Gives every row to `take`, which runs without Python's lock, a part of the table at a time.
    fn rows(
        &self,
        py: Python<'py>,
        values: &Values,
        columns: &[Column],
        mut take: impl FnMut(&mut dyn Iterator<Item = core::Result<Vec<Value>>>) -> PyResult<()> + Send,
    ) -> PyResult<()> {
        let schema = &self.schema;
        for part in self.source.try_iter()? {
            let (batch, given): (Bound<'py, PyBytes>, Bound<'py, PyDict>) = part?.extract()?;
            let batch = batch.as_bytes();
            if given.is_empty() {
                py.detach(|| take(&mut schema.rows(batch, columns).map_err(raise)?))?;
                continue;
            }
            let mut rows = py.detach(|| schema.rows(batch, columns)?.collect::<core::Result<Vec<_>>>()).map_err(raise)?;
            for (at, column) in columns.iter().enumerate() {
                if let Some(given) = given.get_item(&column.name)? {
                    let place = Place::Column(&column.name);
                    for (row, value) in rows.iter_mut().zip(given.try_iter()?) {
                        row[at] = values.value(py, column, &value?, &place)?;
                    }
                }
            }
            py.detach(|| take(&mut rows.into_iter().map(Ok)))?;
        }
        Ok(())
    }
}

/// The file an export is written to. It is made when the first bytes are written to it: an export that is asked for
/// what its table has not is refused before then, and the file that was at its path stays. Over a file that is there
/// it is written beside that file and takes its place when it is whole (`Output`): an export that fails part way
/// leaves the file that was there as it was, and where none was it leaves none.
struct LazyFile<'a> {
    path: &'a std::path::Path,
    out: Option<BufWriter<Output>>,
    /// What is written is a file at the path itself (and not a device or a pipe): it is removed when the export fails.
    mine: bool,
}

impl<'a> LazyFile<'a> {
    fn new(path: &'a std::path::Path) -> Self {
        LazyFile { path, out: None, mine: false }
    }

    /// The export is whole. One written beside a file that was there is put on storage first, so that a power
    /// failure never leaves less than that file, and then takes its place.
    fn done(mut self) -> core::Result<()> {
        let Some(out) = self.out.take() else {
            return Ok(());
        };
        let whole = out.into_inner().map_err(|error| error.into_error().into()).and_then(|out| match out.beside {
            Some(_) => out.done(),
            None => Ok(()),
        });
        if whole.is_err() {
            self.remove();
        }
        whole
    }

    /// The export failed: nothing of it is left. What was written beside a file goes as it is dropped.
    fn give_up(mut self) {
        self.out = None;
        self.remove();
    }

    fn remove(&self) {
        if self.mine {
            let _ = std::fs::remove_file(self.path);
        }
    }
}

impl Write for LazyFile<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.out.is_none() {
            let there = std::fs::metadata(self.path).ok(); // through a symbolic link: what the link names
            let out = match Output::over(self.path, there.as_ref())? {
                Some(beside) => beside,
                None => {
                    let file = std::fs::File::create(self.path)?;
                    self.mine = there.is_none_or(|was| was.is_file());
                    Output {
                        file: Some(file),
                        fresh: false,
                        beside: None,
                    }
                }
            };
            self.out = Some(BufWriter::new(out));
        }
        self.out.as_mut().expect("the file was made").write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match &mut self.out {
            Some(out) => out.flush(),
            None => Ok(()),
        }
    }
}

/// A CSV delimiter: one character.
fn csv_delimiter(given: &str) -> PyResult<char> {
    let mut chars = given.chars();
    match (chars.next(), chars.next()) {
        (Some(delimiter), None) => Ok(delimiter),
        _ => Err(invalid("The CSV delimiter is one character")),
    }
}

/// CSV to read: bytes that Python holds, or the path of a file.
enum CsvSource {
    Bytes(pyo3::pybacked::PyBackedBytes),
    Path(PathBuf),
}

/// CSV as it is read, a block at a time.
enum CsvInput<'a> {
    Bytes(&'a [u8]),
    File(std::fs::File),
}

impl Read for CsvInput<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        match self {
            CsvInput::Bytes(bytes) => bytes.read(out),
            CsvInput::File(file) => file.read(out),
        }
    }
}

impl CsvSource {
    fn of(given: &Bound<'_, PyAny>) -> PyResult<CsvSource> {
        if given.is_instance_of::<PyBytes>() {
            return Ok(CsvSource::Bytes(given.extract()?));
        }
        Ok(CsvSource::Path(
            given
                .extract()
                .map_err(|_| PyTypeError::new_err("CSV is read from bytes, or from the path of a file"))?,
        ))
    }

    fn input(&self) -> core::Result<CsvInput<'_>> {
        Ok(match self {
            CsvSource::Bytes(bytes) => CsvInput::Bytes(bytes),
            CsvSource::Path(path) => CsvInput::File(std::fs::File::open(path)?),
        })
    }
}

/// The columns of CSV (bytes, or the path of a file), worked out from every record: see `jazmin.from_csv`.
#[pyfunction]
#[pyo3(signature = (source, delimiter, infer_types))]
fn _csv_columns<'py>(py: Python<'py>, source: &Bound<'py, PyAny>, delimiter: &str, infer_types: bool) -> PyResult<Vec<Bound<'py, PyDict>>> {
    let delimiter = csv_delimiter(delimiter)?;
    let source = CsvSource::of(source)?;
    let columns = py.detach(|| core::csv_columns(source.input()?, delimiter, infer_types)).map_err(raise)?;
    columns.iter().map(|column| column_dict(py, column)).collect()
}

/// JSON to read: bytes that Python holds, or the path of a file. A JSON file is read whole (spec 10.1), so there is
/// one source for both the columns and the rows.
/// JSON to read: bytes that Python holds, or the path of a file. Read a block at a time (spec 10.1), so a file of any
/// size takes one block and the one object being read, never the whole file.
enum JsonSource {
    Bytes(pyo3::pybacked::PyBackedBytes),
    Path(PathBuf),
}

/// JSON as it is read, a block at a time.
enum JsonInput<'a> {
    Bytes(&'a [u8]),
    File(std::fs::File),
}

impl Read for JsonInput<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        match self {
            JsonInput::Bytes(bytes) => bytes.read(out),
            JsonInput::File(file) => file.read(out),
        }
    }
}

impl JsonSource {
    fn of(given: &Bound<'_, PyAny>) -> PyResult<JsonSource> {
        if given.is_instance_of::<PyBytes>() {
            return Ok(JsonSource::Bytes(given.extract()?));
        }
        Ok(JsonSource::Path(
            given
                .extract()
                .map_err(|_| PyTypeError::new_err("JSON is read from bytes, or from the path of a file"))?,
        ))
    }

    fn input(&self) -> core::Result<JsonInput<'_>> {
        Ok(match self {
            JsonSource::Bytes(bytes) => JsonInput::Bytes(bytes),
            JsonSource::Path(path) => JsonInput::File(std::fs::File::open(path)?),
        })
    }
}

/// The columns of JSON (bytes, or the path of a file), worked out from its objects: see `jazmin.from_json`.
#[pyfunction]
#[pyo3(signature = (source, detect_dates))]
fn _json_columns<'py>(py: Python<'py>, source: &Bound<'py, PyAny>, detect_dates: bool) -> PyResult<Vec<Bound<'py, PyDict>>> {
    let source = JsonSource::of(source)?;
    let columns = py.detach(|| core::json_columns(source.input()?, detect_dates)).map_err(raise)?;
    columns.iter().map(|column| column_dict(py, column)).collect()
}

/// XML to read: bytes that Python holds, or the path of a file. Read a block at a time (spec 10.3), so a file of any
/// size takes one block and the row being built, never the whole file.
enum XmlSource {
    Bytes(pyo3::pybacked::PyBackedBytes),
    Path(PathBuf),
}

/// XML as it is read, a block at a time.
enum XmlInput<'a> {
    Bytes(&'a [u8]),
    File(std::fs::File),
}

impl Read for XmlInput<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        match self {
            XmlInput::Bytes(bytes) => bytes.read(out),
            XmlInput::File(file) => file.read(out),
        }
    }
}

impl XmlSource {
    fn of(given: &Bound<'_, PyAny>) -> PyResult<XmlSource> {
        if given.is_instance_of::<PyBytes>() {
            return Ok(XmlSource::Bytes(given.extract()?));
        }
        Ok(XmlSource::Path(
            given
                .extract()
                .map_err(|_| PyTypeError::new_err("XML is read from bytes, or from the path of a file"))?,
        ))
    }

    fn input(&self) -> core::Result<XmlInput<'_>> {
        Ok(match self {
            XmlSource::Bytes(bytes) => XmlInput::Bytes(bytes),
            XmlSource::Path(path) => XmlInput::File(std::fs::File::open(path)?),
        })
    }
}

/// The columns of XML (bytes, or the path of a file), worked out from its rows: see `jazmin.from_xml`.
#[pyfunction]
#[pyo3(signature = (source, infer_types))]
fn _xml_columns<'py>(py: Python<'py>, source: &Bound<'py, PyAny>, infer_types: bool) -> PyResult<Vec<Bound<'py, PyDict>>> {
    let source = XmlSource::of(source)?;
    let columns = py.detach(|| core::xml_columns(source.input()?, infer_types)).map_err(raise)?;
    columns.iter().map(|column| column_dict(py, column)).collect()
}

/// A refused value's error with `what` before its message, of the same type; any other error as it is.
fn prefixed(py: Python<'_>, error: PyErr, what: &str) -> PyErr {
    let message = format!("{what}: {}", error.value(py));
    if error.is_instance_of::<JazminValidationError>(py) {
        invalid(message)
    } else if error.is_instance_of::<PyTypeError>(py) {
        PyTypeError::new_err(message)
    } else {
        error
    }
}

impl Writer {
    /// The error of a call that wrote: what `progress` raised if that stopped it, else the core's own.
    fn failed(&self, error: core::Error) -> PyErr {
        let raised = self.stopped.lock().unwrap_or_else(PoisonError::into_inner).take();
        raised.unwrap_or_else(|| raise(error))
    }

    fn row(&self, py: Python<'_>, row: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
        let (table, names) = &self.tables[self.current.load(Ordering::Relaxed)];
        self.values.row(py, &table.columns, names, row)
    }

    fn write(&self, py: Python<'_>, row: &Bound<'_, PyAny>) -> PyResult<()> {
        let values = self.row(py, row)?;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Writing::Open(writer) = &mut *state else {
            return Err(PyValueError::new_err("The writer is closed"));
        };
        writer.write_row(values).map_err(|error| self.failed(error))?;
        self.rows.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Writes every row of a table of another package.
    fn write_table(&self, py: Python<'_>, source: &Source<'_>) -> PyResult<u64> {
        let (table, _) = &self.tables[self.current.load(Ordering::Relaxed)];
        let mut written = 0;
        source.rows(py, &self.values, &table.columns, |rows| {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let Writing::Open(writer) = &mut *state else {
                return Err(PyValueError::new_err("The writer is closed"));
            };
            for row in rows {
                writer.write_row(row.map_err(raise)?).map_err(|error| self.failed(error))?;
                self.rows.fetch_add(1, Ordering::Relaxed);
                written += 1;
            }
            Ok(())
        })?;
        Ok(written)
    }

    fn open(&self) -> PyResult<()> {
        match &*self.state.lock().unwrap_or_else(PoisonError::into_inner) {
            Writing::Open(_) => Ok(()),
            _ => Err(PyValueError::new_err("The writer is closed")),
        }
    }

    /// After the writer is closed without its end: what it wrote at the path itself is removed. One that wrote
    /// beside a file that was there removes nothing here: that file stays, and what was written went with the writer.
    fn remove_written(&self) {
        if self.in_place {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[pymethods]
impl Writer {
    #[new]
    #[pyo3(signature = (file, columns=None, *, metadata=None, note=None, chunk_rows=4096, chunk_bytes=1_048_576, codec="deflate", level=6, indexes=None, sorted_by=None, tables=None, key=None, password=None, kdf_iterations=600_000, access=None, package=None, shapes=None, locks=None, links=None, regroup=false, compact_indexes=false, progress=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        py: Python<'_>,
        file: &Bound<'_, PyAny>,
        columns: Option<&Bound<'_, PyAny>>,
        metadata: Option<&Bound<'_, PyAny>>,
        note: Option<String>,
        chunk_rows: usize,
        chunk_bytes: usize,
        codec: &str,
        level: u8,
        indexes: Option<&Bound<'_, PyAny>>,
        sorted_by: Option<&Bound<'_, PyAny>>,
        tables: Option<&Bound<'_, PyAny>>,
        key: Option<String>,
        password: Option<String>,
        kdf_iterations: u32,
        access: Option<&Bound<'_, PyAny>>,
        package: Option<&Bound<'_, PyAny>>,
        shapes: Option<&Bound<'_, PyAny>>,
        locks: Option<&Bound<'_, PyAny>>,
        links: Option<&Bound<'_, PyAny>>,
        regroup: bool,
        compact_indexes: bool,
        progress: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Writer> {
        let progress = progress.filter(|progress| !progress.is_none());
        if progress.is_some_and(|progress| !progress.is_callable()) {
            return Err(PyTypeError::new_err("progress is a function that takes a dict: stage, done and total"));
        }
        let unfit = || PyTypeError::new_err("A writer takes the path of the file to make (str or os.PathLike)");
        if file.is_instance_of::<PyBytes>() || file.is_instance_of::<PyByteArray>() {
            return Err(unfit());
        }
        let path: PathBuf = file.extract().map_err(|_| unfit())?;
        // The columns of one table with no name, or tables, each with its name.
        let (columns, tables) = (columns.filter(|given| !given.is_none()), tables.filter(|given| !given.is_none()));
        let (named, mut tables) = match (columns, tables) {
            (Some(columns), None) => {
                let (columns, masks) = columns_of(columns)?;
                let table = WriteTable {
                    columns,
                    masks,
                    ..WriteTable::default()
                };
                (false, vec![table])
            }
            (None, Some(tables)) => {
                let unfit = || PyTypeError::new_err("A table is a dict, for example {'name': 'people', 'columns': [...]}");
                if tables.is_instance_of::<PyString>() || tables.is_instance_of::<PyBytes>() {
                    return Err(unfit());
                }
                let tables = tables
                    .try_iter()
                    .map_err(|_| unfit())?
                    .map(|table| table_of(&table?))
                    .collect::<PyResult<Vec<WriteTable>>>()?;
                (true, tables)
            }
            _ => return Err(PyTypeError::new_err("A writer takes the columns of its one table, or tables: one of the two")),
        };
        let order = sorted_by_of(sorted_by)?;
        let mut options = WriteOptions {
            chunk_rows,
            chunk_bytes,
            codec: match codec {
                "deflate" => Codec::Deflate,
                "none" => Codec::None,
                other => return Err(invalid(format!("'{other}' is not a codec this version writes: deflate or none"))),
            },
            level,
            metadata: match metadata {
                Some(metadata) if !metadata.is_none() => Some(json_of(metadata, 0).map_err(|why| invalid(format!("The metadata: {why}")))?),
                _ => None,
            },
            links: links.map_or(Ok(None), links_of)?,
            created: None,
            // This version's note (spec 11.3); an empty note is left out.
            note: note.filter(|note| !note.is_empty()),
            package: package.filter(|given| !given.is_none()).map(package_of).transpose()?,
            shapes: shapes
                .filter(|given| !given.is_none())
                .map(|given| shapes_of("shapes", given))
                .transpose()?
                .unwrap_or_default(),
            locks: locks.filter(|given| !given.is_none()).map(locks_of).transpose()?.unwrap_or_default(),
            indexes: indexes_of(indexes)?,
            sorted_by: order.0,
            sort: order.1,
            key,
            password,
            kdf_iterations,
            access: access.filter(|given| !given.is_none()).map(access_of).transpose()?,
            regroup,
            compact_indexes,
        };
        // The masks of a file of one table are the access's (a file of tables has them in each table).
        if !named && !tables[0].masks.is_empty() {
            let masks = std::mem::take(&mut tables[0].masks);
            match options.access.as_mut() {
                Some(access) => access.masks = masks,
                None => {
                    return Err(invalid(format!(
                        "Column '{}': masked columns need an access-controlled file (spec 7.6.8): only its keys can be given a column masked",
                        masks[0].column
                    )))
                }
            }
        }
        if chunk_rows == 0 {
            return Err(invalid("chunk_rows is at least 1"));
        }
        if level > 10 {
            return Err(invalid("level is 0 (fastest) to 10 (smallest)"));
        }
        // What the core refuses, it refuses before it writes: a file that was there is left as it was, and one made
        // now is removed.
        let Opened { out, made, in_place } = Output::open(&path)?;
        let mut writer = match core_writer(BufWriter::new(out), named, &tables, &options) {
            Ok(writer) => writer,
            Err(error) => {
                if made {
                    let _ = std::fs::remove_file(&path);
                }
                return Err(raise(error));
            }
        };
        let stopped = Arc::new(Mutex::new(None));
        if let Some(progress) = progress {
            let (progress, heard) = (progress.clone().unbind(), stopped.clone());
            writer.on_progress(move |at| {
                Python::attach(|py| {
                    py.check_signals()?; // Ctrl+C stops the writing between two chunks
                    let report = PyDict::new(py);
                    report.set_item("stage", at.stage.name())?;
                    report.set_item("done", at.done)?;
                    report.set_item("total", at.total)?;
                    progress.call1(py, (report,))?;
                    Ok(())
                })
                .map_err(|error: PyErr| {
                    *heard.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                    core::Error::Validation("The writing was stopped".into())
                })
            });
        }
        Ok(Writer {
            state: Mutex::new(Writing::Open(Box::new(writer))),
            stopped,
            path,
            in_place,
            tables: tables
                .into_iter()
                .map(|table| {
                    let names = table.columns.iter().map(|column| PyString::new(py, &column.name).unbind()).collect();
                    (table, names)
                })
                .collect(),
            current: AtomicUsize::new(0),
            rows: AtomicU64::new(0),
            values: Values::new(py)?,
        })
    }

    /// The name of the table rows go to: empty in a file of one table.
    #[getter]
    fn table(&self) -> String {
        self.tables[self.current.load(Ordering::Relaxed)].0.name.clone()
    }

    /// Starts another of the tables the writer was given: rows written from now on go to it. Tables are written
    /// in any order, each once; the table rows went to until now is done, and one that is never started is
    /// written with no rows.
    fn start_table(&self, name: &str) -> PyResult<()> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Writing::Open(writer) = &mut *state else {
            return Err(PyValueError::new_err("The writer is closed"));
        };
        writer.start_table(name).map_err(|error| self.failed(error))?;
        if let Some(index) = self.tables.iter().position(|(table, _)| table.name == name) {
            self.current.store(index, Ordering::Relaxed);
            self.rows.store(0, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Stores a file in the file being written (an embedded file), under `path`: a relative path with `/` between
    /// its parts. Its bytes are `content` (bytes, a bytearray, or text, stored as UTF-8), or those of `file`, the
    /// path of a file on disk, which is read a block at a time. `type` is its media type (else from the path's
    /// extension), `groups` the file groups that see it, and `actions` what viewers may do with it: a dict such as
    /// `{"save": False}`. For a shared (access-controlled) file, `group_actions` gives some of the file's groups
    /// their own actions in place of `actions`, a dict of each group's actions by its name (for example
    /// `{"hr": {"save": True}, "staff": {"save": False}}`), and `page` makes the file a page of the document that
    /// only its groups' keys know of, a dict `{"title", "online", "table", "pdf", "actions", "order"}`; the core
    /// refuses either on a file that is not shared. `lock` is the id of one of the writer's `locks`, that must be
    /// opened before the file is read. May be called at any time before the file is finished. What is refused is not
    /// stored, and the writer can go on.
    #[pyo3(signature = (path, content=None, *, file=None, r#type=None, groups=None, actions=None, group_actions=None, page=None, lock=None))]
    #[allow(clippy::too_many_arguments)]
    fn add_file(
        &self,
        path: &str,
        content: Option<&Bound<'_, PyAny>>,
        file: Option<PathBuf>,
        r#type: Option<String>,
        groups: Option<&Bound<'_, PyAny>>,
        actions: Option<&Bound<'_, PyAny>>,
        group_actions: Option<&Bound<'_, PyAny>>,
        page: Option<&Bound<'_, PyAny>>,
        lock: Option<String>,
    ) -> PyResult<()> {
        let stored = file_settings(path, r#type, groups, actions, group_actions, page, lock)?;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Writing::Open(writer) = &mut *state else {
            return Err(PyValueError::new_err("The writer is closed"));
        };
        // The bytes are read where Python has them: they may be many.
        match (content.filter(|given| !given.is_none()), file) {
            (Some(content), None) => {
                if let Ok(text) = content.cast::<PyString>() {
                    writer.add_file(&stored, text.to_cow()?.as_bytes())
                } else if let Ok(bytes) = content.cast::<PyBytes>() {
                    writer.add_file(&stored, bytes.as_bytes())
                } else if let Ok(bytes) = content.cast::<PyByteArray>() {
                    writer.add_file(&stored, &bytes.to_vec())
                } else {
                    return Err(not_content());
                }
            }
            (None, Some(file)) => writer.add_file_from(&stored, &mut std::fs::File::open(file)?),
            _ => return Err(one_content(path)),
        }
        .map_err(raise)
    }

    /// The columns of the table rows go to, in order, each a dict as `Reader.columns` gives it.
    #[getter]
    fn columns<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let out = PyList::empty(py);
        for column in &self.tables[self.current.load(Ordering::Relaxed)].0.columns {
            out.append(column_dict(py, column)?)?;
        }
        Ok(out)
    }

    /// How many rows have been written to the table rows go to.
    #[getter]
    fn row_count(&self) -> u64 {
        self.rows.load(Ordering::Relaxed)
    }

    /// Whether the file was finished, or given up.
    #[getter]
    fn closed(&self) -> bool {
        self.open().is_err()
    }

    /// Writes one row: a dict by the columns' names (a name left out is null), or a list or tuple of values in the
    /// order of the columns. A value must be of its column's Python type; a row that is refused is not written, and
    /// the writer can go on.
    fn write_row(&self, py: Python<'_>, row: &Bound<'_, PyAny>) -> PyResult<()> {
        self.write(py, row)
    }

    /// Writes every row of an iterable, and gives their number. It is read a row at a time, so it may be a
    /// generator over more rows than fit in memory. In place of rows it takes a whole table: a pandas `DataFrame`, a
    /// pyarrow `Table`, `RecordBatch` or `RecordBatchReader`, or another that gives Arrow data, such as polars'. Its
    /// columns are found by name; one it has not is null. Needs pyarrow: `pip install jazmin[arrow]`.
    fn write_rows(&self, py: Python<'_>, rows: &Bound<'_, PyAny>) -> PyResult<u64> {
        self.open()?;
        if is_table(rows)? {
            let (table, _) = &self.tables[self.current.load(Ordering::Relaxed)];
            return self.write_table(py, &Source::open(py, rows, Some(&table.columns))?);
        }
        let mut written = 0;
        for row in rows.try_iter()? {
            self.write(py, &row?)?;
            written += 1;
        }
        Ok(written)
    }

    /// Writes every record of CSV (bytes, or the path of a file) as a row of the table rows go to, and gives their
    /// number: see `jazmin.from_csv`. With `by_name` the header names the table's columns; otherwise the fields are
    /// the columns in their order. The CSV is read a block at a time and no Python value is made of it.
    #[pyo3(signature = (source, delimiter, by_name))]
    fn _write_csv(&self, py: Python<'_>, source: &Bound<'_, PyAny>, delimiter: &str, by_name: bool) -> PyResult<u64> {
        self.open()?;
        let delimiter = csv_delimiter(delimiter)?;
        let source = CsvSource::of(source)?;
        let columns = self.tables[self.current.load(Ordering::Relaxed)].0.columns.clone();
        let (written, result) = py.detach(|| {
            let mut written = 0;
            let all = || {
                let mut rows = core::CsvRows::new(source.input()?, delimiter, columns, by_name)?;
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                let Writing::Open(writer) = &mut *state else {
                    return Err(core::Error::Validation("The writer is closed".into()));
                };
                while let Some(row) = rows.next_row()? {
                    writer.write_row(row)?;
                    written += 1;
                }
                Ok(())
            };
            let result = all();
            (written, result)
        });
        self.rows.fetch_add(written, Ordering::Relaxed);
        result.map_err(|error| self.failed(error))?;
        Ok(written)
    }

    /// Writes the rows of JSON (bytes, or the path of a file) as the table's columns, and gives the number written:
    /// see `jazmin.from_json`. The columns are the table's (worked out or given); a field that is no column is left
    /// out, and a column a row leaves out is null.
    #[pyo3(signature = (source,))]
    fn _write_json(&self, py: Python<'_>, source: &Bound<'_, PyAny>) -> PyResult<u64> {
        self.open()?;
        let source = JsonSource::of(source)?;
        let columns = self.tables[self.current.load(Ordering::Relaxed)].0.columns.clone();
        let (written, result) = py.detach(|| {
            let mut written = 0;
            let all = || {
                let mut rows = core::JsonRows::new(source.input()?, columns)?;
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                let Writing::Open(writer) = &mut *state else {
                    return Err(core::Error::Validation("The writer is closed".into()));
                };
                while let Some(row) = rows.next_row()? {
                    writer.write_row(row)?;
                    written += 1;
                }
                Ok(())
            };
            let result = all();
            (written, result)
        });
        self.rows.fetch_add(written, Ordering::Relaxed);
        result.map_err(|error| self.failed(error))?;
        Ok(written)
    }

    /// Writes the rows of XML (bytes, or the path of a file) as the table's columns, and gives the number written:
    /// see `jazmin.from_xml`. `by_name`: each element names a column; otherwise the elements are the columns in their
    /// order. The XML is read a block at a time and no Python value is made of it.
    #[pyo3(signature = (source, by_name))]
    fn _write_xml(&self, py: Python<'_>, source: &Bound<'_, PyAny>, by_name: bool) -> PyResult<u64> {
        self.open()?;
        let source = XmlSource::of(source)?;
        let columns = self.tables[self.current.load(Ordering::Relaxed)].0.columns.clone();
        let (written, result) = py.detach(|| {
            let mut written = 0;
            let all = || {
                let mut rows = core::XmlRows::new(source.input()?, columns, by_name)?;
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                let Writing::Open(writer) = &mut *state else {
                    return Err(core::Error::Validation("The writer is closed".into()));
                };
                while let Some(row) = rows.next_row()? {
                    writer.write_row(row)?;
                    written += 1;
                }
                Ok(())
            };
            let result = all();
            (written, result)
        });
        self.rows.fetch_add(written, Ordering::Relaxed);
        result.map_err(|error| self.failed(error))?;
        Ok(written)
    }

    /// Finishes the file: what is left of the rows, then the lists that make it a JAZMIN file. Nothing more can
    /// be written. Called again, it does nothing.
    fn finish(&self, py: Python<'_>) -> PyResult<()> {
        let writer = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            match std::mem::replace(&mut *state, Writing::Finished) {
                Writing::Open(writer) => writer,
                Writing::Finished => return Ok(()),
                Writing::Aborted => {
                    *state = Writing::Aborted;
                    return Err(PyValueError::new_err("The writer is closed: the file was given up"));
                }
            }
        };
        // Other Python threads run while the last chunk is compressed and the file is written out. The file is on
        // storage before it is reported written (spec 11): a power failure after that leaves it whole. Written beside
        // a file that was there, it takes that file's place now.
        let finished = py.detach(|| {
            let out = writer.finish()?.into_inner().map_err(|error| core::Error::Io(error.into_error()))?;
            out.done()
        });
        if let Err(error) = finished {
            *self.state.lock().unwrap_or_else(PoisonError::into_inner) = Writing::Aborted;
            self.remove_written();
            return Err(self.failed(error));
        }
        Ok(())
    }

    /// Gives the file up: it is closed and removed, and a file that was at its path before stays as it was. A file
    /// that was finished stays. Called again, it does nothing.
    fn abort(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(*state, Writing::Open(_)) {
            *state = Writing::Aborted; // closes the file; one written beside a file that was there goes with it
            self.remove_written();
        }
    }

    fn __enter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The end of a `with` block: the file is finished, or given up when the block failed.
    #[pyo3(signature = (error_type, _error, _traceback))]
    fn __exit__(&self, py: Python<'_>, error_type: &Bound<'_, PyAny>, _error: &Bound<'_, PyAny>, _traceback: &Bound<'_, PyAny>) -> PyResult<bool> {
        if error_type.is_none() {
            if self.open().is_ok() {
                self.finish(py)?;
            }
        } else {
            self.abort();
        }
        Ok(false)
    }

    fn __repr__(&self) -> String {
        let state = match &*self.state.lock().unwrap_or_else(PoisonError::into_inner) {
            Writing::Open(_) => "",
            Writing::Finished => ", finished",
            Writing::Aborted => ", given up",
        };
        format!("<jazmin.Writer {:?}, {} rows{state}>", self.path, self.row_count())
    }
}

/// One table's changes from Python: the rows converted with its columns, the filters as the format's.
#[allow(clippy::too_many_arguments)]
fn changes_of<'py>(
    py: Python<'py>,
    values: &Values,
    columns: &[Column],
    insert: Option<&Bound<'py, PyAny>>,
    upsert: Option<&Bound<'py, PyAny>>,
    key_columns: Option<&Bound<'py, PyAny>>,
    delete: Option<&Bound<'py, PyAny>>,
    set: Option<&Bound<'py, PyAny>>,
    set_where: Option<&Bound<'py, PyAny>>,
) -> PyResult<core::TableChanges> {
    let given = |value: Option<&Bound<'py, PyAny>>| value.filter(|value| !value.is_none()).cloned();
    let names: Vec<Py<PyString>> = columns.iter().map(|column| PyString::new(py, &column.name).unbind()).collect();
    let rows = |value: Option<&Bound<'py, PyAny>>, what: &str| match given(value) {
        Some(rows) => values.rows(py, columns, &names, &rows, what),
        None => Ok(Vec::new()),
    };
    let filter = |value: Option<&Bound<'py, PyAny>>, what: &str| match given(value) {
        Some(filter) if filter.is_instance_of::<PyDict>() => filter_json(&filter, 0).map(Some),
        Some(_) => Err(PyTypeError::new_err(format!(
            "{what} is a filter: a dict, for example {{'country': 'ZA', 'score': {{'gt': 100}}}}"
        ))),
        None => Ok(None),
    };
    let mut changes = core::TableChanges {
        insert: rows(insert, "insert")?,
        upsert: rows(upsert, "upsert")?,
        delete: filter(delete, "delete")?,
        set_where: filter(set_where, "where")?,
        ..core::TableChanges::default()
    };
    if let Some(key_columns) = given(key_columns) {
        changes.key_columns = names_of(&key_columns, &|| PyTypeError::new_err("key_columns is a list of column names"))?;
    }
    if let Some(set) = given(set) {
        let set = set
            .cast::<PyDict>()
            .map_err(|_| PyTypeError::new_err("set is a dict of the values to set by column name, for example {'active': False}"))?;
        for (name, value) in set.iter() {
            let name = name
                .cast::<PyString>()
                .map_err(|_| PyTypeError::new_err("set: a column's name is text"))?
                .to_cow()?
                .into_owned();
            let column = columns
                .iter()
                .find(|column| column.name == name)
                .ok_or_else(|| invalid(format!("set: the table has no column '{name}'")))?;
            let value = values
                .value(py, column, &value, &Place::Column(&name))
                .map_err(|error| prefixed(py, error, "set"))?;
            changes.set.push((name, value));
        }
    }
    Ok(changes)
}

/// The indexes columns have after an update: a dict of a kind, a list of kinds or None, by column name.
fn indexes_after(given: &Bound<'_, PyAny>) -> PyResult<Vec<(String, Vec<String>)>> {
    let unfit =
        || PyTypeError::new_err("indexes is a dict of the indexes each column has afterwards, for example {'name': ['sorted', 'trigram'], 'note': None}");
    let mut indexes = Vec::new();
    for (column, kinds) in given.cast::<PyDict>().map_err(|_| unfit())?.iter() {
        let column = column.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
        let kinds = if kinds.is_none() {
            Vec::new()
        } else if let Ok(kind) = kinds.cast::<PyString>() {
            vec![kind.to_cow()?.into_owned()]
        } else {
            names_of(&kinds, &unfit)?
        };
        indexes.push((column, kinds));
    }
    Ok(indexes)
}

/// The masks an update changes: a dict of each column's new mask by its name, or None for none. Gives the masks, and the
/// columns that lose theirs.
fn masks_after(given: &Bound<'_, PyAny>) -> PyResult<(Vec<Mask>, Vec<String>)> {
    let unfit = || PyTypeError::new_err("masks is a dict of a column's new mask by its name, or None for none: {'card': {'lock': 'pay', 'show': {'last': 4}}}");
    let (mut masks, mut unmask) = (Vec::new(), Vec::new());
    for (column, mask) in given.cast::<PyDict>().map_err(|_| unfit())?.iter() {
        let column = column.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
        if mask.is_none() {
            unmask.push(column);
        } else {
            masks.push(mask_of(&column, &mask)?);
        }
    }
    Ok((masks, unmask))
}

/// One table's changes in an update, in the order insert, upsert, key_columns, delete, set, where, indexes, columns, sorted_by, masks.
/// The rows have the fields that `columns` gives.
fn table_changes_of<'py>(py: Python<'py>, values: &Values, columns: &[Column], given: [Option<&Bound<'py, PyAny>>; 10]) -> PyResult<core::TableChanges> {
    let [insert, upsert, key_columns, delete, set, set_where, indexes, new_fields, sorted_by, masks] = given;
    let new_fields = match new_fields.filter(|columns| !columns.is_none()) {
        Some(columns) => columns_of(columns)?,
        None => Default::default(),
    };
    if let Some(mask) = new_fields.1.first() {
        return Err(invalid(format!(
            "columns: '{}' has a mask: an update takes masks in masks={{'{0}': ...}}",
            mask.column
        )));
    }
    let grown = core::grown_columns(columns, &new_fields.0).map_err(raise)?;
    let (masks, unmask) = masks.filter(|masks| !masks.is_none()).map_or_else(|| Ok(Default::default()), masks_after)?;
    Ok(core::TableChanges {
        columns: new_fields.0,
        masks,
        unmask,
        indexes: match indexes.filter(|indexes| !indexes.is_none()) {
            Some(indexes) => indexes_after(indexes)?,
            None => Vec::new(),
        },
        sorted_by: match sorted_by.filter(|order| !order.is_none()) {
            Some(order) => {
                let (plain, sort) = sorted_by_of(Some(order))?;
                Some(if sort.is_empty() {
                    plain.into_iter().map(core::SortKey::new).collect()
                } else {
                    sort
                })
            }
            None => None,
        },
        ..changes_of(py, values, &grown, insert, upsert, key_columns, delete, set, set_where)?
    })
}

/// A table `update` adds, with where its rows come from.
struct AddedTable {
    table: WriteTable,
    names: Vec<Py<PyString>>,
    rows: Option<Py<PyAny>>,
}

impl AddedTable {
    fn new(py: Python<'_>, given: &Bound<'_, PyAny>) -> PyResult<AddedTable> {
        let unfit = || PyTypeError::new_err("add_tables: a table is a dict, for example {'name': 'visits', 'columns': [...], 'rows': [...]}");
        let given = given.cast::<PyDict>().map_err(|_| unfit())?.copy()?;
        let rows = given.get_item("rows")?.filter(|rows| !rows.is_none());
        if given.contains("rows")? {
            given.del_item("rows")?;
        }
        let table = table_of(given.as_any()).map_err(|error| prefixed(py, error, "add_tables"))?;
        if let Some(rows) = &rows {
            if rows.is_instance_of::<PyDict>() || rows.is_instance_of::<PyString>() || rows.is_instance_of::<PyBytes>() {
                return Err(PyTypeError::new_err(format!(
                    "add_tables: '{}': rows are dicts by the columns' names, or tuples, in a list or another iterable",
                    table.name
                )));
            }
        }
        Ok(AddedTable {
            names: table.columns.iter().map(|column| PyString::new(py, &column.name).unbind()).collect(),
            rows: rows.map(Bound::unbind),
            table,
        })
    }

    /// Gives the rows to `add`, a part of them at a time, while other Python threads run.
    fn write(&mut self, py: Python<'_>, values: &Values, add: &mut core::AddRow) -> PyResult<()> {
        const PART: usize = 512;
        let Some(rows) = self.rows.take() else { return Ok(()) };
        let rows = rows.into_bound(py);
        let columns = &self.table.columns;
        let place = format!("add_tables: '{}'", self.table.name);
        let placed = |error| prefixed(py, error, &place);
        if is_table(&rows)? {
            let source = Source::open(py, &rows, Some(columns)).map_err(placed)?;
            return source
                .rows(py, values, columns, |rows| {
                    for row in rows {
                        row.and_then(&mut *add).map_err(raise)?;
                    }
                    Ok(())
                })
                .map_err(placed);
        }
        let mut part = Vec::with_capacity(PART);
        let mut rows = rows.try_iter()?;
        loop {
            for row in rows.by_ref().take(PART) {
                part.push(values.row(py, columns, &self.names, &row?).map_err(placed)?);
            }
            if part.is_empty() {
                return Ok(());
            }
            py.detach(|| part.drain(..).try_for_each(&mut *add)).map_err(raise)?;
        }
    }
}

/// Links between tables, as a writer takes them; `None` when none are given.
fn links_of(links: &Bound<'_, PyAny>) -> PyResult<Option<Vec<core::Link>>> {
    if links.is_none() {
        return Ok(None);
    }
    let json = json_of(links, 0).map_err(|why| invalid(format!("The links: {why}")))?;
    core::Link::list_from_json(&json).map(Some).map_err(raise)
}

/// Changes the rows and metadata of a file and writes it again in its place (spec 11.1), and gives what was done:
/// `row_count`, `inserted`, `updated` and `deleted` of its first table, and with `tables` a dict of the same for
/// each table named there.
///
/// `insert` rows are added after the others (in a sorted table, at their place); `upsert` rows replace the row with
/// the same values in `key_columns`, or are added; `delete` is a filter of the rows to delete; `set` is a dict of
/// values set in the rows the filter `where` matches (`{}` for every row). Rows are dicts by the columns' names, or
/// tuples, as `write` takes them. `tables` gives other tables' changes by name, each a dict of the same.
/// `metadata` is merged into the file's. A file with a key or a password needs it, and is written again with it.
///
/// In a file shared with access keys, opened with its owner key, `grants` is a list of grants as `write` takes them
/// and `revoke` a list of access keys. A grant of a key that has one replaces it whole (`rows` and `columns` left out
/// are every one), but for `edit`, which the key keeps unless it is given (`{}` for no limit). Keys not named keep
/// their grants, an online key its unlock token; a grant that has expired is dropped. A revoked key opens nothing of
/// the new version, and a copy of the old one as before.
///
/// The new version is written beside the file and takes its place only when complete: if anything fails, the file
/// is as it was. `<file>.lock` is held meanwhile: another writer at work makes it fail.
/// Stored files, settings, saved shapes, locks and masked columns stay as they are, and a row added or
/// changed is masked, or not, by its mask's rule.
///
/// `add_files` stores files and `add_shapes` saves export shapes, each a dict as `write` takes them in `files` and
/// `shapes`: one whose path or name is there already takes its place. `remove_files` are the paths of files to remove
/// and `remove_shapes` the names of shapes. `package` is the document's settings, as `write` takes them, in place of the
/// file's: all of them.
///
/// `indexes` is a dict of the indexes a column has afterwards: `'sorted'`, `'trigram'`, a list of both, or None for none;
/// columns not named keep theirs. `columns` gives lists and objects new fields (spec 5.4), as `append` takes them.
/// `sorted_by` puts the rows in a new order, as `write` takes it, with `[]` for none: a large table is sorted through
/// temporary files, encrypted.
///
/// `add_tables` are new tables, each a dict as `write` takes them in `tables`, with its `rows`: any iterable, read as
/// the table is written, so that the rows need not all be in memory. With `sorted_by` they may come in any order.
/// `remove_tables` are the names of tables to leave out, and `rename_tables` a dict of new names by the name a table has
/// (`''` for a file's single unnamed table). `tables` names them as they are now, and the result by their names
/// afterwards. Saved shapes, links and the document's settings follow a new name, and a table they read is not removed.
/// `links` are the links between the tables, as `write` takes them, in place of the file's (`[]` for none).
///
/// `compact_indexes` is True or False to write the sorted indexes compact or not, as `write` takes it; without it they
/// stay as the file has them. `regroup=True` stores each partition's rows together, as `write`'s `regroup`: a file
/// shared with access keys, partitioned, with no sort order or one that starts with the partition column; it merges
/// the many small chunks that appends from different keys leave behind.
///
/// `progress` is called with a dict as the update goes: `stage` is `'sort'` (rows put in a new order), `'write'` (rows
/// written, after each chunk) or `'indexes'` (a table's indexes built), with `done` and `total`. The total is the rows
/// the file's tables had, or None when tables are added. An exception it raises stops the update, and so does Ctrl+C,
/// with or without `progress`: the file is left as it was.
///
/// `locks` adds locks or changes them, each a dict as `write` takes it: one with the id of a lock the file has takes its
/// place, and its old password no longer opens the new version. `online=True` in it goes on with the unlock token the lock has,
/// and `key_service=''` takes its service away. `remove_locks` are the ids of locks to remove: their files stay, unlocked.
/// Locks not named stay as they are.
///
/// `masks` masks columns of a file shared with access keys, or changes or takes away the masks they have: a dict of a mask, as
/// a column takes it in `write`, by the column's name, or None for no mask. Every key that had the column gets it masked,
/// or reads it again. Filters, `set` and `key_columns` name the column itself, and find its values in every row.
#[pyfunction]
#[pyo3(signature = (file, *, insert=None, upsert=None, key_columns=None, delete=None, set=None, r#where=None, tables=None, metadata=None, note=None, grants=None, revoke=None, key=None, password=None, codec=None, level=None, chunk_rows=None, chunk_bytes=None, add_files=None, remove_files=None, package=None, add_shapes=None, remove_shapes=None, indexes=None, columns=None, sorted_by=None, masks=None, add_tables=None, remove_tables=None, rename_tables=None, links=None, locks=None, remove_locks=None, compact_indexes=None, regroup=false, progress=None, _sizes=false))]
#[allow(clippy::too_many_arguments)]
fn update<'py>(
    py: Python<'py>,
    file: &Bound<'py, PyAny>,
    insert: Option<&Bound<'py, PyAny>>,
    upsert: Option<&Bound<'py, PyAny>>,
    key_columns: Option<&Bound<'py, PyAny>>,
    delete: Option<&Bound<'py, PyAny>>,
    set: Option<&Bound<'py, PyAny>>,
    r#where: Option<&Bound<'py, PyAny>>,
    tables: Option<&Bound<'py, PyAny>>,
    metadata: Option<&Bound<'py, PyAny>>,
    note: Option<String>,
    grants: Option<&Bound<'py, PyAny>>,
    revoke: Option<&Bound<'py, PyAny>>,
    key: Option<String>,
    password: Option<String>,
    codec: Option<&str>,
    level: Option<u8>,
    chunk_rows: Option<usize>,
    chunk_bytes: Option<usize>,
    add_files: Option<&Bound<'py, PyAny>>,
    remove_files: Option<&Bound<'py, PyAny>>,
    package: Option<&Bound<'py, PyAny>>,
    add_shapes: Option<&Bound<'py, PyAny>>,
    remove_shapes: Option<&Bound<'py, PyAny>>,
    indexes: Option<&Bound<'py, PyAny>>,
    columns: Option<&Bound<'py, PyAny>>,
    sorted_by: Option<&Bound<'py, PyAny>>,
    masks: Option<&Bound<'py, PyAny>>,
    add_tables: Option<&Bound<'py, PyAny>>,
    remove_tables: Option<&Bound<'py, PyAny>>,
    rename_tables: Option<&Bound<'py, PyAny>>,
    links: Option<&Bound<'py, PyAny>>,
    locks: Option<&Bound<'py, PyAny>>,
    remove_locks: Option<&Bound<'py, PyAny>>,
    compact_indexes: Option<bool>,
    regroup: bool,
    progress: Option<Bound<'py, PyAny>>,
    _sizes: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let path: PathBuf = file
        .extract()
        .map_err(|_| PyTypeError::new_err("update takes the path of a file (str or os.PathLike)"))?;
    let codec = match codec {
        None => None,
        Some("deflate") => Some(Codec::Deflate),
        Some("none") => Some(Codec::None),
        Some(other) => return Err(invalid(format!("'{other}' is not a codec this version writes: deflate or none"))),
    };
    let metadata = match metadata.filter(|metadata| !metadata.is_none()) {
        Some(metadata) if metadata.is_instance_of::<PyDict>() => Some(json_of(metadata, 0).map_err(|why| invalid(format!("The metadata: {why}")))?),
        Some(_) => return Err(PyTypeError::new_err("metadata is a dict of members, merged into the file's")),
        None => None,
    };
    let grants = grants.filter(|grants| !grants.is_none()).map_or_else(|| Ok(Vec::new()), grants_of)?;
    let revoke = match revoke.filter(|revoke| !revoke.is_none()) {
        None => Vec::new(),
        // A single key as text would be read as a list of its letters.
        Some(one) if one.is_instance_of::<PyString>() => return Err(PyTypeError::new_err("revoke is a list of access keys: ['jza1-...']")),
        Some(keys) => keys
            .extract::<Vec<String>>()
            .map_err(|_| PyTypeError::new_err("revoke is a list of access keys: ['jza1-...']"))?,
    };
    let (add_files, remove_files) = files_to_change(add_files, remove_files)?;
    let package = package.filter(|package| !package.is_none()).map(package_of).transpose()?;
    let add_shapes = match add_shapes.filter(|shapes| !shapes.is_none()) {
        Some(shapes) => shapes_of("add_shapes", shapes)?,
        None => Vec::new(),
    };
    let remove_shapes = match remove_shapes.filter(|names| !names.is_none()) {
        Some(names) => names_of(names, &|| PyTypeError::new_err("remove_shapes is a list of the names of saved shapes"))?,
        None => Vec::new(),
    };
    let mut added = match add_tables.filter(|tables| !tables.is_none()) {
        Some(tables) => setting_items(tables, "add_tables", "dicts, each with its name, columns and rows")?
            .iter()
            .map(|table| AddedTable::new(py, table))
            .collect::<PyResult<Vec<_>>>()?,
        None => Vec::new(),
    };
    let remove_tables = match remove_tables.filter(|names| !names.is_none()) {
        Some(names) => names_of(names, &|| PyTypeError::new_err("remove_tables is a list of the names of tables"))?,
        None => Vec::new(),
    };
    let rename_tables = match rename_tables.filter(|names| !names.is_none()) {
        Some(names) => names
            .extract::<BTreeMap<String, String>>()
            .map_err(|_| PyTypeError::new_err("rename_tables is a dict of new names by the name a table has: {'tx': 'transactions'}"))?
            .into_iter()
            .collect(),
        None => Vec::new(),
    };
    let links = links.map_or(Ok(None), links_of)?;
    let locks = locks.filter(|locks| !locks.is_none()).map_or_else(|| Ok(Vec::new()), locks_of)?;
    let remove_locks = match remove_locks.filter(|ids| !ids.is_none()) {
        Some(ids) => names_of(ids, &|| PyTypeError::new_err("remove_locks is a list of the ids of locks"))?,
        None => Vec::new(),
    };
    let opened = py.detach(|| core::Updating::open(&path, key.as_deref(), password.as_deref())).map_err(raise)?;
    let values = Values::new(py)?;
    let first = &opened.tables()[0];
    let mut changes = Vec::new();
    let top = [insert, upsert, key_columns, delete, set, r#where, indexes, columns, sorted_by, masks];
    if top.iter().any(|given| given.is_some_and(|given| !given.is_none())) {
        changes.push((first.name().to_owned(), table_changes_of(py, &values, first.columns(), top)?));
    }
    // Whether the other arguments gave the first table's changes. It is asked here: `changes` takes the tables of
    // `tables` too, in the order of their names, which means nothing.
    let first_beside = !changes.is_empty();
    let mut named = Vec::new();
    if let Some(tables) = tables.filter(|tables| !tables.is_none()) {
        let unfit = || PyTypeError::new_err("tables is a dict of each table's changes by its name: {'countries': {'insert': [...]}}");
        for (name, given) in tables.cast::<PyDict>().map_err(|_| unfit())?.iter() {
            let name = name.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
            let table = opened
                .tables()
                .iter()
                .find(|table| table.name() == name)
                .ok_or_else(|| invalid(format!("tables: the file has no table '{name}'")))?;
            if first_beside && table.name() == first.name() {
                return Err(invalid(format!(
                    "tables: give table '{name}''s changes either in tables or with the other arguments, not both"
                )));
            }
            let given = given.cast::<PyDict>().map_err(|_| unfit())?;
            let mut parts: [Option<Bound<'py, PyAny>>; 10] = Default::default();
            for (member, value) in given.iter() {
                let member = member.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
                let at = ["insert", "upsert", "key_columns", "delete", "set", "where", "indexes", "columns", "sorted_by", "masks"]
                    .iter()
                    .position(|known| *known == member)
                    .ok_or_else(|| {
                        invalid(format!(
                            "tables: '{member}' is not a change this version makes: insert, upsert, key_columns, delete, set, where, indexes, columns, sorted_by, masks"
                        ))
                    })?;
                parts[at] = Some(value);
            }
            let place = format!("tables: '{name}'");
            let parts = parts.each_ref().map(Option::as_ref);
            let given = table_changes_of(py, &values, table.columns(), parts).map_err(|error| prefixed(py, error, &place))?;
            changes.push((name.clone(), given));
            named.push(name);
        }
    }
    let after = |name: &str| {
        let renamed = rename_tables.iter().find(|(from, _): &&(String, String)| from == name);
        renamed.map_or(name, |(_, to)| to).to_owned()
    };
    let main = (!remove_tables.iter().any(|name| name == first.name())).then(|| after(first.name()));
    named.iter_mut().for_each(|name: &mut String| *name = after(name));
    let update = core::Update {
        tables: changes,
        add_tables: added.iter().map(|added| added.table.clone()).collect(),
        remove_tables,
        rename_tables,
        links,
        locks,
        remove_locks,
        metadata,
        // This version's note (spec 11.3); an empty note is left out.
        note: note.filter(|note| !note.is_empty()),
        add_files,
        remove_files,
        package,
        add_shapes,
        remove_shapes,
        grants,
        revoke,
        codec,
        level,
        chunk_rows,
        chunk_bytes,
        compact_indexes,
        regroup,
        ..core::Update::default()
    };
    let progress = progress.filter(|progress| !progress.is_none());
    if progress.as_ref().is_some_and(|progress| !progress.is_callable()) {
        return Err(PyTypeError::new_err("progress is a function that takes a dict: stage, done and total"));
    }
    let progress = progress.map(Bound::unbind);
    let stopped = Arc::new(Mutex::new(None));
    let heard = stopped.clone();
    let opened = opened.on_progress(move |at| {
        Python::attach(|py| {
            py.check_signals()?; // Ctrl+C stops the update between two chunks
            if let Some(progress) = &progress {
                let report = PyDict::new(py);
                report.set_item("stage", at.stage.name())?;
                report.set_item("done", at.done)?;
                report.set_item("total", at.total)?;
                progress.call1(py, (report,))?;
            }
            Ok(())
        })
        .map_err(|error: PyErr| {
            *heard.lock().unwrap_or_else(|held| held.into_inner()) = Some(error);
            core::Error::Validation("The update was stopped".into())
        })
    });
    // Reading the rows of a table may raise an error of the caller's own: it is given on as it is.
    let mut raised = None;
    let done = py.detach(|| {
        let rows: &mut core::RowsOf = &mut |at, add| {
            Python::attach(|py| added[at].write(py, &values, add)).map_err(|error| {
                raised = Some(error);
                core::Error::Validation("The rows of a table could not be read".into())
            })
        };
        // `jazmin.compact` asks for the file's size before and after, and the grants it dropped for expiry, read while
        // the file is held.
        match _sizes {
            true => opened
                .compact_with(&update, rows)
                .map(|done| (done.tables, Some((done.bytes_before, done.bytes_after, done.expired_grants_removed)))),
            false => opened.apply_with(&update, rows).map(|tables| (tables, None)),
        }
    });
    let mut stopped = stopped.lock().unwrap_or_else(|held| held.into_inner());
    let (done, sizes) = done.map_err(|error| stopped.take().or(raised.take()).unwrap_or_else(|| raise(error)))?;
    let counts = |updated: &core::Updated| -> PyResult<Bound<'py, PyDict>> {
        let out = PyDict::new(py);
        out.set_item("row_count", updated.row_count)?;
        out.set_item("inserted", updated.inserted)?;
        out.set_item("updated", updated.updated)?;
        out.set_item("deleted", updated.deleted)?;
        Ok(out)
    };
    let first = done.iter().find(|(name, _)| main.as_ref() == Some(name));
    let out = counts(&first.map(|(_, updated)| *updated).unwrap_or_default())?;
    if tables.is_some_and(|tables| !tables.is_none()) {
        let by_name = PyDict::new(py);
        for (name, updated) in done.iter().filter(|(name, _)| named.contains(name)) {
            by_name.set_item(name, counts(updated)?)?;
        }
        out.set_item("tables", by_name)?;
    }
    if let Some((before, after, expired_grants_removed)) = sizes {
        out.set_item("bytes_before", before)?;
        out.set_item("bytes_after", after)?;
        out.set_item("expired_grants_removed", expired_grants_removed)?;
    }
    Ok(out)
}

/// Writes a file again under another key, or a password: only the new one opens the result. `key` or `password` is
/// what opens the file now; `new_key` (`jzk1-...`, from `generate_key`) or `new_password` is what will, one of the
/// two, a password made into its key in `kdf_iterations` rounds (600,000 when not given). Nothing of the file's
/// earlier versions is left under the old key. Gives `{'bytes': <the new file's size>}`. Copies of the old version
/// stay readable with the old key. A file shared with access keys has an owner key: see `rotate_owner_key`.
#[pyfunction]
#[pyo3(signature = (file, *, key=None, password=None, new_key=None, new_password=None, kdf_iterations=None))]
fn rotate_key<'py>(
    py: Python<'py>,
    file: PathBuf,
    key: Option<String>,
    password: Option<String>,
    new_key: Option<String>,
    new_password: Option<String>,
    kdf_iterations: Option<u32>,
) -> PyResult<Bound<'py, PyDict>> {
    let rotated = py.detach(|| {
        core::rotate_key(
            &file,
            key.as_deref(),
            password.as_deref(),
            new_key.as_deref(),
            new_password.as_deref(),
            kdf_iterations,
        )
    });
    let out = PyDict::new(py);
    out.set_item("bytes", rotated.map_err(raise)?)?;
    Ok(out)
}

/// Gives a file shared with access keys a new owner key, for when the old one may be known to someone else. `key` is
/// the owner key now and `new_key` the new one (`jzk1-...`; made when not given). Every access key is replaced too,
/// since each says which owner it is of: a grant keeps its rows, columns, file groups, label, the time it expires
/// and its limit, under a new access key, and an online grant gets a new unlock token. A grant whose time has
/// passed is left out. The old owner key, access keys and unlock tokens open nothing of the new version.
///
/// Gives `{'owner_key': 'jzk1-...', 'access_keys': [...]}`: for each grant, in the file's order, a dict with
/// `previous` (the id of the key it had), `key` (the new access key), `label`, `online`, `expires` and
/// `unlock_token` (the new one of an online key, else None). Hand each person their new key, and keep the result:
/// it is the only record of the new keys.
#[pyfunction]
#[pyo3(signature = (file, key, new_key=None))]
fn rotate_owner_key<'py>(py: Python<'py>, file: PathBuf, key: String, new_key: Option<String>) -> PyResult<Bound<'py, PyDict>> {
    let rotated = py.detach(|| core::rotate_owner_key(&file, &key, new_key.as_deref())).map_err(raise)?;
    let python = Convert::new(py)?;
    let access_keys = PyList::empty(py);
    for access in &rotated.access_keys {
        let one = PyDict::new(py);
        one.set_item("previous", &access.previous)?;
        one.set_item("key", &access.key)?;
        one.set_item("label", access.label.as_deref())?;
        one.set_item("online", access.online)?;
        one.set_item("expires", moment_or_none(py, &python, access.expires)?)?;
        one.set_item("unlock_token", access.unlock_token.as_deref())?;
        access_keys.append(one)?;
    }
    let out = PyDict::new(py);
    out.set_item("owner_key", &rotated.owner_key)?;
    out.set_item("access_keys", access_keys)?;
    Ok(out)
}

/// A moment (milliseconds since 1970) as a `datetime` in UTC, or None.
fn moment_or_none<'py>(py: Python<'py>, python: &Convert, moment: Option<i64>) -> PyResult<Bound<'py, PyAny>> {
    let column = Column {
        name: "expires".into(),
        column_type: Type::DateTime,
        nullable: true,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    };
    match moment {
        Some(moment) => python.value(py, &column, Value::DateTime(moment)),
        None => Ok(py.None().into_bound(py)),
    }
}

/// What a file says of itself with no key: `{'file_id', 'version', 'encrypted', 'password_protected',
/// 'access_controlled', 'appended'}`. `file_id` is hexadecimal text: with an access key's id (`access_key_id`), it
/// is what a program sends to a key service to ask for an unlock token.
#[pyfunction]
fn inspect<'py>(py: Python<'py>, file: PathBuf) -> PyResult<Bound<'py, PyDict>> {
    let info = py.detach(|| core::inspect(&file)).map_err(raise)?;
    let out = PyDict::new(py);
    out.set_item("file_id", info.file_id)?;
    out.set_item("version", info.version)?;
    out.set_item("encrypted", info.encrypted)?;
    out.set_item("password_protected", info.password_protected)?;
    out.set_item("access_controlled", info.access_controlled)?;
    out.set_item("appended", info.appended)?;
    Ok(out)
}

/// The id of an access key (`jza1-...`), as hexadecimal text: what names the key where the key itself is not given.
#[pyfunction]
fn access_key_id(access_key: &str) -> PyResult<String> {
    core::access_key_id(access_key).map_err(raise)
}

/// The unlock tokens of a file's online keys, for a key service that stores them: a list of
/// `{'key_id', 'label', 'expires', 'token'}`, in the file's order of grants. `owner_key` is the owner key. A token
/// is the same after an update or an append, and new after `rotate_owner_key`.
#[pyfunction]
fn list_unlock_tokens<'py>(py: Python<'py>, file: PathBuf, owner_key: String) -> PyResult<Bound<'py, PyList>> {
    let tokens = py.detach(|| core::list_unlock_tokens(&file, &owner_key)).map_err(raise)?;
    let python = Convert::new(py)?;
    let out = PyList::empty(py);
    for token in &tokens {
        let one = PyDict::new(py);
        one.set_item("key_id", &token.key_id)?;
        one.set_item("label", token.label.as_deref())?;
        one.set_item("expires", moment_or_none(py, &python, token.expires)?)?;
        one.set_item("token", &token.token)?;
        out.append(one)?;
    }
    Ok(out)
}

/// What a key service calls before it hands a person their token: the unlock token (`jzu1-...`) of an online key,
/// when the file grants the key and the grant's time has not passed at `now` (a datetime with a time zone; the
/// clock when not given). `access_key` is the key or its id. A key with no grant here and an offline key raise
/// JazminValidationError, a grant whose time has passed JazminAccessExpiredError.
#[pyfunction]
#[pyo3(signature = (file, owner_key, access_key, *, now=None))]
fn issue_unlock_token(py: Python<'_>, file: PathBuf, owner_key: String, access_key: String, now: Option<Bound<'_, PyAny>>) -> PyResult<String> {
    let now = match now {
        Some(now) if !now.is_none() => Some(moment_of(&now, "now")?),
        _ => None,
    };
    py.detach(|| core::issue_unlock_token(&file, &owner_key, &access_key, now)).map_err(raise)
}

/// The access key a shared file grants, found among its grants by the key's id (or by the key itself): for example
/// to see whose grant sent a change file back. `owner_key` is the owner key.
#[pyfunction]
fn access_key_of(py: Python<'_>, file: PathBuf, owner_key: String, access_key: String) -> PyResult<String> {
    py.detach(|| core::access_key_of(&file, &owner_key, &access_key)).map_err(raise)
}

/// The unlock tokens of the online locks on a file's stored files, for a key service that stores them: a list of
/// `{'lock_id', 'kind', 'key_service', 'token'}`, by lock id; `kind` is 'online' or 'both'. `owner_key` is the owner
/// key. A password lock has none.
#[pyfunction]
fn list_file_unlock_tokens<'py>(py: Python<'py>, file: PathBuf, owner_key: String) -> PyResult<Bound<'py, PyList>> {
    let tokens = py.detach(|| core::list_file_unlock_tokens(&file, &owner_key)).map_err(raise)?;
    let out = PyList::empty(py);
    for token in &tokens {
        let one = PyDict::new(py);
        one.set_item("lock_id", &token.lock_id)?;
        one.set_item("kind", token.kind.name())?;
        one.set_item("key_service", token.key_service.as_deref())?;
        one.set_item("token", &token.token)?;
        out.append(one)?;
    }
    Ok(out)
}

/// The unlock token (`jzf1-...`) of one online lock, for `reader.unlock(lock, unlock_token=...)`: what a key service
/// hands to a person who passed its checks. `owner_key` is the owner key. It is the same after an update or an
/// append, and when the lock's password changes.
#[pyfunction]
fn issue_file_unlock_token(py: Python<'_>, file: PathBuf, owner_key: String, lock_id: String) -> PyResult<String> {
    py.detach(|| core::issue_file_unlock_token(&file, &owner_key, &lock_id)).map_err(raise)
}

/// What `grant_access` and `revoke_access` give: what was done to the file's first table, as `update` says it.
fn first_table<'py>(py: Python<'py>, done: &[(String, core::Updated)]) -> PyResult<Bound<'py, PyDict>> {
    let first = done.first().map(|(_, updated)| *updated).unwrap_or_default();
    let out = PyDict::new(py);
    out.set_item("row_count", first.row_count)?;
    out.set_item("inserted", first.inserted)?;
    out.set_item("updated", first.updated)?;
    out.set_item("deleted", first.deleted)?;
    Ok(out)
}

/// Gives an access key access to a file shared with access keys, or changes what it has, as the file's owner: the
/// file is written again, as by `update`. `rows` are the partitions the key reads (`'*'` or a list), `columns` its
/// column groups (`'*'` or a list, `'*'` in it being the columns in no group), `label` a name for it, and `edit` its
/// limit on what it may send back (a dict as a grant takes it; an empty one for no limit).
///
/// A key that has a grant keeps what is not given here: its rows, columns, label, the time it expires, that it is an
/// online key and its unlock token, its file groups and its limit. So granting a key again never widens it by
/// accident. A key with no grant, or one whose time has passed, gets every row and column group unless told
/// otherwise, with a FutureWarning when its rows or its columns are not given (`'*'` says all of them): the next
/// major version refuses that. To put a whole grant in the place of the one a key has, use
/// `update(file, grants=[...])`.
#[pyfunction]
#[pyo3(signature = (file, owner_key, access_key, *, rows=None, columns=None, label=None, edit=None))]
#[allow(clippy::too_many_arguments)]
fn grant_access<'py>(
    py: Python<'py>,
    file: PathBuf,
    owner_key: String,
    access_key: String,
    rows: Option<Bound<'py, PyAny>>,
    columns: Option<Bound<'py, PyAny>>,
    label: Option<Bound<'py, PyAny>>,
    edit: Option<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let rows_unfit = || PyTypeError::new_err("rows are '*' or a list of partitions: ['ZA', 'NA']");
    let columns_unfit = || PyTypeError::new_err("columns are '*' or a list of column groups: ['*', 'pay']");
    let given = |value: Option<Bound<'py, PyAny>>| value.filter(|value| !value.is_none());
    let change = core::GrantChange {
        rows: given(rows).map(|rows| granted_of(Some(rows), true, &rows_unfit)).transpose()?,
        columns: given(columns).map(|columns| granted_of(Some(columns), false, &columns_unfit)).transpose()?,
        label: match given(label) {
            Some(label) => Some(
                label
                    .cast::<PyString>()
                    .map_err(|_| PyTypeError::new_err("label is text"))?
                    .to_cow()?
                    .into_owned(),
            ),
            None => None,
        },
        edit: given(edit).map(|edit| edit_limit_of(&edit, "edit")).transpose()?,
    };
    // A key with no grant gets every row and column group it is not given: said aloud, as for any grant.
    if (change.rows.is_none() || change.columns.is_none()) && holds_grant(py, &file, &owner_key, &access_key) == Some(false) {
        warn_open_grant(py)?;
    }
    let done = py.detach(|| core::grant_access(&file, &owner_key, &access_key, &change)).map_err(raise)?;
    first_table(py, &done)
}

/// Takes an access key's access to a file away, as the file's owner: the file is written again with secrets of its
/// own, as by `update(file, revoke=[...])`, so the key opens nothing of the new version. Copies of the old version
/// stay readable to it.
#[pyfunction]
fn revoke_access<'py>(py: Python<'py>, file: PathBuf, owner_key: String, access_key: String) -> PyResult<Bound<'py, PyDict>> {
    let done = py.detach(|| core::revoke_access(&file, &owner_key, &access_key)).map_err(raise)?;
    first_table(py, &done)
}

fn not_content() -> PyErr {
    PyTypeError::new_err("content is bytes, a bytearray or text")
}

fn one_content(path: &str) -> PyErr {
    invalid(format!("File '{path}': give its content, or file, the path of a file on disk: one of the two"))
}

/// What `Writer.add_file` takes of a file besides its bytes.
#[allow(clippy::too_many_arguments)]
fn file_settings(
    path: &str,
    media_type: Option<String>,
    groups: Option<&Bound<'_, PyAny>>,
    actions: Option<&Bound<'_, PyAny>>,
    group_actions: Option<&Bound<'_, PyAny>>,
    page: Option<&Bound<'_, PyAny>>,
    lock: Option<String>,
) -> PyResult<StoreFile> {
    let (listed, pdf) = match actions.filter(|given| !given.is_none()) {
        Some(actions) => actions_of(actions)?,
        None => (Vec::new(), None),
    };
    Ok(StoreFile {
        path: path.to_owned(),
        media_type,
        groups: match groups.filter(|given| !given.is_none()) {
            Some(groups) => names_of(groups, &|| PyTypeError::new_err("groups is a list of group names"))?,
            None => Vec::new(),
        },
        actions: listed,
        pdf,
        // Per-group actions and a page (spec 6.8): for shared files only, which the core enforces.
        group_actions: match group_actions.filter(|given| !given.is_none()) {
            Some(given) => group_actions_of(given)?,
            None => Vec::new(),
        },
        page: match page.filter(|given| !given.is_none()) {
            Some(given) => Some(group_page_of(given)?),
            None => None,
        },
        lock,
    })
}

/// The bytes of a file an append is to store: its content, or a file on disk.
fn content_to_store(path: &str, content: Option<&Bound<'_, PyAny>>, file: Option<PathBuf>) -> PyResult<FileContent> {
    Ok(match (content.filter(|given| !given.is_none()), file) {
        (Some(content), None) => {
            if let Ok(text) = content.cast::<PyString>() {
                FileContent::Bytes(text.to_cow()?.as_bytes().to_vec())
            } else if let Ok(bytes) = content.cast::<PyBytes>() {
                FileContent::Bytes(bytes.as_bytes().to_vec())
            } else if let Ok(bytes) = content.cast::<PyByteArray>() {
                FileContent::Bytes(bytes.to_vec())
            } else {
                return Err(not_content());
            }
        }
        (None, Some(file)) => FileContent::Path(file),
        _ => return Err(one_content(path)),
    })
}

/// Gives `store` each of the files to store, dicts with a path, a content or file, and what `Writer.add_file` takes by
/// name. `option` is the argument they were given in.
fn each_file(
    files: &Bound<'_, PyAny>,
    option: &str,
    mut store: impl FnMut(
        &str,
        Option<&Bound<'_, PyAny>>,
        Option<PathBuf>,
        Option<String>,
        Option<&Bound<'_, PyAny>>,
        Option<&Bound<'_, PyAny>>,
        Option<&Bound<'_, PyAny>>,
        Option<&Bound<'_, PyAny>>,
        Option<String>,
    ) -> PyResult<()>,
) -> PyResult<()> {
    let unfit = || {
        PyTypeError::new_err(format!(
            "{option} is a list of dicts, for example [{{'path': 'index.html', 'content': '<h1>Hello</h1>'}}]"
        ))
    };
    if files.is_instance_of::<PyDict>() || files.is_instance_of::<PyString>() || files.is_instance_of::<PyBytes>() {
        return Err(unfit());
    }
    let text = |value: &Bound<'_, PyAny>, what: &str| -> PyResult<String> {
        let text = value.cast::<PyString>().map_err(|_| PyTypeError::new_err(format!("{option}: {what}")))?;
        Ok(text.to_cow()?.into_owned())
    };
    for file in files.try_iter().map_err(|_| unfit())? {
        let file = file?;
        let file = file.cast::<PyDict>().map_err(|_| unfit())?;
        let (mut path, mut content, mut on_disk, mut media_type, mut groups, mut actions, mut group_actions, mut page, mut lock) =
            (None, None, None, None, None, None, None, None, None);
        for (member, value) in file.iter() {
            let name = member.cast::<PyString>().map_err(|_| unfit())?.to_cow()?.into_owned();
            match name.as_str() {
                "path" => path = Some(text(&value, "path is text")?),
                "content" | "file" | "type" | "groups" | "actions" | "group_actions" | "page" | "lock" if value.is_none() => {}
                "content" => content = Some(value),
                "file" => {
                    let given = value.extract::<PathBuf>();
                    on_disk = Some(given.map_err(|_| PyTypeError::new_err(format!("{option}: file is the path of a file on disk (str or os.PathLike)")))?);
                }
                "type" => media_type = Some(text(&value, "type is text")?),
                "groups" => groups = Some(value),
                "actions" => actions = Some(value),
                "group_actions" => group_actions = Some(value),
                "page" => page = Some(value),
                "lock" => lock = Some(text(&value, "lock is the id of one of locks")?),
                other => {
                    return Err(invalid(format!(
                        "{option}: '{other}' is not known: path, content, file, type, groups, actions, group_actions, page, lock"
                    )))
                }
            }
        }
        let path = path.ok_or_else(|| invalid(format!("{option}: a file has a path")))?;
        store(
            &path,
            content.as_ref(),
            on_disk,
            media_type,
            groups.as_ref(),
            actions.as_ref(),
            group_actions.as_ref(),
            page.as_ref(),
            lock,
        )?;
    }
    Ok(())
}

/// The stored files that an update or an append adds, and the paths of those it removes.
fn files_to_change(add: Option<&Bound<'_, PyAny>>, remove: Option<&Bound<'_, PyAny>>) -> PyResult<(Vec<AddFile>, Vec<String>)> {
    let mut files = Vec::new();
    if let Some(given) = add.filter(|given| !given.is_none()) {
        each_file(
            given,
            "add_files",
            |path, content, on_disk, media_type, groups, actions, group_actions, page, lock| {
                files.push(AddFile {
                    file: file_settings(path, media_type, groups, actions, group_actions, page, lock)?,
                    content: content_to_store(path, content, on_disk)?,
                });
                Ok(())
            },
        )?;
    }
    let remove = match remove.filter(|given| !given.is_none()) {
        Some(given) => names_of(given, &|| PyTypeError::new_err("remove_files is a list of the paths of stored files"))?,
        None => Vec::new(),
    };
    Ok((files, remove))
}

/// Appends to a table of a file without writing the file again (spec 11.2), and gives what was done: `row_count`,
/// `inserted`, `updated`, `deleted`, `append_count`, `deleted_row_count` and `expired_grants_removed`.
///
/// `insert` rows, then `upsert` rows, are added after the table's rows; an upserted row deletes the rows with the
/// same values in `key_columns` (of several with one key, the last is kept). `delete` is a filter of the rows to
/// delete. In a sorted table the rows are put in its order and must sort at or after its last row. `table` names
/// the table (the first when not given). `metadata` is merged into the file's. A file with a key or a password
/// needs it; the new rows are encrypted with the file's own keys.
///
/// `<file>.lock` is held while it works: another writer at work makes it fail. If anything fails, the file is as
/// it was. A file shared with access keys takes appends from its owner key only. Rows of a new partition open
/// for the keys that are granted it, grants that have expired are left out, and the masks' own rules mask the new rows.
/// `columns` gives lists and objects new fields (spec 5.4): the whole definition of each, as `write` takes it, with
/// the new fields at the end of its objects; they must allow null, which the rows written before have in them.
///
/// `add_files` stores files, each a dict as `write` takes them in `files`; one whose path is stored already takes its
/// place, and bytes the file has already are not stored again. `remove_files` are the paths of stored files to remove:
/// their bytes stay in the file until it is written again whole (`update`).
///
/// `grants`, in a file shared with access keys, grants keys access or more of it, each a dict as `write` takes them in
/// `access`, in place of the key's old grant; a key keeps its limit unless `edit` gives one, and an online key its
/// unlock token. A grant that opens less than before, or with another token, is refused: the file keeps its secrets, so
/// narrowing a grant, or revoking a key or a token, takes `update`.
///
/// `now` sets the version's `modified` time (a `datetime` with a time zone), the moment grants are measured against
/// for expiry, and makes the bytes reproducible; the current time when not given.
///
/// `progress` is called with a dict as the append writes, as `update`'s is: `stage` is `'write'` (rows written) or
/// `'indexes'` (a table's indexes built), `done` how many so far, `total` the rows expected or None (an append does
/// not know how many rows are to come). An error it raises stops the append, is raised in its place, and the file is
/// left as it was. Ctrl+C stops it too.
#[pyfunction]
#[pyo3(signature = (file, *, insert=None, upsert=None, key_columns=None, delete=None, table=None, metadata=None, note=None, key=None, password=None, codec=None, level=None, chunk_rows=None, chunk_bytes=None, columns=None, add_files=None, remove_files=None, grants=None, now=None, progress=None))]
#[allow(clippy::too_many_arguments)]
fn append<'py>(
    py: Python<'py>,
    file: &Bound<'py, PyAny>,
    insert: Option<&Bound<'py, PyAny>>,
    upsert: Option<&Bound<'py, PyAny>>,
    key_columns: Option<&Bound<'py, PyAny>>,
    delete: Option<&Bound<'py, PyAny>>,
    table: Option<String>,
    metadata: Option<&Bound<'py, PyAny>>,
    note: Option<String>,
    key: Option<String>,
    password: Option<String>,
    codec: Option<&str>,
    level: Option<u8>,
    chunk_rows: Option<usize>,
    chunk_bytes: Option<usize>,
    columns: Option<&Bound<'py, PyAny>>,
    add_files: Option<&Bound<'py, PyAny>>,
    remove_files: Option<&Bound<'py, PyAny>>,
    grants: Option<&Bound<'py, PyAny>>,
    now: Option<&Bound<'py, PyAny>>,
    progress: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let path: PathBuf = file
        .extract()
        .map_err(|_| PyTypeError::new_err("append takes the path of a file (str or os.PathLike)"))?;
    let now = match now.filter(|now| !now.is_none()) {
        Some(now) => Some(moment_of(now, "now")?),
        None => None,
    };
    let codec = match codec {
        None => None,
        Some("deflate") => Some(Codec::Deflate),
        Some("none") => Some(Codec::None),
        Some(other) => return Err(invalid(format!("'{other}' is not a codec this version writes: deflate or none"))),
    };
    let metadata = match metadata.filter(|metadata| !metadata.is_none()) {
        Some(metadata) if metadata.is_instance_of::<PyDict>() => Some(json_of(metadata, 0).map_err(|why| invalid(format!("The metadata: {why}")))?),
        Some(_) => return Err(PyTypeError::new_err("metadata is a dict of members, merged into the file's")),
        None => None,
    };
    let columns = match columns.filter(|columns| !columns.is_none()) {
        Some(columns) => columns_of(columns)?,
        None => Default::default(),
    };
    if let Some(mask) = columns.1.first() {
        return Err(invalid(format!("Column '{}': an append gives no column a mask", mask.column)));
    }
    let columns = columns.0;
    let (add_files, remove_files) = files_to_change(add_files, remove_files)?;
    let grants = grants.filter(|grants| !grants.is_none()).map_or_else(|| Ok(Vec::new()), grants_of)?;
    // The lock is taken and the file opened once; the rows are turned into values with its columns in between.
    let opened = py.detach(|| core::Appending::open(&path, key.as_deref(), password.as_deref())).map_err(raise)?;
    let values = Values::new(py)?;
    let changes = {
        let chosen = opened.reader().table(table.as_deref()).map_err(raise)?;
        // The rows have the fields the append gives the columns.
        let grown = core::grown_columns(chosen.columns(), &columns).map_err(raise)?;
        changes_of(py, &values, &grown, insert, upsert, key_columns, delete, None, None)?
    };
    let given = core::Append {
        table,
        insert: changes.insert,
        upsert: changes.upsert,
        key_columns: changes.key_columns,
        delete: changes.delete,
        columns,
        add_files,
        remove_files,
        grants,
        metadata,
        // This version's note (spec 11.3); an empty note is left out.
        note: note.filter(|note| !note.is_empty()),
        codec,
        level,
        chunk_rows,
        chunk_bytes,
        now,
        ..core::Append::default()
    };
    // `progress` follows the append as it does an update; Ctrl+C between two chunks stops it, leaving the file as it was.
    let progress = progress.filter(|progress| !progress.is_none());
    if progress.as_ref().is_some_and(|progress| !progress.is_callable()) {
        return Err(PyTypeError::new_err("progress is a function that takes a dict: stage, done and total"));
    }
    let progress = progress.map(|progress| progress.clone().unbind());
    let stopped = Arc::new(Mutex::new(None));
    let heard = stopped.clone();
    let opened = opened.on_progress(move |at| {
        Python::attach(|py| {
            py.check_signals()?; // Ctrl+C stops the append between two chunks
            if let Some(progress) = &progress {
                let report = PyDict::new(py);
                report.set_item("stage", at.stage.name())?;
                report.set_item("done", at.done)?;
                report.set_item("total", at.total)?;
                progress.call1(py, (report,))?;
            }
            Ok(())
        })
        .map_err(|error: PyErr| {
            *heard.lock().unwrap_or_else(|held| held.into_inner()) = Some(error);
            core::Error::Validation("The append was stopped".into())
        })
    });
    let done = py.detach(|| opened.apply(&given));
    let mut stopped = stopped.lock().unwrap_or_else(|held| held.into_inner());
    let done = done.map_err(|error| stopped.take().unwrap_or_else(|| raise(error)))?;
    let out = PyDict::new(py);
    out.set_item("row_count", done.row_count)?;
    out.set_item("inserted", done.inserted)?;
    out.set_item("updated", done.updated)?;
    out.set_item("deleted", done.deleted)?;
    out.set_item("append_count", done.append_count)?;
    out.set_item("deleted_row_count", done.deleted_row_count)?;
    out.set_item("expired_grants_removed", done.expired_grants_removed)?;
    Ok(out)
}

/// A pending call in a transaction: one of insert, upsert or delete. The rows (a list) are held as given until
/// `commit` turns them into values with the file's columns (not known until the file is opened); the delete filter
/// is checked and converted when the call is made, as it needs no column.
enum PendingCall {
    Insert(Py<PyAny>),
    Upsert(Py<PyAny>),
    Delete(Json),
}

/// Refuses a row argument that is a single row, not a list of them (a dict, text or bytes), as the reference
/// libraries do; the rows themselves are checked against the file's columns at commit.
fn rows_arg(rows: &Bound<'_, PyAny>, what: &str) -> PyResult<()> {
    if rows.is_instance_of::<PyDict>() || rows.is_instance_of::<PyString>() || rows.is_instance_of::<PyBytes>() {
        return Err(PyTypeError::new_err(format!(
            "{what} is a list of rows: dicts by the columns' names, or tuples"
        )));
    }
    Ok(())
}

/// Where a transaction is in its life: open and taking calls, or ended (committed, failed or rolled back) and
/// refusing more.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TxState {
    Open,
    Committed,
    Failed,
    RolledBack,
}

impl TxState {
    /// The message a further call gets once the transaction has ended; `None` while it is open.
    fn ended(self) -> Option<&'static str> {
        match self {
            TxState::Open => None,
            TxState::Committed => Some("This transaction is already committed: begin a new one"),
            TxState::Failed => Some("This transaction failed to commit and has ended: begin a new one"),
            TxState::RolledBack => Some("This transaction is already rolled back: begin a new one"),
        }
    }
}

/// A transaction's delete filter: a dict, as the format's filter (spec 9).
fn delete_filter(filter: &Bound<'_, PyAny>) -> PyResult<Json> {
    if !filter.is_instance_of::<PyDict>() {
        return Err(PyTypeError::new_err("delete is a filter: a dict, for example {'id': 1}"));
    }
    filter_json(filter, 0)
}

/// Several calls written by `commit` as one append (spec 11.2): all of them or none, with one pair of flushes to
/// disk. The calls are collected in memory and written in call order; each call's delete and upsert see the file as
/// the earlier calls leave it, so the file ends as running the calls one at a time — each its own `append` — would.
/// A call that would see a row an earlier call adds (a delete matching it, an upsert with its key, or rows sorting
/// before it) is refused at commit, naming the two calls; nothing is written. No lock or file handle is held until
/// commit. A committed, failed or rolled-back transaction refuses further calls: begin a new one. It is a context
/// manager: a transaction still open when a `with` block ends is rolled back (commit is explicit). A committed batch
/// is byte-for-byte the file one `append` with the merged rows writes — transactions are an API layer, not a new
/// kind of file.
#[pyclass(module = "jazmin")]
struct Transaction {
    path: PathBuf,
    /// The per-append options (key, key_columns, table, metadata, codec, files, grants, now, ...), converted when
    /// the transaction begins; its `insert`, `upsert` and `delete` stay empty — the rows come from `calls`.
    options: core::Append,
    calls: Vec<PendingCall>,
    state: TxState,
}

#[pymethods]
impl Transaction {
    /// Adds a call that inserts rows (a list of dicts by the columns' names, or tuples), after the rows the earlier
    /// calls add. The rows are checked against the file's columns at `commit`.
    fn insert(&mut self, rows: &Bound<'_, PyAny>) -> PyResult<()> {
        self.taking()?;
        rows_arg(rows, "insert")?;
        self.calls.push(PendingCall::Insert(rows.clone().unbind()));
        Ok(())
    }

    /// Adds a call that upserts rows by the transaction's `key_columns` (which must be given to `begin_append`):
    /// rows that replace the rows with the same key, or are added when there are none.
    fn upsert(&mut self, rows: &Bound<'_, PyAny>) -> PyResult<()> {
        self.taking()?;
        if self.options.key_columns.is_empty() {
            return Err(invalid("upsert needs key_columns, for example begin_append(path, key_columns=['id'])"));
        }
        rows_arg(rows, "upsert")?;
        self.calls.push(PendingCall::Upsert(rows.clone().unbind()));
        Ok(())
    }

    /// Adds a call that deletes the rows a filter (a dict) matches (spec 9).
    fn delete(&mut self, filter: &Bound<'_, PyAny>) -> PyResult<()> {
        self.taking()?;
        self.calls.push(PendingCall::Delete(delete_filter(filter)?));
        Ok(())
    }

    /// Writes the collected calls as one append and returns its result, as `append` does (`row_count`, `inserted`,
    /// `updated`, `deleted`, `append_count`, `deleted_row_count` and `expired_grants_removed`). If it fails — a bad
    /// value, a clash, or the file locked by another writer — the file is left byte-for-byte as it was; either way
    /// the transaction ends and refuses further calls.
    fn commit<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        // One append of the whole batch, all of it or none; a clash aborts it and writes nothing (ClashMode::Throw).
        let (out, _) = self.commit_calls(py, core::ClashMode::Throw)?;
        Ok(out)
    }

    /// Internal, for `open_writer`'s group writer: writes the collected calls as one append in split mode and
    /// returns `(result, taken)` — the result (as `append` gives it) and how many of the calls were written before
    /// a clash. A clash does not fail the batch: the calls before it are written and `taken` is fewer than the
    /// calls given, so the group writer can write the rest in a new append. A bad value still raises (nothing is
    /// written), as with `commit`. Not part of the public API.
    fn _commit_split<'py>(&mut self, py: Python<'py>) -> PyResult<(Bound<'py, PyDict>, usize)> {
        self.commit_calls(py, core::ClashMode::Split)
    }

    /// Discards the collected calls: nothing was written. The transaction ends.
    fn rollback(&mut self) -> PyResult<()> {
        self.taking()?;
        self.state = TxState::RolledBack;
        self.calls.clear();
        Ok(())
    }

    fn __enter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The end of a `with` block: a transaction still open is rolled back (commit is explicit), whether the block
    /// ended cleanly or raised. A committed or rolled-back one is left as it is.
    #[pyo3(signature = (_exc_type, _exc, _traceback))]
    fn __exit__(&mut self, _exc_type: &Bound<'_, PyAny>, _exc: &Bound<'_, PyAny>, _traceback: &Bound<'_, PyAny>) -> PyResult<bool> {
        if self.state == TxState::Open {
            self.rollback()?;
        }
        Ok(false)
    }

    fn __repr__(&self) -> String {
        let state = match self.state {
            TxState::Open => "open",
            TxState::Committed => "committed",
            TxState::Failed => "failed",
            TxState::RolledBack => "rolled back",
        };
        format!("<jazmin.Transaction {:?}, {} calls, {state}>", self.path, self.calls.len())
    }
}

impl Transaction {
    /// Writes the collected calls as one append and returns its result (as `append` does) and how many calls were
    /// written (all of them unless `ClashMode::Split` stopped at a clash). The lock is taken and the file opened
    /// once; the rows are turned into values with its columns in between. The transaction ends either way: it is set
    /// to `Failed` before the write (a commit that fails refuses further calls, as the core and the reference
    /// libraries do) and to `Committed` once it is done.
    fn commit_calls<'py>(&mut self, py: Python<'py>, mode: core::ClashMode) -> PyResult<(Bound<'py, PyDict>, usize)> {
        self.taking()?;
        self.state = TxState::Failed;
        let pending = std::mem::take(&mut self.calls);
        let opened = py
            .detach(|| core::Appending::open(&self.path, self.options.key.as_deref(), self.options.password.as_deref()))
            .map_err(raise)?;
        let values = Values::new(py)?;
        let grown = {
            let chosen = opened.reader().table(self.options.table.as_deref()).map_err(raise)?;
            // The rows have the fields the append gives the columns.
            core::grown_columns(chosen.columns(), &self.options.columns).map_err(raise)?
        };
        let names: Vec<Py<PyString>> = grown.iter().map(|column| PyString::new(py, &column.name).unbind()).collect();
        let mut calls = Vec::with_capacity(pending.len());
        for call in &pending {
            calls.push(match call {
                PendingCall::Insert(rows) => core::AppendCall {
                    insert: values.rows(py, &grown, &names, rows.bind(py), "insert")?,
                    ..core::AppendCall::default()
                },
                PendingCall::Upsert(rows) => core::AppendCall {
                    upsert: values.rows(py, &grown, &names, rows.bind(py), "upsert")?,
                    ..core::AppendCall::default()
                },
                PendingCall::Delete(filter) => core::AppendCall {
                    delete: Some(filter.clone()),
                    ..core::AppendCall::default()
                },
            });
        }
        let given = std::mem::take(&mut self.options);
        let (done, taken) = py.detach(|| opened.apply_calls(&given, &calls, mode)).map_err(raise)?;
        self.state = TxState::Committed;
        let out = PyDict::new(py);
        out.set_item("row_count", done.row_count)?;
        out.set_item("inserted", done.inserted)?;
        out.set_item("updated", done.updated)?;
        out.set_item("deleted", done.deleted)?;
        out.set_item("append_count", done.append_count)?;
        out.set_item("deleted_row_count", done.deleted_row_count)?;
        out.set_item("expired_grants_removed", done.expired_grants_removed)?;
        Ok((out, taken))
    }

    /// `Ok` while the transaction takes calls; otherwise the error a further call gets.
    fn taking(&self) -> PyResult<()> {
        match self.state.ended() {
            None => Ok(()),
            Some(why) => Err(invalid(why)),
        }
    }
}

/// Starts a transaction on the file at `file`: `insert(rows)`, `upsert(rows)` and `delete(filter)` collect calls in
/// memory, `commit()` writes them as one append (returning its result, as `append` does) and `rollback()` discards
/// them. Nothing is locked or opened until commit. It is a context manager: a transaction still open when a `with`
/// block ends is rolled back — commit is explicit.
///
/// The options are `append`'s that apply to the whole append — `key_columns`, `table`, `metadata`, `key`,
/// `password`, `codec`, `level`, `chunk_rows`, `chunk_bytes`, `columns`, `add_files`, `remove_files`, `grants` and
/// `now` — without `insert`, `upsert` and `delete`: those are given through the transaction's calls, and are refused
/// here. A committed batch is byte-for-byte the file one `append` with the merged rows writes.
#[pyfunction]
#[pyo3(signature = (file, *, key_columns=None, table=None, metadata=None, key=None, password=None, codec=None, level=None, chunk_rows=None, chunk_bytes=None, columns=None, add_files=None, remove_files=None, grants=None, now=None, insert=None, upsert=None, delete=None))]
#[allow(clippy::too_many_arguments)]
fn begin_append(
    file: &Bound<'_, PyAny>,
    key_columns: Option<&Bound<'_, PyAny>>,
    table: Option<String>,
    metadata: Option<&Bound<'_, PyAny>>,
    key: Option<String>,
    password: Option<String>,
    codec: Option<&str>,
    level: Option<u8>,
    chunk_rows: Option<usize>,
    chunk_bytes: Option<usize>,
    columns: Option<&Bound<'_, PyAny>>,
    add_files: Option<&Bound<'_, PyAny>>,
    remove_files: Option<&Bound<'_, PyAny>>,
    grants: Option<&Bound<'_, PyAny>>,
    now: Option<&Bound<'_, PyAny>>,
    insert: Option<&Bound<'_, PyAny>>,
    upsert: Option<&Bound<'_, PyAny>>,
    delete: Option<&Bound<'_, PyAny>>,
) -> PyResult<Transaction> {
    // The rows to change are given through the transaction's calls, not as options.
    for (name, given) in [("insert", insert), ("upsert", upsert), ("delete", delete)] {
        if given.is_some_and(|given| !given.is_none()) {
            return Err(invalid(format!(
                "begin_append: give rows to change through the transaction's {name}(), not as the '{name}' option"
            )));
        }
    }
    let path: PathBuf = file
        .extract()
        .map_err(|_| PyTypeError::new_err("begin_append takes the path of a file (str or os.PathLike)"))?;
    let codec = match codec {
        None => None,
        Some("deflate") => Some(Codec::Deflate),
        Some("none") => Some(Codec::None),
        Some(other) => return Err(invalid(format!("'{other}' is not a codec this version writes: deflate or none"))),
    };
    let metadata = match metadata.filter(|metadata| !metadata.is_none()) {
        Some(metadata) if metadata.is_instance_of::<PyDict>() => Some(json_of(metadata, 0).map_err(|why| invalid(format!("The metadata: {why}")))?),
        Some(_) => return Err(PyTypeError::new_err("metadata is a dict of members, merged into the file's")),
        None => None,
    };
    let columns = match columns.filter(|columns| !columns.is_none()) {
        Some(columns) => columns_of(columns)?,
        None => Default::default(),
    };
    if let Some(mask) = columns.1.first() {
        return Err(invalid(format!("Column '{}': an append gives no column a mask", mask.column)));
    }
    let columns = columns.0;
    let (add_files, remove_files) = files_to_change(add_files, remove_files)?;
    let grants = grants.filter(|grants| !grants.is_none()).map_or_else(|| Ok(Vec::new()), grants_of)?;
    let key_columns = match key_columns.filter(|key_columns| !key_columns.is_none()) {
        Some(key_columns) => names_of(key_columns, &|| PyTypeError::new_err("key_columns is a list of column names"))?,
        None => Vec::new(),
    };
    let now = match now.filter(|now| !now.is_none()) {
        Some(now) => Some(moment_of(now, "now")?),
        None => None,
    };
    let options = core::Append {
        table,
        key_columns,
        columns,
        add_files,
        remove_files,
        grants,
        metadata,
        // A note on a transaction's append (spec 11.3) is a follow-up across JS, .NET and Python together (H-124).
        note: None,
        key,
        password,
        codec,
        level,
        chunk_rows,
        chunk_bytes,
        now,
        ..core::Append::default()
    };
    Ok(Transaction {
        path,
        options,
        calls: Vec::new(),
        state: TxState::Open,
    })
}

/// The columns of the table a document's changes are to (its package's `edit`), when it has one.
fn edit_columns(reader: &core::Reader) -> PyResult<Vec<Column>> {
    let package = reader.package().map_err(raise)?;
    let Some(edit) = package.as_ref().and_then(|package| package.get("edit")) else {
        return Ok(Vec::new());
    };
    let table = edit.get("table").and_then(Json::as_str);
    Ok(reader.table(table).map_err(raise)?.columns().to_vec())
}

/// Changes from Python, `{"update": [...], "add": [...], "delete": [...]}`, each a list of dicts by the columns'
/// names, as values of the table's columns. A name the table has not is given as null, for the core to refuse.
fn changes_from(py: Python<'_>, columns: &[Column], given: &Bound<'_, PyAny>) -> PyResult<core::Changes> {
    let shape = || PyTypeError::new_err("Changes are {'update': [...], 'add': [...], 'delete': [...]}: lists of rows, each a dict by the columns' names");
    let given = given.cast::<PyDict>().map_err(|_| shape())?;
    let values = Values::new(py)?;
    let mut changes = core::Changes::default();
    for (op, list) in given.iter() {
        let op: String = op.extract().map_err(|_| shape())?;
        let into = match op.as_str() {
            "update" => &mut changes.update,
            "add" => &mut changes.add,
            "delete" => &mut changes.delete,
            _ => return Err(invalid(format!("Changes are 'update', 'add' and 'delete', not '{op}'"))),
        };
        if list.is_none() {
            continue;
        }
        if list.is_instance_of::<PyDict>() || list.is_instance_of::<PyString>() {
            return Err(shape());
        }
        for row in list.try_iter().map_err(|_| shape())? {
            let row = row?;
            let row = row.cast::<PyDict>().map_err(|_| shape())?;
            let mut named = Vec::with_capacity(row.len());
            for (name, value) in row.iter() {
                let name: String = name.extract().map_err(|_| PyTypeError::new_err("Changes: a row's columns are named by str"))?;
                let value = match columns.iter().find(|column| column.name == name) {
                    Some(column) => values
                        .value(py, column, &value, &Place::Column(&column.name))
                        .map_err(|error| prefixed(py, error, &format!("Changes: a row to {op}")))?,
                    None => Value::Null,
                };
                named.push((name, value));
            }
            into.push(named);
        }
    }
    Ok(changes)
}

/// A change file (its bytes) for changes to `source`, an open file whose document lets its rows change (the
/// package's `edit`), as its viewer makes one (spec 7.9). `changes` is `{"update": [...], "add": [...],
/// "delete": [...]}`: rows to update give the key and the columns that change, rows to add the key and the columns
/// they set, rows to delete the key alone. They are checked as far as the sender can, and the values the sender
/// saw are taken from `source`. A file with a key or a password gives it, and the change file is sealed with it.
/// In a file shared with access keys, `source` is opened with the sender's access key: the change file is sealed with
/// its submission key, and holds only what its limit allows.
#[pyfunction]
#[pyo3(signature = (source, changes, *, key=None, password=None))]
fn write_changes<'py>(
    py: Python<'py>,
    source: PyRef<'py, Reader>,
    changes: &Bound<'py, PyAny>,
    key: Option<String>,
    password: Option<String>,
) -> PyResult<Bound<'py, PyBytes>> {
    let file = source.shared.file()?;
    let columns = edit_columns(&file.reader)?;
    let changes = changes_from(py, &columns, changes)?;
    let made = py
        .detach(|| core::write_changes(&file.reader, &changes, key.as_deref(), password.as_deref()))
        .map_err(raise)?;
    Ok(PyBytes::new(py, &made))
}

/// A key, by its columns' names, as a dict.
fn key_dict<'py>(py: Python<'py>, convert: &Convert, plain: &Column, key: Vec<(String, Value)>) -> PyResult<Bound<'py, PyDict>> {
    let out = PyDict::new(py);
    for (name, value) in key {
        out.set_item(name, convert.value(py, plain, value)?)?;
    }
    Ok(out)
}

/// Applies a change file (its bytes) to the file at `file`, as its document lets its rows change now (spec 7.9),
/// and gives what was done: `sender` (None: the file is not shared), `file_changed` (the change file was made on
/// another file: informative), `updated`, `added`, `deleted`, `conflicts` and `refused`.
///
/// Changes to rows that changed since the sender's copy, added keys that are there and rows that are gone are held,
/// as `conflicts` (`{"op", "key", "kind": "changed" | "exists" | "missing"}`, and for `changed` the `columns`,
/// each `{"name", "before", "wanted", "now"}`); `overwrite` applies them too. Changes the document does not allow
/// are `refused` (`{"op", "key", "reason"}`). `dry_run` writes nothing. The changed rows are appended (spec 11.2).
/// The file's key or password opens the change file too.
///
/// A file shared with access keys takes its change files with its owner key (spec 7.8, 7.9): the sender is the grant
/// whose submission key opens the change file (`key_id`, its access key id in hexadecimal, names it when the
/// service that received the file knows it), and its changes are refused outside its partitions, its column groups
/// and its limit. A grant that expires takes a change file written and received (`received_at`, a `datetime` with
/// a time zone: now when not given) at or before it expires. In a sorted table, changes to rows that do not
/// sort at its end write the file again.
#[pyfunction]
#[pyo3(signature = (file, change, *, key=None, password=None, overwrite=false, dry_run=false, key_id=None, received_at=None))]
#[allow(clippy::too_many_arguments)]
fn apply_changes<'py>(
    py: Python<'py>,
    file: &Bound<'py, PyAny>,
    change: &Bound<'py, PyAny>,
    key: Option<String>,
    password: Option<String>,
    overwrite: bool,
    dry_run: bool,
    key_id: Option<String>,
    received_at: Option<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let path: PathBuf = file
        .extract()
        .map_err(|_| PyTypeError::new_err("apply_changes takes the path of a file (str or os.PathLike)"))?;
    let received_at = received_at.map(|moment| moment_of(&moment, "received_at")).transpose()?;
    let change: Vec<u8> = if let Ok(bytes) = change.cast::<PyBytes>() {
        bytes.as_bytes().to_vec()
    } else if let Ok(bytes) = change.cast::<PyByteArray>() {
        bytes.to_vec()
    } else {
        return Err(PyTypeError::new_err("apply_changes takes the change file's bytes (bytes or bytearray)"));
    };
    let options = core::ApplyOptions {
        key: key.clone(),
        password: password.clone(),
        overwrite,
        dry_run,
        key_id,
        received_at,
    };
    let done = py.detach(|| core::apply_changes(&path, &change, &options)).map_err(raise)?;
    // Values of columns that hold lists or objects need their columns to be read: the file's, when a conflict has one.
    let nested = done.conflicts.iter().flat_map(|conflict| &conflict.columns).any(|column| {
        [Some(&column.before), column.wanted.as_ref(), Some(&column.now)]
            .into_iter()
            .flatten()
            .any(|value| matches!(value, Value::List(_) | Value::Object(_)))
    });
    let columns = if nested {
        let open = OpenOptions {
            key: key.clone(),
            password: password.clone(),
            ..OpenOptions::default()
        };
        let reader = py.detach(|| core::Reader::open_path_with(&path, &open)).map_err(raise)?;
        edit_columns(&reader)?
    } else {
        Vec::new()
    };
    let plain = Column {
        name: String::new(),
        column_type: Type::String,
        nullable: true,
        description: None,
        attributes: None,
        item: None,
        fields: Vec::new(),
    };
    let convert = Convert::new(py)?;
    let out = PyDict::new(py);
    out.set_item("sender", done.sender)?;
    out.set_item("file_changed", done.file_changed)?;
    out.set_item("updated", done.updated)?;
    out.set_item("added", done.added)?;
    out.set_item("deleted", done.deleted)?;
    let conflicts = PyList::empty(py);
    for conflict in done.conflicts {
        let item = PyDict::new(py);
        item.set_item("op", &conflict.op)?;
        item.set_item("key", key_dict(py, &convert, &plain, conflict.key)?)?;
        item.set_item(
            "kind",
            match conflict.kind {
                core::ConflictKind::Changed => "changed",
                core::ConflictKind::Exists => "exists",
                core::ConflictKind::Missing => "missing",
            },
        )?;
        if conflict.kind == core::ConflictKind::Changed {
            let changed = PyList::empty(py);
            for column in conflict.columns {
                let of = columns.iter().find(|known| known.name == column.name).unwrap_or(&plain);
                let entry = PyDict::new(py);
                entry.set_item("name", &column.name)?;
                entry.set_item("before", convert.value(py, of, column.before)?)?;
                match column.wanted {
                    Some(wanted) => entry.set_item("wanted", convert.value(py, of, wanted)?)?,
                    None => entry.set_item("wanted", py.None())?,
                }
                entry.set_item("now", convert.value(py, of, column.now)?)?;
                changed.append(entry)?;
            }
            item.set_item("columns", changed)?;
        }
        conflicts.append(item)?;
    }
    out.set_item("conflicts", conflicts)?;
    let refused = PyList::empty(py);
    for refusal in done.refused {
        let item = PyDict::new(py);
        item.set_item("op", &refusal.op)?;
        item.set_item("key", key_dict(py, &convert, &plain, refusal.key)?)?;
        item.set_item("reason", &refusal.reason)?;
        refused.append(item)?;
    }
    out.set_item("refused", refused)?;
    Ok(out)
}

/// Writes a file from an iterable of rows, and gives their number. The arguments are those of `Writer`. With
/// `tables`, `rows` is a dict of each table's rows by its name: a table left out is written with no rows. If a
/// row is refused, or the rows fail, no file is left.
///
/// `rows` may be a whole table: a pandas `DataFrame`, a pyarrow `Table`, or another that gives Arrow data (see
/// `Writer.write_rows`). `columns` may then be left out, and are the table's own.
#[pyfunction]
#[pyo3(signature = (file, columns=None, rows=None, *, metadata=None, note=None, chunk_rows=4096, chunk_bytes=1_048_576, codec="deflate", level=6, indexes=None, sorted_by=None, tables=None, key=None, password=None, kdf_iterations=600_000, access=None, files=None, package=None, shapes=None, locks=None, links=None, regroup=false, compact_indexes=false, progress=None))]
#[allow(clippy::too_many_arguments)]
fn write(
    py: Python<'_>,
    file: &Bound<'_, PyAny>,
    columns: Option<&Bound<'_, PyAny>>,
    rows: Option<&Bound<'_, PyAny>>,
    metadata: Option<&Bound<'_, PyAny>>,
    note: Option<String>,
    chunk_rows: usize,
    chunk_bytes: usize,
    codec: &str,
    level: u8,
    indexes: Option<&Bound<'_, PyAny>>,
    sorted_by: Option<&Bound<'_, PyAny>>,
    tables: Option<&Bound<'_, PyAny>>,
    key: Option<String>,
    password: Option<String>,
    kdf_iterations: u32,
    access: Option<&Bound<'_, PyAny>>,
    files: Option<&Bound<'_, PyAny>>,
    package: Option<&Bound<'_, PyAny>>,
    shapes: Option<&Bound<'_, PyAny>>,
    locks: Option<&Bound<'_, PyAny>>,
    links: Option<&Bound<'_, PyAny>>,
    regroup: bool,
    compact_indexes: bool,
    progress: Option<&Bound<'_, PyAny>>,
) -> PyResult<u64> {
    let rows = rows.filter(|rows| !rows.is_none());
    let by_table = match (tables.filter(|tables| !tables.is_none()), rows) {
        (Some(_), rows) => Some(
            rows.and_then(|rows| rows.cast::<PyDict>().ok())
                .ok_or_else(|| PyTypeError::new_err("With tables, rows is a dict of rows by table name: {'people': [...], 'countries': [...]}"))?,
        ),
        (None, None) if columns.is_some_and(|given| is_table(given).unwrap_or(false)) => {
            return Err(PyTypeError::new_err("Give a table as the rows: jazmin.write(file, rows=table)"));
        }
        (None, None) => return Err(PyTypeError::new_err("write takes the rows to write: an iterable of dicts or tuples")),
        (None, Some(_)) => None,
    };
    // A table written with no columns given: they are its own.
    let columns = columns.filter(|columns| !columns.is_none());
    let source = match rows {
        Some(rows) if by_table.is_none() && columns.is_none() && is_table(rows)? => Some(Source::open(py, rows, None)?),
        _ => None,
    };
    let own = match &source {
        Some(source) => {
            let own = PyList::empty(py);
            for column in source.columns()? {
                own.append(column_dict(py, &column)?)?;
            }
            Some(own.into_any())
        }
        None => None,
    };
    let columns = columns.or(own.as_ref());
    let writer = Writer::new(
        py,
        file,
        columns,
        metadata,
        note,
        chunk_rows,
        chunk_bytes,
        codec,
        level,
        indexes,
        sorted_by,
        tables,
        key,
        password,
        kdf_iterations,
        access,
        package,
        shapes,
        locks,
        links,
        regroup,
        compact_indexes,
        progress,
    )?;
    let all = || -> PyResult<u64> {
        let mut written = 0;
        if let Some(files) = files.filter(|files| !files.is_none()) {
            each_file(
                files,
                "files",
                |path, content, on_disk, media_type, groups, actions, group_actions, page, lock| {
                    writer.add_file(path, content, on_disk, media_type, groups, actions, group_actions, page, lock)
                },
            )?;
        }
        match (by_table, rows) {
            (Some(by_table), _) => {
                for name in by_table.keys() {
                    let known = match name.cast::<PyString>() {
                        Ok(name) => writer.tables.iter().any(|(table, _)| *table.name == *name.to_cow().unwrap_or_default()),
                        Err(_) => false,
                    };
                    if !known {
                        return Err(invalid(format!("rows: no table {} in tables", name.repr()?)));
                    }
                }
                // In the order the tables were declared, each after the one before it is done.
                for (index, (table, _)) in writer.tables.iter().enumerate() {
                    if index > 0 {
                        writer.start_table(&table.name)?;
                    }
                    if let Some(rows) = by_table.get_item(&table.name)? {
                        written += writer.write_rows(py, &rows)?;
                    }
                }
            }
            (None, Some(rows)) => {
                written = match &source {
                    Some(source) => writer.write_table(py, source)?,
                    None => writer.write_rows(py, rows)?,
                }
            }
            (None, None) => {}
        }
        writer.finish(py)?;
        Ok(written)
    };
    let written = all();
    if written.is_err() {
        writer.abort();
    }
    written
}

/// A new key for a file, as text: `jzk1-...` (32 random bytes and a checksum). Whoever has it reads the files
/// written with it: keep it as a password is kept.
#[pyfunction]
fn generate_key() -> PyResult<String> {
    core::generate_key().map_err(raise)
}

/// A new access key of an owner key, as text: `jza1-...`. On its own it opens nothing: a file written with that
/// owner key gives it rows and columns with a grant.
#[pyfunction]
fn generate_access_key(owner_key: &str) -> PyResult<String> {
    core::generate_access_key(owner_key).map_err(raise)
}

/// A new unlock token, as text: `jzu1-...`. A grant written with it is an online grant: its key opens the file
/// only together with the token, which you keep and give out.
#[pyfunction]
fn generate_unlock_token() -> PyResult<String> {
    core::generate_unlock_token().map_err(raise)
}

/// A new file unlock token, as text: `jzf1-...`. A lock written with it (`"unlock_token"`) is an online lock:
/// whoever is given the token opens it. Keep it: a file written again with the same token is opened by the tokens
/// already given out.
#[pyfunction]
fn generate_file_unlock_token() -> PyResult<String> {
    core::generate_file_unlock_token().map_err(raise)
}

/// What `verify_publisher` is given besides the file.
fn publisher_options(
    key: Option<String>,
    password: Option<String>,
    revocation_list: Option<String>,
    status_answer: Option<&Bound<'_, PyAny>>,
) -> PyResult<core::PublisherOptions> {
    let unfit = || PyTypeError::new_err("status_answer is a dict: {'answer': '<the answer, a compact JWS>', 'nonce': '<the nonce you sent>'}");
    let status_answer = match status_answer {
        None => None,
        Some(given) => {
            let given = given.cast::<PyDict>().map_err(|_| unfit())?;
            let text = |name: &str| -> PyResult<String> { given.get_item(name)?.ok_or_else(unfit)?.extract::<String>().map_err(|_| unfit()) };
            if given.len() != 2 {
                return Err(unfit());
            }
            Some(core::StatusAnswer {
                answer: text("answer")?,
                nonce: text("nonce")?,
            })
        }
    };
    Ok(core::PublisherOptions {
        key,
        password,
        revocation_list,
        status_answer,
    })
}

/// A file's bytes, from its path (str or os.PathLike) or the bytes themselves.
fn publisher_source(file: &Bound<'_, PyAny>) -> PyResult<Box<dyn core::Source>> {
    if let Ok(bytes) = file.cast::<PyBytes>() {
        return Ok(Box::new(bytes.as_bytes().to_vec()));
    }
    if let Ok(bytes) = file.cast::<PyByteArray>() {
        return Ok(Box::new(bytes.to_vec()));
    }
    let path: PathBuf = file
        .extract()
        .map_err(|_| PyTypeError::new_err("verify_publisher takes the path of a file (str or os.PathLike) or its bytes"))?;
    let opened = std::fs::File::open(&path).and_then(core::FileSource::new);
    Ok(Box::new(opened.map_err(|e| raise(core::Error::Io(e)))?))
}

/// A publisher result (spec 6.9.8) as a dict, its times as datetimes in UTC.
fn publisher_dict<'py>(py: Python<'py>, r: core::PublisherResult) -> PyResult<Bound<'py, PyDict>> {
    let convert = Convert::new(py)?;
    let time = |ms: Option<i64>| -> PyResult<Bound<'py, PyAny>> {
        let Some(ms) = ms else { return Ok(py.None().into_bound(py)) };
        let (days, of_day) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
        let (timedelta, epoch) = convert.time(py)?;
        let since = timedelta.bind(py).call1((days, of_day / 1000, of_day % 1000 * 1000))?;
        epoch.bind(py).add(since).map_err(|_| {
            PyOverflowError::new_err(format!(
                "The publisher gives {}: Python's datetime holds the years 1 to 9999 only",
                core::datetime_text(ms)
            ))
        })
    };
    let who = |out: &Bound<'py, PyDict>, p: &core::PublisherIdentity| -> PyResult<()> {
        out.set_item("name", p.name.as_deref())?;
        out.set_item("organization", p.organization.as_deref())?;
        out.set_item("registration", p.registration.as_deref())?;
        out.set_item("country", p.country.as_deref())?;
        out.set_item("domain", p.domain.as_deref())?;
        out.set_item("kind", p.kind.as_deref())?;
        Ok(())
    };
    let out = PyDict::new(py);
    out.set_item("status", r.status.name())?;
    out.set_item("reason", r.reason)?;
    who(&out, &r.publisher)?;
    out.set_item("code", r.code.as_deref())?;
    out.set_item("document_kind", r.document_kind.as_deref())?;
    out.set_item("credential", r.credential.as_deref())?;
    out.set_item("signed_at", time(r.signed_at)?)?;
    out.set_item("timestamp", time(r.timestamp)?)?;
    let cosigners = PyList::empty(py);
    for cosigner in &r.cosigners {
        let item = PyDict::new(py);
        who(&item, cosigner)?;
        cosigners.append(item)?;
    }
    out.set_item("cosigners", cosigners)?;
    match r.facts {
        Some(facts) => {
            let item = PyDict::new(py);
            for (name, value) in facts {
                item.set_item(name, value)?;
            }
            out.set_item("facts", item)?;
        }
        None => out.set_item("facts", py.None())?,
    }
    out.set_item("facts_need_key", r.facts_need_key)?;
    match r.status_answer {
        Some(stored) => {
            let item = PyDict::new(py);
            item.set_item("status", stored.status)?;
            item.set_item("from", time(stored.from)?)?;
            out.set_item("status_answer", item)?;
        }
        None => out.set_item("status_answer", py.None())?,
    }
    out.set_item("checked_at", time(r.checked_at)?)?;
    Ok(out)
}

/// Verifies a file's publisher signature (spec 6.9.8), trusting only the built-in roots: there are none yet, so until
/// SmithSoft's certification service launches a signed file is `"signed"`, never `"certified"`. Gives a dict:
/// `status` (`"certified"`, `"withdrawn"`, `"superseded"`, `"signed"`, `"none"`, `"invalid"`, `"changed"` or
/// `"not-verified"`), `reason`, who signed (`name`, `organization`, `registration`, `country`, `domain`, `kind`),
/// `code`, `document_kind`, `credential`, `signed_at`, `timestamp`, `cosigners`, `facts`, `facts_need_key`,
/// `status_answer` and `checked_at`. `key` or `password` only read the facts of an encrypted file;
/// `revocation_list` is a list you hold, and `status_answer` an online answer for your own nonce
/// (`{"answer": ..., "nonce": ...}`).
#[pyfunction]
#[pyo3(signature = (file, *, key=None, password=None, revocation_list=None, status_answer=None))]
fn verify_publisher<'py>(
    py: Python<'py>,
    file: &Bound<'py, PyAny>,
    key: Option<String>,
    password: Option<String>,
    revocation_list: Option<String>,
    status_answer: Option<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let options = publisher_options(key, password, revocation_list, status_answer.as_ref())?;
    let source = publisher_source(file)?;
    let result = py.detach(|| core::verify_publisher_source(&*source, &options)).map_err(raise)?;
    publisher_dict(py, result)
}

/// For this repository's tests only, which use the test PKI of `spec/fixtures/publisher`: `verify_publisher`
/// trusting `roots` (a list of DER certificates as bytes), with the identifiers under `arc`, at `at` (a datetime
/// with a time zone).
#[pyfunction]
#[pyo3(signature = (file, roots, arc, at, *, key=None, password=None, revocation_list=None, status_answer=None))]
#[allow(clippy::too_many_arguments)]
fn _verify_publisher_trusting<'py>(
    py: Python<'py>,
    file: &Bound<'py, PyAny>,
    roots: Vec<Vec<u8>>,
    arc: String,
    at: Bound<'py, PyAny>,
    key: Option<String>,
    password: Option<String>,
    revocation_list: Option<String>,
    status_answer: Option<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let options = publisher_options(key, password, revocation_list, status_answer.as_ref())?;
    let at = moment_of(&at, "at")?;
    let source = publisher_source(file)?;
    let result = py
        .detach(|| core::verify_publisher_trusting(&*source, &options, &roots, &arc, at))
        .map_err(raise)?;
    publisher_dict(py, result)
}

#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("JazminError", py.get_type::<JazminError>())?;
    m.add("JazminFormatError", py.get_type::<JazminFormatError>())?;
    m.add("JazminKeyError", py.get_type::<JazminKeyError>())?;
    m.add("JazminValidationError", py.get_type::<JazminValidationError>())?;
    m.add("JazminUnsupportedError", py.get_type::<JazminUnsupportedError>())?;
    m.add("JazminUnlockRequiredError", py.get_type::<JazminUnlockRequiredError>())?;
    m.add("JazminAccessExpiredError", py.get_type::<JazminAccessExpiredError>())?;
    m.add("JazminFileLockedError", py.get_type::<JazminFileLockedError>())?;
    m.add_class::<Reader>()?;
    m.add_class::<ReaderCache>()?;
    m.add_class::<ReaderLease>()?;
    m.add_class::<Rows>()?;
    m.add_class::<FileBlocks>()?;
    m.add_class::<Writer>()?;
    m.add_class::<Transaction>()?;
    m.add_function(wrap_pyfunction!(open, m)?)?;
    m.add_function(wrap_pyfunction!(write, m)?)?;
    m.add_function(wrap_pyfunction!(_csv_columns, m)?)?;
    m.add_function(wrap_pyfunction!(_json_columns, m)?)?;
    m.add_function(wrap_pyfunction!(_xml_columns, m)?)?;
    m.add_function(wrap_pyfunction!(grant_access, m)?)?;
    m.add_function(wrap_pyfunction!(revoke_access, m)?)?;
    m.add_function(wrap_pyfunction!(rotate_key, m)?)?;
    m.add_function(wrap_pyfunction!(rotate_owner_key, m)?)?;
    m.add_function(wrap_pyfunction!(inspect, m)?)?;
    m.add_function(wrap_pyfunction!(access_key_id, m)?)?;
    m.add_function(wrap_pyfunction!(list_unlock_tokens, m)?)?;
    m.add_function(wrap_pyfunction!(issue_unlock_token, m)?)?;
    m.add_function(wrap_pyfunction!(access_key_of, m)?)?;
    m.add_function(wrap_pyfunction!(list_file_unlock_tokens, m)?)?;
    m.add_function(wrap_pyfunction!(issue_file_unlock_token, m)?)?;
    m.add_function(wrap_pyfunction!(append, m)?)?;
    m.add_function(wrap_pyfunction!(begin_append, m)?)?;
    m.add_function(wrap_pyfunction!(write_changes, m)?)?;
    m.add_function(wrap_pyfunction!(apply_changes, m)?)?;
    m.add_function(wrap_pyfunction!(update, m)?)?;
    m.add_function(wrap_pyfunction!(verify_publisher, m)?)?;
    m.add_function(wrap_pyfunction!(_verify_publisher_trusting, m)?)?;
    m.add_function(wrap_pyfunction!(generate_key, m)?)?;
    m.add_function(wrap_pyfunction!(generate_access_key, m)?)?;
    m.add_function(wrap_pyfunction!(generate_unlock_token, m)?)?;
    m.add_function(wrap_pyfunction!(generate_file_unlock_token, m)?)?;
    Ok(())
}
