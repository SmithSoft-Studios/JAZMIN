//! What a file says about itself, as JSON. The description is built in the core (`jazmin::describe`), so the C
//! bindings and the command-line tool give the same JSON; this module only adapts the `jazmin_reader` handle to a
//! `&Reader` for the two calls that need one.

pub use jazmin::describe::{column, publisher, verified};
use jazmin::{Error, Json};

use crate::jazmin_reader;

/// What `jazmin_describe` gives.
pub fn describe(file: &jazmin_reader, what: &str) -> Result<Json, Error> {
    jazmin::describe::describe(&file.reader, what)
}

/// What `jazmin_check_links` gives.
pub fn links_checked(file: &jazmin_reader, limit: u64) -> Result<Json, Error> {
    jazmin::describe::links_checked(&file.reader, limit)
}

/// What `jazmin_versions` gives: the file's versions newest-first (spec 11.3).
pub fn versions(file: &jazmin_reader) -> Result<Json, Error> {
    jazmin::describe::versions(&file.reader)
}
