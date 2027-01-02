//! A reader for JAZMIN files: a compact, indexed, optionally encrypted file format for tables of data
//! (<https://jazmin.smithsoft.co.za/>).
//!
//! **This version reads files with no key, files encrypted with a key or a password, and files shared with
//! access keys** (by their owner key, or by an access key that sees the rows and columns it was granted). It passes
//! the levels `plain`, `query` (the whole filter language), `encrypted` and the first parts of `shared` and
//! `files` (embedded files, listed and read whole or in part; package settings; saved export shapes, listed) of the format's conformance suite (`spec/conformance` in the repository). Writing comes later; what this version does
//! not handle is refused with an error that says so, never answered wrongly.
//!
//! The cryptography is not this crate's own: it comes from `aws-lc-rs`, through one module.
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

mod access;
mod access_info;
mod append;
mod arrow;
mod arrow_read;
mod bytes;
mod case_fold;
mod catalog;
mod changes;
mod columnar;
mod crypto;
mod csv;
mod decimal;
mod der;
/// Building what a file holds as JSON, shared by the C bindings and the command-line tool.
pub mod describe;
mod error;
mod export;
mod files;
mod filter;
mod index;
mod json;
mod json_in;
mod keys;
mod links;
mod locks;
mod mask_plan;
mod masked_view;
mod masks;
mod order;
mod owner;
mod proto;
mod publisher;
mod reader;
mod reader_cache;
mod replace;
mod section;
mod shape;
mod sort_rows;
mod source;
mod table_plan;
mod transaction;
mod unicode_tables;
mod update;
mod value;
mod write_index;
mod writer;
mod xml_in;

pub use access::AccessState;
pub use access_info::{AccessInfo, GrantInfo, KeyAccess, OwnerAccess};
pub use append::{append, grown_columns, AddFile, Append, AppendCall, Appended, Appending, ClashMode, FileContent};
pub use arrow_read::{arrow_piece, ArrowPiece, ArrowRows, ArrowSchema};
pub use changes::{apply_changes, write_changes, Applied, ApplyOptions, ChangedColumn, Changes, Conflict, ConflictKind, Refusal};
pub use csv::{csv_columns, write_csv, CsvCursor, CsvPieces, CsvReader, CsvRecord, CsvRows};
pub use error::{Error, Result};
pub use export::value_text;
pub use files::{EmbeddedFile, SavedShape};
pub use json::Json;
pub use json_in::{json_columns, json_columns_bytes, read_json_objects, JsonRows};
pub use keys::{generate_access_key, generate_key, generate_unlock_token};
pub use links::{Link, LinkCheck, LinkMethod, LinkSide};
pub use locks::{generate_file_unlock_token, LockInfo, LockKind, MaskedColumn};
pub use masked_view::{MaskedView, RevealMasked};
pub use masks::{Mask, MaskShow};
pub use order::SortKey;
pub use owner::{
    access_key_id, access_key_of, inspect, issue_file_unlock_token, issue_unlock_token, list_file_unlock_tokens, list_unlock_tokens, FileInfo,
    FileUnlockTokenInfo, UnlockTokenInfo,
};
pub use publisher::{
    verify_publisher, verify_publisher_source, verify_publisher_trusting, PublisherIdentity, PublisherOptions, PublisherResult, PublisherStatus, StatusAnswer,
    StoredStatus,
};
pub use reader::{ArrowCursor, CheckedBy, Cursor, FileBlocks, Index, OpenOptions, Query, Reader, Rows, Table, Verified, Version};
pub use reader_cache::{JazminReaderCache, Lease};
pub use replace::Beside;
pub use shape::ShapeOptions;
pub use source::{FileSource, Source};
pub use transaction::{begin_append, Transaction};
pub use update::{
    compact, grant_access, revoke_access, rotate_key, rotate_owner_key, update, update_with, AddRow, Compacted, GrantChange, RotatedAccessKey, RotatedOwner,
    RowsOf, TableChanges, Update, Updated, Updating,
};
pub use value::{datetime_from_text, datetime_text, Column, Type, Value};
pub use writer::{
    Access, Codec, ColumnGroup, EditLimit, EditSettings, FileLock, Grant, Granted, GroupFileActions, GroupPage, MaskSettings, Online, Package, Page, PdfMargin,
    PdfSettings, Progress, Reveal, SaveShape, Stage, StoreFile, WriteOptions, WriteTable, Writer,
};
pub use xml_in::{xml_columns, XmlRows};
