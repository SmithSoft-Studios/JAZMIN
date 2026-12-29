//! Transactions: several calls written as one append (GitHub #275). Each append flushes to disk twice (spec 11.2),
//! whatever its size, so one append for many calls costs about what one call does. The calls are written in call
//! order, and each call's delete and upsert see the file as the earlier calls leave it: the file ends up as running
//! the calls one after another would. A call that would see a row an earlier call adds is a clash
//! ([`crate::append::ClashMode`]); a transaction refuses the whole batch at commit. No new kind of file is written:
//! a committed batch is byte-for-byte the file one [`append`](crate::append) with the merged rows writes (the format
//! and spec are unchanged — transactions are a runtime layer; see `docs/design/transactions.md`).

use std::path::{Path, PathBuf};

use crate::append::{Append, AppendCall, Appended, Appending, ClashMode};
use crate::error::{Error, Result};
use crate::json::Json;
use crate::value::Value;

/// Where a transaction is in its life: open and taking calls, or ended (and refusing more).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Open,
    Committed,
    /// A commit was attempted and failed: the file is as it was, and the transaction has ended.
    Failed,
    RolledBack,
}

/// Calls collected in memory and written by [`Transaction::commit`] as one append: all of them or none, with one
/// pair of flushes to disk. They are written in call order, and each call's delete and upsert see the file as the
/// earlier calls leave it. A call that would see a row an earlier call adds (a delete matching it, an upsert with its
/// key, or — in a sorted file — rows sorting before it) is refused at commit, naming the two calls; nothing is
/// written. No lock or file handle is held until commit. Dropping a transaction, or calling [`Transaction::rollback`],
/// discards its calls. A committed, failed or rolled-back transaction refuses further calls: begin a new one.
///
/// ```no_run
/// use jazmin::{begin_append, Append, Value};
/// let mut tx = begin_append("people.jzm", Append { key_columns: vec!["id".into()], ..Append::default() })?;
/// tx.insert(vec![vec![Value::Int(10), Value::String("Mo".into())]])?;
/// tx.delete(jazmin::Json::parse(r#"{"id": 3}"#).unwrap())?;
/// let done = tx.commit()?; // one append, one pair of flushes
/// println!("{} rows now", done.row_count);
/// # Ok::<(), jazmin::Error>(())
/// ```
pub struct Transaction {
    path: PathBuf,
    options: Append,
    calls: Vec<AppendCall>,
    state: State,
}

impl Transaction {
    /// Adds a call that inserts rows (lists of values in the order of the table's columns), after the rows the
    /// earlier calls add.
    pub fn insert(&mut self, rows: Vec<Vec<Value>>) -> Result<()> {
        self.open()?;
        self.calls.push(AppendCall {
            insert: rows,
            ..AppendCall::default()
        });
        Ok(())
    }

    /// Adds a call that upserts rows by the transaction's [`Append::key_columns`] (which must be set): rows that
    /// replace the rows with the same key, or are added when there are none.
    pub fn upsert(&mut self, rows: Vec<Vec<Value>>) -> Result<()> {
        self.open()?;
        if self.options.key_columns.is_empty() {
            return Err(Error::Validation(
                "upsert needs key_columns, e.g. Append { key_columns: vec![\"id\".into()], .. }".into(),
            ));
        }
        self.calls.push(AppendCall {
            upsert: rows,
            ..AppendCall::default()
        });
        Ok(())
    }

    /// Adds a call that deletes the rows a filter matches (spec 9).
    pub fn delete(&mut self, filter: Json) -> Result<()> {
        self.open()?;
        self.calls.push(AppendCall {
            delete: Some(filter),
            ..AppendCall::default()
        });
        Ok(())
    }

    /// Writes the collected calls as one append and returns its result (as [`append`](crate::append) does). If it
    /// fails — a bad value, a clash, or the file locked by another writer — the file is left byte-for-byte as it was;
    /// either way the transaction ends and refuses further calls.
    pub fn commit(&mut self) -> Result<Appended> {
        self.open()?;
        // Ended before the write: a commit that fails leaves a transaction that refuses further calls, as the
        // reference libraries do.
        self.state = State::Failed;
        let calls = std::mem::take(&mut self.calls);
        let appending = Appending::open(&self.path, self.options.key.as_deref(), self.options.password.as_deref())?;
        let (result, _) = appending.apply_calls(&self.options, &calls, ClashMode::Throw)?;
        self.state = State::Committed;
        Ok(result)
    }

    /// Discards the collected calls: nothing was written. The transaction ends.
    pub fn rollback(&mut self) -> Result<()> {
        self.open()?;
        self.state = State::RolledBack;
        self.calls.clear();
        Ok(())
    }

    /// `Ok` while the transaction is open; otherwise the error a further call gets.
    fn open(&self) -> Result<()> {
        match self.state {
            State::Open => Ok(()),
            State::Failed => Err(Error::Validation("This transaction failed to commit and has ended: begin a new one".into())),
            State::Committed => Err(Error::Validation("This transaction is already committed: begin a new one".into())),
            State::RolledBack => Err(Error::Validation("This transaction is already rolled back: begin a new one".into())),
        }
    }
}

/// Starts a transaction on the file at `path`. [`Transaction::insert`], [`Transaction::upsert`] and
/// [`Transaction::delete`] collect calls in memory; [`Transaction::commit`] writes them as one append (returning its
/// result, as [`append`](crate::append) does), and [`Transaction::rollback`] (or dropping the transaction) discards
/// them. Nothing is locked or opened until commit.
///
/// `options` are an [`Append`]'s, without its `insert`, `upsert` and `delete` — give the rows to change through the
/// transaction's calls, not here — which are refused if set. The key or password (for an encrypted or shared file),
/// the key columns, codec and the rest apply to the whole append.
pub fn begin_append(path: impl AsRef<Path>, options: Append) -> Result<Transaction> {
    for (name, given) in [
        ("insert", !options.insert.is_empty()),
        ("upsert", !options.upsert.is_empty()),
        ("delete", options.delete.is_some()),
    ] {
        if given {
            return Err(Error::Validation(format!(
                "begin_append: give rows to change through the transaction's {name}(), not as the '{name}' option"
            )));
        }
    }
    Ok(Transaction {
        path: path.as_ref().to_owned(),
        options,
        calls: Vec::new(),
        state: State::Open,
    })
}
