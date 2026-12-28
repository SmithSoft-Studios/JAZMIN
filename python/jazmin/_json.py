"""JSON into a JAZMIN file (spec 10.1). The reading and the writing are done by the core; nothing of the JSON is made
into Python values."""

import os

from ._core import Writer, _json_columns


def _make(source, file, columns, detect_dates, options):
    if columns is None:
        columns = _json_columns(source, detect_dates)
    with Writer(file, columns, **options) as writer:
        return writer._write_json(source)


def from_json(json, file, *, columns=None, detect_dates=False, **options):
    """Makes the file `file` from JSON (a str, or bytes of UTF-8), and gives the number of rows.

    The JSON is an array of objects (`[{...}, {...}]`), or JSON Lines (one object a line), or a single object. Each
    object is a row; a member is a column by its name.

    Without `columns`, they are worked out from the objects: a column's type is the one that holds every value in it
    (a whole number among fractions makes a float, `true`/`false` make a bool, a nested array or object is `json`, and
    a mix that no scalar type holds is `json`); the columns are in the order the objects first show them, and one is
    nullable when an object leaves it out or gives it null. `detect_dates=True` reads an ISO 8601 string as a datetime.

    With `columns` (as a `Writer` takes them), each member is read as its column's type; a member that is no column is
    left out, and a column an object leaves out is null. A value that is not of its column's type is a
    `JazminValidationError` that names its row and column.

    Every other keyword is the `Writer`'s: `metadata`, `indexes`, `sorted_by`, `key`, `password`, `access` and the
    rest. A file whose bytes are not UTF-8 is refused (`JSON is not UTF-8 text`); when the JSON is refused no file is
    left.
    """
    if isinstance(json, str):
        json = json.encode("utf-8")
    elif isinstance(json, (bytearray, memoryview)):
        json = bytes(json)
    elif not isinstance(json, bytes):
        raise TypeError("JSON is text (str), or bytes of UTF-8; a file of JSON is read by import_json_file")
    return _make(json, file, columns, detect_dates, options)


def import_json_file(path, file, *, columns=None, detect_dates=False, **options):
    """Makes the file `file` from the JSON file at `path` (UTF-8), and gives the number of rows: as `from_json`.

    The JSON is read a block at a time, so a file of any size takes one block and the one object being read of memory.
    Without `columns` it is read twice: once to work out the columns, once to write the rows.
    """
    return _make(os.fsdecode(os.fspath(path)), file, columns, detect_dates, options)
