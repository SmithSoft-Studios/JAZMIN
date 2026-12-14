//! A reader for JAZMIN files: a compact, indexed, optionally encrypted file format for tables of data
//! (<https://jazmin.smithsoft.co.za/>).
//!
//! **This version reads files that need no key.** It passes the levels `plain` and `query` (the whole filter
//! language) of the format's conformance suite (`spec/conformance` in the repository). Files with a key or a
//! password, shared files and writing come later; a file this version does not handle is refused with an error that
//! says so, never answered wrongly.
//!
//! ```no_run
//! use jazmin::{Query, Reader};
//!
//! let reader = Reader::open_path("people.jzm")?;
//! let table = reader.table(None)?; // the first table
//! println!("{} rows, columns: {:?}", table.row_count(), table.columns().iter().map(|c| &c.name).collect::<Vec<_>>());
//! let first = table.rows(&Query { limit: Some(10), ..Query::default() })?;
//! for row in &first.rows {
//!     println!("{row:?}");
//! }
//! reader.verify()?; // every section of the file, not only those that were read
//! # Ok::<(), jazmin::Error>(())
//! ```

#![forbid(unsafe_code)]

mod bytes;
mod catalog;
mod columnar;
mod decimal;
mod error;
mod filter;
mod json;
mod proto;
mod reader;
mod section;
mod source;
mod value;

pub use error::{Error, Result};
pub use json::Json;
pub use reader::{CheckedBy, Index, Query, Reader, Rows, Table, Verified};
pub use source::{FileSource, Source};
pub use value::{datetime_text, Column, Type, Value};
