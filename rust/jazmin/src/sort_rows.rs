//! Rows put into an order with a bounded amount of memory, for an update that gives a table a new order (spec 6.7,
//! 11.1). Rows are sorted in memory until there are too many; each such run of them then goes, sorted, to a temporary
//! JAZMIN file encrypted with a key made for it and kept only in memory, so that no row reaches the disk readable. The
//! runs are merged as they are read back, a chunk of each at a time. Rows equal in the order keep the order they came in.

use std::cmp::Ordering;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::json::Json;
use crate::order::{fold, Comparison};
use crate::reader::{Cursor, OpenOptions, Query, Reader, Table};
use crate::value::{Column, Value};
use crate::writer::{WriteOptions, Writer};

/// How much is held in memory, and how many runs are merged at once.
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// Rows sorted at a time (the JavaScript library's budget), and about how many bytes of them.
    rows: usize,
    bytes: usize,
    /// So many runs become one, before more are made: a merge holds a chunk of each, whatever the size of the table.
    runs: usize,
    chunk_rows: usize,
    chunk_bytes: usize,
}

const LIMITS: Limits = Limits {
    rows: 25_000,
    bytes: 32 * 1024 * 1024,
    runs: 64,
    chunk_rows: 512,
    chunk_bytes: 256 * 1024,
};

/// A row, with the text of its `nocase` keys folded once: a sort compares a row many times.
struct Entry {
    folded: Vec<String>,
    row: Vec<Value>,
}

/// The keys of an order: a column's place, and how it compares.
struct Order(Vec<(usize, Comparison)>);

impl Order {
    fn entry(&self, row: Vec<Value>) -> Entry {
        let folds = self.0.iter().filter(|(_, comparison)| comparison.folds());
        let folded = folds.map(|(at, _)| match &row[*at] {
            Value::String(text) => fold(text),
            _ => String::new(),
        });
        Entry { folded: folded.collect(), row }
    }

    fn compare(&self, a: &Entry, b: &Entry) -> Ordering {
        let mut folded = a.folded.iter().zip(&b.folded);
        for (at, comparison) in &self.0 {
            let texts = if comparison.folds() { folded.next() } else { None };
            let order = match (&a.row[*at], &b.row[*at], texts) {
                (Value::String(_), Value::String(_), Some((a, b))) => comparison.compare_folded(a, b),
                (a, b, _) => comparison.compare(a, b),
            };
            if order.is_ne() {
                return order;
            }
        }
        Ordering::Equal
    }
}

/// Sorted rows in a temporary file.
struct Run {
    path: PathBuf,
    key: String,
    /// How many times its rows were merged.
    level: u32,
}

/// The folder of the temporary files: its owner's only, and gone with all it holds when this is dropped.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Result<Folder> {
        let random: [u8; 8] = crate::crypto::random_bytes()?;
        let path = std::env::temp_dir().join(format!("jazmin-sort-{}", crate::files::hex(&random)));
        #[allow(unused_mut)]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&path)?;
        Ok(Folder(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct RowSorter {
    columns: Vec<Column>,
    order: Order,
    limits: Limits,
    buffer: Vec<Entry>,
    /// About the bytes the buffer holds.
    held: usize,
    /// In the order of their rows: all of a run came before those of the next. Their levels never rise.
    runs: Vec<Run>,
    made: usize,
    folder: Option<Folder>,
}

impl RowSorter {
    /// `order`: the columns of the order by their place in `columns`, each with how it compares.
    pub(crate) fn new(columns: &[Column], order: Vec<(usize, Comparison)>) -> RowSorter {
        RowSorter::with_limits(columns, order, LIMITS)
    }

    fn with_limits(columns: &[Column], order: Vec<(usize, Comparison)>, limits: Limits) -> RowSorter {
        // What a column requires is checked when its rows are written to the new version, with a message of its own.
        let columns = columns.iter().cloned().map(|column| Column { nullable: true, ..column });
        RowSorter {
            columns: columns.collect(),
            order: Order(order),
            limits,
            buffer: Vec::new(),
            held: 0,
            runs: Vec::new(),
            made: 0,
            folder: None,
        }
    }

    pub(crate) fn add(&mut self, row: Vec<Value>) -> Result<()> {
        let entry = self.order.entry(row);
        self.held += entry.folded.iter().map(String::len).sum::<usize>() + entry.row.iter().map(size).sum::<usize>();
        self.buffer.push(entry);
        if self.buffer.len() >= self.limits.rows || self.held >= self.limits.bytes {
            self.spill()?;
        }
        Ok(())
    }

    /// Gives every row added to `each`, in the order.
    pub(crate) fn finish(mut self, mut each: impl FnMut(Vec<Value>) -> Result<()>) -> Result<()> {
        if self.runs.is_empty() {
            return self.sorted().into_iter().try_for_each(|entry| each(entry.row));
        }
        self.spill()?;
        merge(&self.order, &self.runs, each)
    }

    /// The rows in memory, sorted: a stable sort.
    fn sorted(&mut self) -> Vec<Entry> {
        let mut buffer = std::mem::take(&mut self.buffer);
        self.held = 0;
        buffer.sort_by(|a, b| self.order.compare(a, b));
        buffer
    }

    /// Writes the rows in memory as a run; enough runs of one level are then merged into one of the next.
    fn spill(&mut self) -> Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let rows = self.sorted();
        let run = self.write_run(0, |_, write| rows.into_iter().try_for_each(|entry| write(entry.row)))?;
        self.runs.push(run);
        while let Some(from) = self.runs.len().checked_sub(self.limits.runs) {
            let level = self.runs[from].level;
            if self.runs.last().is_none_or(|last| last.level != level) {
                break;
            }
            let merged = self.runs.split_off(from);
            let run = self.write_run(level + 1, |order, write| merge(order, &merged, write))?;
            for run in &merged {
                fs::remove_file(&run.path)?;
            }
            self.runs.push(run);
        }
        Ok(())
    }

    /// Writes the rows that `rows` gives, which are in the order, to a temporary file encrypted with a key of its own.
    fn write_run(&mut self, level: u32, rows: impl FnOnce(&Order, &mut dyn FnMut(Vec<Value>) -> Result<()>) -> Result<()>) -> Result<Run> {
        if self.folder.is_none() {
            self.folder = Some(Folder::new()?);
        }
        let folder = self.folder.as_ref().expect("made above");
        let path = folder.0.join(format!("run-{}.jzm", self.made));
        self.made += 1;
        let key = crate::keys::generate_key()?;
        let options = WriteOptions {
            key: Some(key.clone()),
            // Read once, soon, by this process: packed lightly.
            level: 1,
            chunk_rows: self.limits.chunk_rows,
            chunk_bytes: self.limits.chunk_bytes,
            ..WriteOptions::default()
        };
        let file = fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        let mut writer = Writer::new(BufWriter::new(file), self.columns.clone(), &options)?;
        rows(&self.order, &mut |row| writer.write_row(row))?;
        writer.finish()?.flush()?;
        Ok(Run { path, key, level })
    }
}

/// A run being read: its next row, and the rows of the chunk after it.
struct Head {
    table: Table,
    cursor: Cursor,
    rows: std::vec::IntoIter<Vec<Value>>,
    next: Entry,
}

impl Head {
    /// `None` for a run with no rows.
    fn open(path: &Path, key: &str, order: &Order) -> Result<Option<Head>> {
        let table = Reader::open_path_with(path, &OpenOptions::key(key))?.table(None)?;
        let mut cursor = table.cursor(&Query::default())?;
        let mut rows = Vec::new().into_iter();
        Ok(next_row(&table, &mut cursor, &mut rows)?.map(|row| Head {
            table,
            cursor,
            rows,
            next: order.entry(row),
        }))
    }
}

fn next_row(table: &Table, cursor: &mut Cursor, rows: &mut std::vec::IntoIter<Vec<Value>>) -> Result<Option<Vec<Value>>> {
    loop {
        if let Some(row) = rows.next() {
            return Ok(Some(row));
        }
        match table.next_rows(cursor)? {
            Some(chunk) => *rows = chunk.into_iter(),
            None => return Ok(None),
        }
    }
}

/// Gives the rows of sorted runs to `each`, in the order; of equal rows, those of the earlier run first.
fn merge(order: &Order, runs: &[Run], mut each: impl FnMut(Vec<Value>) -> Result<()>) -> Result<()> {
    let mut heads = Vec::with_capacity(runs.len());
    for run in runs {
        heads.push(Head::open(&run.path, &run.key, order)?);
    }
    // A heap of the runs that have rows left, the one with the first row on top.
    let mut heap: Vec<usize> = (0..heads.len()).filter(|run| heads[*run].is_some()).collect();
    for at in (0..heap.len() / 2).rev() {
        sift(&mut heap, at, &heads, order);
    }
    while let Some(&top) = heap.first() {
        let head = heads[top].as_mut().expect("a run on the heap has a row");
        match next_row(&head.table, &mut head.cursor, &mut head.rows)? {
            Some(row) => {
                let next = order.entry(row);
                each(std::mem::replace(&mut head.next, next).row)?;
            }
            None => {
                let last = heads[top].take().expect("a run on the heap has a row");
                each(last.next.row)?;
                heap.swap_remove(0);
            }
        }
        sift(&mut heap, 0, &heads, order);
    }
    Ok(())
}

/// Moves the run at `at` down the heap to its place.
fn sift(heap: &mut [usize], mut at: usize, heads: &[Option<Head>], order: &Order) {
    let before = |a: usize, b: usize| {
        let next = |run: usize| &heads[run].as_ref().expect("a run on the heap has a row").next;
        order.compare(next(a), next(b)).then(a.cmp(&b)).is_lt()
    };
    loop {
        let mut first = at;
        for child in [2 * at + 1, 2 * at + 2] {
            if child < heap.len() && before(heap[child], heap[first]) {
                first = child;
            }
        }
        if first == at {
            return;
        }
        heap.swap(at, first);
        at = first;
    }
}

/// About the bytes a value holds in memory.
fn size(value: &Value) -> usize {
    let more = match value {
        Value::String(text) | Value::Decimal(text) => text.len(),
        Value::Binary(bytes) => bytes.len(),
        Value::Json(json) => json_size(json),
        Value::List(values) | Value::Object(values) => values.iter().map(size).sum(),
        _ => 0,
    };
    std::mem::size_of::<Value>() + more
}

fn json_size(json: &Json) -> usize {
    let more = match json {
        Json::String(text) | Json::Number(text) => text.len(),
        Json::Array(items) => items.iter().map(json_size).sum(),
        Json::Object(members) => members
            .iter()
            .map(|(name, value)| name.len() + std::mem::size_of::<String>() + json_size(value))
            .sum(),
        _ => 0,
    };
    std::mem::size_of::<Json>() + more
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Error;
    use crate::{SortKey, Type};

    fn columns() -> Vec<Column> {
        let column = |name: &str, column_type| Column {
            name: name.into(),
            column_type,
            nullable: false,
            description: None,
            attributes: None,
            item: None,
            fields: Vec::new(),
        };
        vec![column("name", Type::String), column("n", Type::Int), column("came", Type::Int)]
    }

    /// Rows with many that are equal in the order: their last value is the order they came in.
    fn rows(count: i64) -> Vec<Vec<Value>> {
        let names = ["Émile", "emile", "file10", "File2", "", "zulu", "Ärger", "arger"];
        let row = |i: i64| {
            let name = match i * 7 % 9 {
                8 => Value::Null,
                at => Value::String(names[at as usize].into()),
            };
            vec![name, Value::Int(i * 31 % 5), Value::Int(i)]
        };
        (0..count).map(row).collect()
    }

    fn orders() -> [Vec<(usize, Comparison)>; 4] {
        let key = SortKey::new("name");
        [
            vec![(0, key.comparison()), (1, key.comparison())],
            vec![(0, key.clone().nocase().comparison())],
            vec![(0, key.clone().natural().comparison()), (1, key.comparison())],
            vec![(1, key.comparison()), (0, key.clone().nocase().natural().comparison())],
        ]
    }

    fn expected(rows: &[Vec<Value>], order: &[(usize, Comparison)]) -> Vec<Vec<Value>> {
        let mut rows = rows.to_vec();
        rows.sort_by(|a, b| {
            let mut keys = order.iter().map(|(at, comparison)| comparison.compare(&a[*at], &b[*at]));
            keys.find(|order| order.is_ne()).unwrap_or(Ordering::Equal)
        });
        rows
    }

    /// In memory, in runs, and in runs merged into others: the order a stable sort of all the rows gives.
    #[test]
    fn rows_come_out_as_a_stable_sort_gives_them() {
        let limits = Limits {
            rows: 7,
            runs: 3,
            chunk_rows: 2,
            ..LIMITS
        };
        for count in [0, 1, 6, 7, 8, 20, 21, 22, 62, 63, 64, 500] {
            let rows = rows(count);
            for order in orders() {
                for limits in [LIMITS, limits] {
                    let mut sorter = RowSorter::with_limits(&columns(), order.clone(), limits);
                    for row in &rows {
                        sorter.add(row.clone()).unwrap();
                        assert!(sorter.buffer.len() < limits.rows);
                        // Never more than two of three runs at a level, so few are open at once.
                        // A run merged into another is gone from the disk.
                        let files = sorter.folder.as_ref().map_or(0, |folder| fs::read_dir(&folder.0).unwrap().count());
                        assert_eq!(files, sorter.runs.len());
                        assert!(sorter.runs.windows(3).all(|three| three[0].level != three[2].level));
                    }
                    assert_eq!(sorter.folder.is_some(), limits.rows == 7 && count >= 7);
                    let mut sorted = Vec::new();
                    sorter
                        .finish(|row| {
                            sorted.push(row);
                            Ok(())
                        })
                        .unwrap();
                    assert_eq!(sorted, expected(&rows, &order), "{count} rows");
                }
            }
        }
    }

    /// Few rows with much in them go to a run by their bytes, whatever kind of value holds them.
    #[test]
    fn large_rows_are_not_gathered_in_memory() {
        let limits = Limits { bytes: 10_000, ..LIMITS };
        let text = "x".repeat(4_000);
        let values = [
            Value::String(text.clone()),
            Value::Binary(vec![1; 4_000]),
            Value::Json(Json::Array(vec![Json::String(text.clone())])),
            Value::List(vec![Value::Object(vec![Value::String(text)])]),
        ];
        for value in values {
            assert!((4_000..4_400).contains(&size(&value)), "{}", size(&value));
        }
        let mut sorter = RowSorter::with_limits(&columns(), orders()[0].clone(), limits);
        for n in 0..10 {
            sorter.add(vec![Value::String("y".repeat(4_000)), Value::Int(n), Value::Int(n)]).unwrap();
        }
        assert_eq!((sorter.runs.len(), sorter.buffer.len()), (3, 1));
    }

    /// No row is in a temporary file as it is, each has a key of its own, and the files go when the sorter does: when it
    /// is done, when it is dropped, and when the rows are stopped by an error.
    #[test]
    fn temporary_files_are_encrypted_and_removed() {
        let limits = Limits { rows: 5, ..LIMITS };
        let filled = || {
            let mut sorter = RowSorter::with_limits(&columns(), orders()[0].clone(), limits);
            for n in 0..12 {
                sorter.add(vec![Value::String("a secret name".into()), Value::Int(n), Value::Int(n)]).unwrap();
            }
            let folder = sorter.folder.as_ref().unwrap().0.clone();
            (sorter, folder)
        };
        let (sorter, folder) = filled();
        assert_eq!(sorter.runs.len(), 2);
        assert_ne!(sorter.runs[0].key, sorter.runs[1].key);
        for run in &sorter.runs {
            let bytes = fs::read(&run.path).unwrap();
            assert!(!bytes.windows(8).any(|part| part == b"a secret"));
            assert!(Reader::open_path(&run.path).is_err());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
        }
        drop(sorter);
        assert!(!folder.exists());
        let (sorter, folder) = filled();
        sorter.finish(|_| Ok(())).unwrap();
        assert!(!folder.exists());
        let (sorter, folder) = filled();
        assert!(sorter.finish(|_| Err(Error::Validation("stop".into()))).is_err());
        assert!(!folder.exists());
    }
}
