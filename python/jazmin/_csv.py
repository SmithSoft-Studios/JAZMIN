"""CSV into a JAZMIN file (spec 10.2). The reading and the writing are done by the core; nothing of the CSV is made
into Python values."""

import os

from ._core import Writer, _csv_columns


def _make(source, file, columns, infer_types, delimiter, options):
    by_name = columns is not None
    if not by_name:
        columns = _csv_columns(source, delimiter, infer_types)
    with Writer(file, columns, **options) as writer:
        return writer._write_csv(source, delimiter, by_name)


def from_csv(csv, file, *, columns=None, infer_types=True, delimiter=",", **options):
    """Makes the file `file` from CSV text (a str, or bytes of UTF-8), and gives the number of rows.

    The first record is the header: the names of the columns (one left out is `column1`, `column2` and so on, by
    its place). An unquoted empty field is null, and a quoted one (`""`) is the empty text. A record may have fewer
    fields than the header (the rest are null), not more. Line ends are LF, CRLF or CR, and a byte order mark at the
    start is passed over.

    Without `columns`, they are worked out from every record: a column is an int, a float or a bool only when every
    value in it is one (whole numbers among other numbers make a float; `true` and `false` in any case make a bool),
    and text otherwise; it is nullable when a record has no value in it. `infer_types=False` makes every column text,
    which keeps values such as `0042` as they are.

    With `columns` (as a `Writer` takes them), the header's names are found among them, in any order (one that is
    none of them, or that is there twice, is refused), and each value
    is read as its column's type: a datetime as ISO 8601 with `Z` or an offset, binary as Base64, json as JSON text,
    a decimal as its digits. A column the header leaves out is null in every row. A value that is not of its
    column's type is a `JazminValidationError` that names its line and column. List and object columns are not read
    from CSV.

    `delimiter` is one character. Every other keyword is the `Writer`'s: `metadata`, `indexes`, `sorted_by`, `key`,
    `password`, `access` and the rest. When the CSV is refused no file is left.
    """
    if isinstance(csv, str):
        csv = csv.encode("utf-8")
    elif isinstance(csv, (bytearray, memoryview)):
        csv = bytes(csv)
    elif not isinstance(csv, bytes):
        raise TypeError("CSV is text (str), or bytes of UTF-8; a file of CSV is read by import_csv_file")
    return _make(csv, file, columns, infer_types, delimiter, options)


def import_csv_file(path, file, *, columns=None, infer_types=True, delimiter=",", **options):
    """Makes the file `file` from the CSV file at `path` (UTF-8), and gives the number of rows: as `from_csv`.

    The CSV is read a block at a time, so a file of any size takes one chunk of rows of memory. Without `columns` it
    is read twice: once to work out the columns, once to write the rows.
    """
    return _make(os.fsdecode(os.fspath(path)), file, columns, infer_types, delimiter, options)
