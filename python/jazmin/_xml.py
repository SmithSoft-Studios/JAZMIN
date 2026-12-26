"""XML into a JAZMIN file (spec 10.3). The reading and the writing are done by the core; nothing of the XML is made
into Python values."""

import os

from ._core import Writer, _xml_columns


def _make(source, file, columns, infer_types, options):
    by_name = columns is not None
    if not by_name:
        columns = _xml_columns(source, infer_types)
    with Writer(file, columns, **options) as writer:
        return writer._write_xml(source, by_name)


def from_xml(xml, file, *, columns=None, infer_types=True, **options):
    """Makes the file `file` from XML (a str, or bytes of UTF-8), and gives the number of rows.

    The XML is the canonical tabular shape: a root element whose children are rows, each row's children the fields
    (`<jazmin><row><name>Ann</name>...</row>...</jazmin>`). A field's element name is its column; a `<field name="...">`
    names a column that is not a valid element name. It is read as tabular XML, not a general XML document: a document
    type declaration (DOCTYPE) is refused, and a file that is not well-formed XML 1.0 is refused.

    Without `columns`, they are worked out from every row: a column is an int, a float or a bool only when every value
    in it is one (whole numbers among other numbers make a float; `true` and `false` make a bool), and text otherwise;
    the columns are in the order the rows first show them, and one is nullable when a row leaves it out or it is first
    seen after the first row. `infer_types=False` makes every column text.

    With `columns` (as a `Writer` takes them), each element names one of them, read as its column's type: a datetime as
    ISO 8601 with `Z` or an offset, binary as Base64, json as JSON text, a decimal as its digits. An element that is no
    column is refused; a column a row leaves out is null. A value that is not of its column's type is a
    `JazminValidationError` that names its row and column.

    Every other keyword is the `Writer`'s: `metadata`, `indexes`, `sorted_by`, `key`, `password`, `access` and the
    rest. A file whose bytes are not UTF-8 is refused (`XML is not UTF-8 text`); when the XML is refused no file is left.
    """
    if isinstance(xml, str):
        xml = xml.encode("utf-8")
    elif isinstance(xml, (bytearray, memoryview)):
        xml = bytes(xml)
    elif not isinstance(xml, bytes):
        raise TypeError("XML is text (str), or bytes of UTF-8; a file of XML is read by import_xml_file")
    return _make(xml, file, columns, infer_types, options)


def import_xml_file(path, file, *, columns=None, infer_types=True, **options):
    """Makes the file `file` from the XML file at `path` (UTF-8), and gives the number of rows: as `from_xml`.

    The XML is read a block at a time, so a file of any size takes one block and the row being built of memory. Without
    `columns` it is read twice: once to work out the columns, once to write the rows.
    """
    return _make(os.fsdecode(os.fspath(path)), file, columns, infer_types, options)
