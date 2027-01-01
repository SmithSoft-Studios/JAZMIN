import os
from collections.abc import Iterable, Iterator, Sequence
from concurrent.futures import Future
from datetime import datetime
from typing import Any, Callable, Literal, Optional, Protocol, TypedDict, Union, final, overload

__version__: str
__all__ = [
    "JazminAccessExpiredError",
    "JazminError",
    "JazminFormatError",
    "JazminKeyError",
    "JazminUnlockRequiredError",
    "JazminUnsupportedError",
    "JazminValidationError",
    "Reader",
    "Rows",
    "Writer",
    "__version__",
    "open",
    "write",
]

_Row = dict[str, Any]
_Column = dict[str, Any]
_RowToWrite = Union[dict[str, Any], Sequence[Any]]
_Filter = dict[str, Any]

class _ArrowStream(Protocol):
    def __arrow_c_stream__(self, requested_schema: Any = None) -> Any: ...

class _ArrowArray(Protocol):
    def __arrow_c_array__(self, requested_schema: Any = None) -> Any: ...

_Table = Union[_ArrowStream, _ArrowArray]

class JazminError(Exception):
    """Any error of this library that is about a file or a request."""

class JazminFormatError(JazminError):
    """The file is not a JAZMIN file, or is damaged."""

class JazminKeyError(JazminError):
    """No key, the wrong key or password, or a key for a file that has none."""

class JazminUnlockRequiredError(JazminKeyError):
    """The key is an online key: it opens the file only with an unlock token from the owner's key service. From
    `jazmin.open` it has `file_id` and `key_id` (hexadecimal text), what to send to that service."""

    file_id: Optional[str]
    key_id: Optional[str]

class JazminAccessExpiredError(JazminKeyError):
    """The key has expired, or the clock is behind the time the file was written."""

class JazminFileLockedError(JazminKeyError):
    """The embedded file is behind a lock that has not been opened: see Reader.unlock."""

class JazminValidationError(JazminError):
    """The request is wrong: an unknown column, table or operator, a row number out of range."""

class JazminUnsupportedError(JazminError):
    """This version of the library does not read this kind of file yet."""

@final
class Rows(Iterator[_Row]):
    """The rows of a query, read a chunk of the table at a time as they are asked for."""

    @property
    def columns(self) -> list[str]: ...
    def __iter__(self) -> "Rows": ...
    def __next__(self) -> _Row: ...

@final
class Reader:
    """One table of an open file."""

    @property
    def tables(self) -> list[str]: ...
    @property
    def name(self) -> str: ...
    @property
    def columns(self) -> list[dict[str, Any]]: ...
    @property
    def row_count(self) -> int: ...
    @property
    def metadata(self) -> dict[str, Any]: ...
    @property
    def links(self) -> list[dict[str, Any]]:
        """The links the file declares between its tables (spec 6.6): `{"name", "from": {"table", "columns"},
        "to": {"table", "columns"}}` each. Empty when it has none."""
    def check_links(self, limit: int = 10) -> list[dict[str, Any]]:
        """Each declared link checked against the rows this key sees: `name`, `from`, `to`, `rows`, `empty`,
        `missing`, `examples` (the first `limit` missing link values), `duplicate_targets`, `duplicate_examples` and
        `method` (`"merge"` or `"hash"`). Reads only the link columns."""
    def versions(self) -> list[dict[str, Any]]:
        """The file's versions, newest first (spec 11.3): each `{version, written_at, note, rows}` — `version`
        (0 is the full write, *k* the file after *k* appends), `written_at` (a timezone-aware `datetime`), `note`
        (the version's note, or `None`) and `rows` (a list of `{"table", "rows"}`, each table's live row count).
        Open an earlier version with `jazmin.open(..., as_of=k)`. For an access-controlled file this needs the owner
        key."""
    @property
    def encrypted(self) -> bool: ...
    @property
    def kdf_iterations(self) -> Optional[int]:
        """The PBKDF2 rounds of a file encrypted with a password (spec 7.2); `None` for any other file."""
    @property
    def sorted_by(self) -> list[str]: ...
    @property
    def sort(self) -> list[dict[str, Any]]:
        """The order when it compares text in other ways (spec 6.7): each key `{column, nocase, natural}`, with the
        flags that are true. Empty when the order is `sorted_by`'s, which then holds the keys before the first that is
        not plain."""
    @property
    def indexes(self) -> list[dict[str, str]]: ...
    @property
    def reader_features(self) -> list[str]: ...
    @property
    def writer_features(self) -> list[str]: ...
    @property
    def closed(self) -> bool: ...
    def table(self, name: Optional[str] = None) -> "Reader": ...
    def changed(self) -> bool:
        """Whether the file at this reader's path is no longer the version it opened (spec 11.2): an append, or an
        `update`/`compact`/key rotation that replaced it, or a copy put in its place. A file that is gone counts as
        changed; an unfinished append does not. A reader opened from bytes raises `JazminValidationError`."""
    def refresh(self) -> "Reader":
        """This reader when the file is unchanged (see `changed`); otherwise a new reader of the new version, opened
        from the same path with the same options and reading the same table. The old reader keeps its version until it
        is closed. A refresh that cannot open the new version raises what `open` would and leaves this reader working.
        A reader opened from bytes raises `JazminValidationError`."""
    def rows(
        self,
        *,
        select: Optional[Sequence[str]] = None,
        offset: int = 0,
        limit: Optional[int] = None,
        reverse: bool = False,
        masked: str = "raw",
        reveal_masked: Union[bool, Sequence[str], None] = None,
    ) -> Rows: ...
    def find(
        self,
        filter: Optional[_Filter] = None,
        *,
        select: Optional[Sequence[str]] = None,
        offset: int = 0,
        limit: Optional[int] = None,
        reverse: bool = False,
        masked: str = "raw",
        reveal_masked: Union[bool, Sequence[str], None] = None,
    ) -> Rows: ...
    def masked_view(self, select: Optional[Sequence[str]] = None, reveal: Union[bool, Sequence[str], None] = None) -> Optional[dict[str, Any]]:
        """The table with each masked column as one column, as viewers show it: `{'columns': [...], 'select': [...]}`,
        or None when the key was granted none of the table's masked columns. `find` and `rows` give its rows with
        `masked='merge'`."""
    def count(self, filter: Optional[_Filter] = None) -> int: ...
    def get(self, row: int) -> _Row: ...
    def verify(self, *, quick: bool = False) -> dict[str, Any]: ...
    def to_json(self, shape: Union[dict[str, Any], str], *, filter: Optional[_Filter] = None, pretty: bool = False) -> str: ...
    def to_xml(self, shape: Union[dict[str, Any], str], *, filter: Optional[_Filter] = None, root: str = "export") -> str: ...
    def shape_schema(self, shape: Union[dict[str, Any], str]) -> dict[str, Any]: ...
    def json_schema(self) -> dict[str, Any]: ...
    @overload
    def to_csv(
        self,
        path: None = None,
        *,
        filter: Optional[_Filter] = None,
        select: Optional[Sequence[str]] = None,
        offset: int = 0,
        limit: Optional[int] = None,
        reverse: bool = False,
        delimiter: str = ",",
        newline: str = "\r\n",
        masked: str = "merge",
        reveal_masked: Union[bool, Sequence[str], None] = None,
    ) -> str: ...
    @overload
    def to_csv(
        self,
        path: Union[str, "os.PathLike[str]"],
        *,
        filter: Optional[_Filter] = None,
        select: Optional[Sequence[str]] = None,
        offset: int = 0,
        limit: Optional[int] = None,
        reverse: bool = False,
        delimiter: str = ",",
        newline: str = "\r\n",
        masked: str = "merge",
        reveal_masked: Union[bool, Sequence[str], None] = None,
    ) -> int: ...
    @property
    def shapes(self) -> list[dict[str, Any]]: ...
    @property
    def package(self) -> Optional[dict[str, Any]]: ...
    @property
    def files(self) -> list[dict[str, Any]]: ...
    @property
    def locks(self) -> list[dict[str, Any]]: ...
    @property
    def access(self) -> Optional[dict[str, Any]]: ...
    @property
    def masked(self) -> list[dict[str, Any]]: ...
    def unlock(self, lock: str, *, password: Optional[str] = None, unlock_token: Optional[str] = None) -> None: ...
    def read_file(self, path: str) -> bytes: ...
    def read_file_range(self, path: str, start: int = 0, end: Optional[int] = None) -> bytes: ...
    def open_file(self, path: str) -> Iterator[bytes]: ...
    def to_columns(
        self,
        filter: Optional[_Filter] = None,
        *,
        select: Optional[Sequence[str]] = None,
        offset: int = 0,
        limit: Optional[int] = None,
        reverse: bool = False,
        masked: str = "raw",
        reveal_masked: Union[bool, Sequence[str], None] = None,
    ) -> dict[str, list[Any]]:
        """The rows of a query as a dict of lists, one for each column. With `masked='merge'` each masked column is
        one column, as viewers show it (see `masked_view`), and `reveal_masked` says which unlocked ones give their
        values. `to_arrow_ipc`, `to_arrow` and `to_pandas` take the same two."""
    def to_arrow_ipc(
        self,
        filter: Optional[_Filter] = None,
        *,
        select: Optional[Sequence[str]] = None,
        offset: int = 0,
        limit: Optional[int] = None,
        reverse: bool = False,
        masked: str = "raw",
        reveal_masked: Union[bool, Sequence[str], None] = None,
    ) -> bytes: ...
    def get_rows(self, *, start: int, count: int) -> bytes:
        """A positioned window of live rows as one Arrow IPC stream: the `count` live rows beginning at the
        `start`-th live row. A convenience matching the other bindings (`arrow_rows`, `GetRows`, `getRows`,
        `jazmin_get_rows`), exactly `to_arrow_ipc(offset=start, limit=count)`. The positions are logical (live
        rows), as a query's `offset`/`limit` are, so deleted rows are skipped - unlike `get`, which takes a stored
        row number. A `start` at or past the live row count gives an empty stream; `count` is clamped to the live
        rows from `start` on, so an overrun never errors."""
    def to_arrow(
        self,
        filter: Optional[_Filter] = None,
        *,
        select: Optional[Sequence[str]] = None,
        offset: int = 0,
        limit: Optional[int] = None,
        reverse: bool = False,
        masked: str = "raw",
        reveal_masked: Union[bool, Sequence[str], None] = None,
    ) -> Any: ...
    def to_pandas(
        self,
        filter: Optional[_Filter] = None,
        *,
        select: Optional[Sequence[str]] = None,
        offset: int = 0,
        limit: Optional[int] = None,
        reverse: bool = False,
        masked: str = "raw",
        reveal_masked: Union[bool, Sequence[str], None] = None,
    ) -> Any: ...
    def close(self) -> None: ...
    def __iter__(self) -> Rows: ...
    def __len__(self) -> int: ...
    def __enter__(self) -> "Reader": ...
    def __exit__(self, *_error: object) -> None: ...

@final
class ReaderCache:
    """A cache of open readers (the Rust core's reader cache): a server that keeps one file per tenant keeps the
    readers open across requests instead of opening a file each time. One per process; `open` leases a reader."""

    def __init__(self, max: int = 100) -> None:
        """A cache keeping at most `max` readers open (the least recently used dropped first); `max` below 1 is
        refused with `JazminValidationError`."""
    def open(
        self,
        path: Union[str, "os.PathLike[str]"],
        *,
        key: Optional[str] = None,
        password: Optional[str] = None,
        table: Optional[str] = None,
        unlock_token: Optional[str] = None,
        now: Optional[datetime] = None,
        access_state: Union[str, "os.PathLike[str]", Literal[False], None] = None,
    ) -> "ReaderLease":
        """Leases a reader of the file at `path`, opened as `open` opens it (the same arguments). On a cache hit the
        reader is checked and refreshed if its file changed; on a miss the file is opened and cached. A key that
        cannot open the file raises what `open` would. Use as a context manager: `with cache.open(path) as reader:`.
        The cache opens files by path, not from bytes."""
    def clear(self) -> None:
        """Drops every reader the cache holds; one a lease still holds is dropped when its lease is released. The
        cache stays usable."""
    def close(self) -> None:
        """Drops every reader and refuses later `open`s. A lease still open goes on working and is released on its
        own."""
    @property
    def max(self) -> int:
        """The most readers the cache keeps open."""
    def __len__(self) -> int:
        """The number of readers the cache holds now."""

@final
class ReaderLease:
    """A reader leased from a `ReaderCache`, used as a context manager (`with cache.open(...) as reader:`). Leaving
    the block, or calling `release`, returns the reader to the cache for the next request."""

    @property
    def reader(self) -> Reader:
        """The leased reader, for the read methods. Valid until the lease is released; do not use it afterwards."""
    def release(self) -> None:
        """Returns the reader to the cache for the next request. Called again, or after `__exit__`, does nothing."""
    def __enter__(self) -> Reader: ...
    def __exit__(self, *_error: object) -> None: ...

@final
class Writer:
    """Writes a file of one table, a row at a time, with one chunk of rows in memory.

    `file` is the path of the file to make (one that is there is replaced). `columns` is a list of dicts, as
    `Reader.columns` gives them: `name`, `type` (bool, int, float, decimal, string, datetime, binary, json, list or
    object), and when wanted `nullable` (True when left out), `description` and `attributes`; a list has its `item`
    (a column) and an object its `fields` (a list of columns). A list's value is a list or tuple; an object's a dict. `metadata` is a dict kept in the
    file. `codec` is "deflate" or "none"; `level` is 0 (fastest) to 10 (smallest).

    `indexes` is a list of the table's indexes, as `Reader.indexes` gives them: each a dict with `column` and `kind`
    ("sorted" or "trigram"), or the pair `(column, kind)`. They are built in memory while the rows are written.
    `sorted_by` is a list of the names of the columns the rows come sorted by, nulls first: a row that is out of
    that order is refused.
    A key may be a dict `{column, nocase, natural}` instead (spec 6.7): a string column sorted ignoring case and
    accents (`nocase`), with the numbers inside it by value (`natural`), or both.

    For a file of several tables give `tables` in place of `columns`: a list of dicts, each with the table's `name`
    and `columns`, and when wanted its own `indexes` and `sorted_by`. Rows go to the first table until
    `start_table` starts another.

    With `key` (`jzk1-...`, from `generate_key` or the other libraries) or `password` the file is encrypted:
    every part of it, so that nothing is read without the key or the password. One of the two, not both. A password
    is made into the key in `kdf_iterations` rounds (1,000 to 10,000,000): more rounds make each guess slower, and
    opening the file too. A key that is lost cannot be made again.

    With `access` the file is shared with access keys: `key` is its owner key, which reads everything, and each
    access key reads the rows and columns of its grant. `access` is a dict with, each when wanted, `partition_by`
    (the string or int column whose value says which partition a row is in), `column_groups` (a dict of lists of
    column names by group name) and `grants`: a list of dicts with `key` (`jza1-...`, from `generate_access_key`),
    `rows` ("*" or a list of partitions), `columns` ("*" or a list of column groups, "*" being the columns in no
    group; say both: a grant that leaves out its rows or its columns opens all of them, with a FutureWarning, and
    the next major version refuses it), `files` ("*" or a list of file groups whose stored files and saved shapes the key sees, besides the
    group "*" and those named as its partitions), `label`, `expires` (a datetime with a time zone: the key opens the file until then; a grant
    whose time has passed is left out), `unlock_token` (`jzu1-...`, from `generate_unlock_token`: the key then
    opens the file only together with the token) and `edit`, a limit on what the key may send back (spec 7.9.1):
    `{"columns": [...], "add": False, "delete": False}`, each member when wanted, which can only narrow the
    package's `edit`. With `tables`, each table has its own `partition_by` and `column_groups`. Give the rows a
    partition at a time: each change of partition starts a chunk. Rows that come with their partitions mixed are
    stored grouped by partition with `regroup=True`, in the order the JavaScript and .NET libraries' `regroup`
    keeps (a table sorted by anything but its partition column first is refused).

    `compact_indexes=True` writes the sorted indexes with their keys as differences (spec 8.1): much smaller on whole
    numbers, dates and texts that start alike. Readers before JAZMIN 1.2 refuse the file.

    `progress` is called with a dict as the file is written: `stage` is `'write'` (after each chunk of rows, with
    `done` the rows written so far, of all tables, and `total` None) or `'indexes'` (after each of a table's
    indexes, with `done` and `total`). An exception it raises stops the writing and is raised by the call that was
    writing; so does Ctrl+C, between two chunks. It must not use the writer.

    In a shared file, `locks` are the locks of its stored files and masked columns: dicts with `id`, and
    `password`, `unlock_token` (`jzf1-...`, from `generate_file_unlock_token`) or both, and when wanted
    `iterations` and `key_service`. A column's `mask` (a dict with `lock`, and when wanted `show` and `rows`)
    masks it: a key granted its group `mask.<column>` sees what `show` makes (`"none"`, `{"last": n}`,
    `{"first": n, "last": n}`, `{"keep_format": True, "last": n}` or `{"column": name}`) until it opens the lock.

    Use it in a `with` block: the file is finished when the block ends, and removed if the block fails."""

    def __init__(
        self,
        file: Union[str, "os.PathLike[str]"],
        columns: Optional[Iterable[_Column]] = None,
        *,
        metadata: Optional[dict[str, Any]] = None,
        note: Optional[str] = None,
        chunk_rows: int = 4096,
        chunk_bytes: int = 1_048_576,
        codec: Literal["deflate", "none"] = "deflate",
        level: int = 6,
        indexes: Optional[Iterable[Union[dict[str, str], tuple[str, str]]]] = None,
        sorted_by: Optional[Iterable[Union[str, dict[str, Any]]]] = None,
        tables: Optional[Iterable[dict[str, Any]]] = None,
        key: Optional[str] = None,
        password: Optional[str] = None,
        kdf_iterations: int = 600_000,
        access: Optional[dict[str, Any]] = None,
        package: Optional[dict[str, Any]] = None,
        shapes: Optional[Iterable[dict[str, Any]]] = None,
        locks: Optional[Iterable[dict[str, Any]]] = None,
        links: Optional[Iterable[dict[str, Any]]] = None,
        regroup: bool = False,
        compact_indexes: bool = False,
        progress: Optional[Callable[[dict[str, Any]], object]] = None,
    ) -> None: ...
    @property
    def table(self) -> str:
        """The name of the table rows go to: empty in a file of one table."""
    def start_table(self, name: str) -> None:
        """Starts another of the tables the writer was given: rows written from now on go to it. Tables are written
        in any order, each once; one that is never started is written with no rows."""
    @property
    def columns(self) -> list[_Column]: ...
    @property
    def row_count(self) -> int: ...
    @property
    def closed(self) -> bool: ...
    def write_row(self, row: _RowToWrite) -> None:
        """Writes one row: a dict by the columns' names (a name left out is null), or a list or tuple of values in
        the order of the columns. A row that is refused (JazminValidationError) is not written."""
    def write_rows(self, rows: Union[Iterable[_RowToWrite], _Table]) -> int:
        """Writes every row of an iterable, read a row at a time, and gives their number. In place of rows it takes
        a whole table: a pandas DataFrame, a pyarrow Table, RecordBatch or RecordBatchReader, or another that gives
        Arrow data, such as polars'. Its columns are found by name. Needs pyarrow (`pip install jazmin[arrow]`)."""
    def add_file(
        self,
        path: str,
        content: Union[bytes, bytearray, str, None] = None,
        *,
        file: Union[str, "os.PathLike[str]", None] = None,
        type: Optional[str] = None,
        groups: Optional[Iterable[str]] = None,
        actions: Optional[dict[str, Union[bool, dict[str, Any]]]] = None,
        group_actions: Optional[dict[str, dict[str, Union[bool, dict[str, Any]]]]] = None,
        page: Optional[dict[str, Any]] = None,
        lock: Optional[str] = None,
    ) -> None:
        """Stores a file in the file being written (an embedded file) under `path`, a relative path with `/`
        between its parts. Its bytes are `content` (text is stored as UTF-8), or those of `file`, the path of a
        file on disk, which is read a block at a time. `type` is its media type (else from the path's extension)
        and `actions` what viewers may do with it, for example `{"save": False}`; its `"pdf"` may be page settings
        for the file's PDFs, such as `{"format": "A4", "landscape": True}`. For a shared (access-controlled) file,
        `group_actions` gives some of the file's groups their own actions in place of `actions`, a dict of each
        group's actions by its name (for example `{"hr": {"save": True}, "staff": {"save": False}}`), and `page`
        makes the file a page of the document only its groups' keys know of, a dict `{"title", "online", "table",
        "pdf", "actions", "order"}`; both are refused on a file that is not shared. The same bytes under several
        paths are stored once. `lock` is the id of one of the writer's `locks`: a key reads the file once it has
        opened that lock. What is refused (JazminValidationError) is not stored."""
    def finish(self) -> None:
        """Finishes the file. A file that was not finished is not a JAZMIN file."""
    def abort(self) -> None:
        """Gives the file up: it is closed and removed. A finished file stays."""
    def __enter__(self) -> "Writer": ...
    def __exit__(self, error_type: object, error: object, traceback: object) -> bool: ...

def write(
    file: Union[str, "os.PathLike[str]"],
    columns: Optional[Iterable[_Column]] = None,
    rows: Union[Iterable[_RowToWrite], _Table, dict[str, Union[Iterable[_RowToWrite], _Table]], None] = None,
    *,
    metadata: Optional[dict[str, Any]] = None,
    note: Optional[str] = None,
    chunk_rows: int = 4096,
    chunk_bytes: int = 1_048_576,
    codec: Literal["deflate", "none"] = "deflate",
    level: int = 6,
    indexes: Optional[Iterable[Union[dict[str, str], tuple[str, str]]]] = None,
    sorted_by: Optional[Iterable[Union[str, dict[str, Any]]]] = None,
    tables: Optional[Iterable[dict[str, Any]]] = None,
    key: Optional[str] = None,
    password: Optional[str] = None,
    kdf_iterations: int = 600_000,
    access: Optional[dict[str, Any]] = None,
    files: Optional[Iterable[dict[str, Any]]] = None,
    package: Optional[dict[str, Any]] = None,
    shapes: Optional[Iterable[dict[str, Any]]] = None,
    locks: Optional[Iterable[dict[str, Any]]] = None,
    links: Optional[Iterable[dict[str, Any]]] = None,
    regroup: bool = False,
    compact_indexes: bool = False,
    progress: Optional[Callable[[dict[str, Any]], object]] = None,
) -> int:
    """Writes a file from an iterable of rows, and gives their number. The arguments are those of `Writer`, and
    `files`: the files to store in it, each a dict with its `path`, its `content` or `file`, and when wanted its
    `type`, `groups`, `actions`, `group_actions`, `page` and `lock`, as `Writer.add_file` takes them. `shapes` are export shapes
    the file keeps by name, each a dict as `Reader.shapes` gives it (`name`, `shape`, and when wanted `description`,
    `default`, `table`, `groups`), checked against the tables before anything is written. `links` declares links
    between the tables (spec 6.6), each `{"name", "from": {"table", "columns"}, "to": {"table", "columns"}}`,
    checked against them; kept in the metadata as `jazmin.links` (`[]` removes the metadata's). With
    `tables`, `rows` is a dict of each table's rows by its name: a table left out is written with no rows. If a
    row is refused, or the rows fail, no file is left. `rows` may be a whole table, as `Writer.write_rows` takes it:
    `columns` may then be left out, and are the table's own. The file is flushed to storage before the call returns."""

class _Appended(TypedDict):
    row_count: int
    inserted: int
    updated: int
    deleted: int
    append_count: int
    deleted_row_count: int
    expired_grants_removed: int

def append(
    file: Union[str, "os.PathLike[str]"],
    *,
    insert: Union[Iterable[_RowToWrite], _Table, None] = None,
    upsert: Union[Iterable[_RowToWrite], _Table, None] = None,
    key_columns: Optional[Iterable[str]] = None,
    delete: Optional[_Filter] = None,
    table: Optional[str] = None,
    metadata: Optional[dict[str, Any]] = None,
    note: Optional[str] = None,
    key: Optional[str] = None,
    password: Optional[str] = None,
    codec: Optional[Literal["deflate", "none"]] = None,
    level: Optional[int] = None,
    chunk_rows: Optional[int] = None,
    chunk_bytes: Optional[int] = None,
    columns: Optional[Iterable[_Column]] = None,
    add_files: Optional[Iterable[dict[str, Any]]] = None,
    remove_files: Optional[Iterable[str]] = None,
    grants: Optional[Iterable[dict[str, Any]]] = None,
    now: Optional[datetime] = None,
    progress: Optional[Callable[[dict[str, Any]], object]] = None,
) -> _Appended:
    """Appends to a table of a file without writing the file again (spec 11.2), and gives what was done:
    `row_count`, `inserted`, `updated`, `deleted`, `append_count`, `deleted_row_count` and `expired_grants_removed`.

    `insert` rows, then `upsert` rows, are added after the table's rows; an upserted row deletes the rows with
    the same values in `key_columns` (of several with one key, the last is kept). `delete` is a filter of the
    rows to delete. In a sorted table the rows are put in its order and must sort at or after its last row.
    `table` names the table (the first when not given). `metadata` is merged into the file's. A file with a key
    or a password needs it; the new rows are encrypted with the file's own keys.

    `<file>.lock` is held while it works: another writer at work makes it fail. If anything fails, the file is as
    it was. A file shared with access keys takes appends from its owner key only. Rows of a new
    partition open for the keys that are granted it, grants that have expired are left out, and the masks' own
    rules mask the new rows.

    `columns` gives lists and objects new fields (spec 5.4): the whole definition of each, as `write` takes it, with
    the new fields at the end of its objects; they must allow null, which the rows written before have in them.

    `add_files` stores files, each a dict as `write` takes them in `files`; one whose path is stored already takes its
    place, and bytes the file has already are not stored again. `remove_files` are the paths of stored files to remove:
    their bytes stay in the file until it is written again whole (`update`).

    `grants`, in a file shared with access keys, grants keys access or more of it, each a dict as `write` takes them in
    `access`, in place of the key's old grant; a key keeps its limit unless `edit` gives one, and an online
    key its unlock token. A grant that opens less than before, or with another token, is refused: the file keeps its
    secrets, so narrowing a grant, or revoking a key or a token, takes `update`.

    `now` sets the version's `modified` time (a `datetime` with a time zone) and makes the bytes reproducible; the
    current time when not given."""

class Transaction:
    """Several calls written by `commit` as one append (spec 11.2): all of them or none, with one pair of flushes to
    disk. `insert`, `upsert` and `delete` collect calls in memory; they are written in call order, and each call's
    delete and upsert see the file as the earlier calls leave it, so the file ends as running the calls one at a time
    — each its own `append` — would. A call that would see a row an earlier call adds (a delete matching it, an upsert
    with its key, or rows sorting before it in a sorted file) is refused at `commit`, naming the two calls; nothing is
    written. No lock or file handle is held until commit. A committed batch is byte-for-byte the file one `append`
    with the merged rows writes — transactions are an API layer, not a new kind of file.

    It is a context manager: a transaction still open when a `with` block ends is rolled back (commit is explicit)::

        with jazmin.begin_append("people.jzm", key_columns=["id"]) as tx:
            tx.insert([{"id": 10, "name": "Mo"}])
            tx.delete({"id": 3})
            tx.commit()
    """

    def insert(self, rows: Union[Iterable[_RowToWrite], _Table]) -> None:
        """Adds a call that inserts rows, after the rows the earlier calls add. The rows are checked against the
        file's columns at `commit`."""

    def upsert(self, rows: Union[Iterable[_RowToWrite], _Table]) -> None:
        """Adds a call that upserts rows by the `key_columns` given to `begin_append`: rows that replace the rows
        with the same key, or are added when there are none. Of several rows with one key in a call, the last is
        kept. Raises if `key_columns` was not given."""

    def delete(self, filter: _Filter) -> None:
        """Adds a call that deletes the rows a filter matches (spec 9)."""

    def commit(self) -> _Appended:
        """Writes the collected calls as one append and returns its result, as `append` does. If it fails — a bad
        value, a clash, or the file locked by another writer — the file is left byte-for-byte as it was; either way
        the transaction ends and refuses further calls."""

    def rollback(self) -> None:
        """Discards the collected calls: nothing was written. The transaction ends."""

    def __enter__(self) -> "Transaction": ...
    def __exit__(self, exc_type: object, exc: object, traceback: object) -> bool: ...
    def _commit_split(self) -> tuple[_Appended, int]: ...  # internal, for the group writer

def begin_append(
    file: Union[str, "os.PathLike[str]"],
    *,
    key_columns: Optional[Iterable[str]] = None,
    table: Optional[str] = None,
    metadata: Optional[dict[str, Any]] = None,
    key: Optional[str] = None,
    password: Optional[str] = None,
    codec: Optional[Literal["deflate", "none"]] = None,
    level: Optional[int] = None,
    chunk_rows: Optional[int] = None,
    chunk_bytes: Optional[int] = None,
    columns: Optional[Iterable[_Column]] = None,
    add_files: Optional[Iterable[dict[str, Any]]] = None,
    remove_files: Optional[Iterable[str]] = None,
    grants: Optional[Iterable[dict[str, Any]]] = None,
    now: Optional[datetime] = None,
) -> Transaction:
    """Starts a transaction on the file at `file`: the returned `Transaction` collects `insert`, `upsert` and
    `delete` calls in memory, and `commit()` writes them as one append (returning its result, as `append` does).
    Nothing is locked or opened until commit.

    The options are `append`'s that apply to the whole append (`key_columns`, `table`, `metadata`, `key`,
    `password`, `codec`, `level`, `chunk_rows`, `chunk_bytes`, `columns`, `add_files`, `remove_files`, `grants` and
    `now`), without `insert`, `upsert` and `delete`: those are given through the transaction's calls, and are refused
    here."""

class AppendWriter:
    """Many callers' changes merged into few appends (group commit), safe for concurrent callers. `insert`,
    `upsert` and `delete` each return a `concurrent.futures.Future` of the result of the append that wrote them
    (shared by the other calls in that batch), or fail with their own error. A background thread writes batches
    under the file lock (one per batch). `flush()` writes what is waiting and waits for it; `close()` flushes and
    refuses further calls. It is a context manager: leaving the block closes it. A merged batch is byte-for-byte a
    single `append()` of those calls (no new kind of file)."""

    def insert(self, rows: Union[Iterable[_RowToWrite], _Table]) -> "Future[_Appended]": ...
    def upsert(self, rows: Union[Iterable[_RowToWrite], _Table]) -> "Future[_Appended]": ...
    def delete(self, filter: _Filter) -> "Future[_Appended]": ...
    def flush(self) -> None: ...
    def close(self) -> None: ...
    def __enter__(self) -> "AppendWriter": ...
    def __exit__(self, exc_type: object, exc: object, traceback: object) -> bool: ...

def open_writer(
    path: Union[str, "os.PathLike[str]"],
    *,
    max_delay: float = 0.0,
    max_rows: int = 10_000,
    key_columns: Optional[Iterable[str]] = None,
    table: Optional[str] = None,
    key: Optional[str] = None,
    password: Optional[str] = None,
    codec: Optional[Literal["deflate", "none"]] = None,
    level: Optional[int] = None,
    chunk_rows: Optional[int] = None,
    chunk_bytes: Optional[int] = None,
    now: Optional[datetime] = None,
) -> AppendWriter:
    """Opens a group writer on the file at `path`: many callers' changes are merged into few appends by a
    background thread. `insert`, `upsert` and `delete` each return a `concurrent.futures.Future` of the result of the
    append that wrote them; `flush()` and `close()` wait for what is waiting.

    `max_delay` is how long (in **seconds** — the JavaScript and .NET writers take milliseconds) to wait for more
    calls before writing; 0 writes as soon as a call arrives. `max_rows` is the most rows an append holds. The other
    options are `append`'s that apply to every batch (`key_columns`, `table`, `key`, `password`, `codec`, `level`,
    `chunk_rows`, `chunk_bytes`, `now`); options that change the file as a whole (`metadata`, `grants`, `add_files`,
    `remove_files`, `columns`) are refused — use `append()` or `begin_append()` for those. A merged batch is
    byte-for-byte a single `append()` of those calls (no new kind of file)."""

class _Changes(TypedDict, total=False):
    update: Iterable[dict[str, Any]]
    add: Iterable[dict[str, Any]]
    delete: Iterable[dict[str, Any]]

def grant_access(
    file: Union[str, "os.PathLike[str]"],
    owner_key: str,
    access_key: str,
    *,
    rows: Union[Literal["*"], Iterable[Union[str, int]], None] = None,
    columns: Union[Literal["*"], Iterable[str], None] = None,
    label: Optional[str] = None,
    edit: Optional[dict[str, Any]] = None,
) -> _Updated:
    """Gives an access key access to a file shared with access keys, or changes what it has, as the file's owner:
    the file is written again, as by `update`. A key that has a grant keeps what is not given here (its rows,
    column groups, label, the time it expires, that it is an online key and its unlock token, its file groups and
    its limit); a key with no grant, or one whose time has passed, gets every row and column group unless told
    otherwise, with a FutureWarning when its rows or its columns are not given ("*" says all of them): the next
    major version refuses that. `edit` is the key's limit on what it may send back, as a grant takes it; `{}` for
    none."""

def revoke_access(file: Union[str, "os.PathLike[str]"], owner_key: str, access_key: str) -> _Updated:
    """Takes an access key's access to a file away, as the file's owner: the file is written again with secrets of
    its own, so the key opens nothing of the new version."""

def rotate_key(
    file: Union[str, "os.PathLike[str]"],
    *,
    key: Optional[str] = None,
    password: Optional[str] = None,
    new_key: Optional[str] = None,
    new_password: Optional[str] = None,
    kdf_iterations: Optional[int] = None,
) -> dict[str, int]:
    """Writes a file again under another key (`new_key`) or a password (`new_password`, made into its key in
    `kdf_iterations` rounds): only the new one opens the result. Gives `{'bytes': <the new size>}`."""

def inspect(file: Union[str, "os.PathLike[str]"]) -> dict[str, Any]:
    """What a file says of itself with no key: `file_id` (hexadecimal text), `version`, `encrypted`,
    `password_protected`, `access_controlled` and `appended`."""

def access_key_id(access_key: str) -> str:
    """The id of an access key (`jza1-...`), as hexadecimal text."""

def list_unlock_tokens(file: Union[str, "os.PathLike[str]"], owner_key: str) -> list[dict[str, Any]]:
    """The unlock tokens of a file's online keys: `key_id`, `label`, `expires` and `token` for each."""

def issue_unlock_token(
    file: Union[str, "os.PathLike[str]"], owner_key: str, access_key: str, *, now: Optional[datetime] = None
) -> str:
    """The unlock token (`jzu1-...`) of an online key, given as the key or its id. Raises JazminValidationError for
    a key with no grant and for an offline key, and JazminAccessExpiredError once the grant's time has passed."""

def access_key_of(file: Union[str, "os.PathLike[str]"], owner_key: str, access_key: str) -> str:
    """The access key a shared file grants, found by its id (or by the key itself)."""

def list_file_unlock_tokens(file: Union[str, "os.PathLike[str]"], owner_key: str) -> list[dict[str, Any]]:
    """The unlock tokens of a file's online locks: `lock_id`, `kind`, `key_service` and `token` for each."""

def issue_file_unlock_token(file: Union[str, "os.PathLike[str]"], owner_key: str, lock_id: str) -> str:
    """The unlock token (`jzf1-...`) of one online lock, for `reader.unlock(lock_id, unlock_token=...)`."""

def rotate_owner_key(file: Union[str, "os.PathLike[str]"], key: str, new_key: Optional[str] = None) -> dict[str, Any]:
    """Gives a file shared with access keys a new owner key (made when `new_key` is not given) and every grant a
    new access key, an online grant a new unlock token. Gives `{'owner_key': ..., 'access_keys': [...]}`, each of
    those a dict with `previous`, `key`, `label`, `online`, `expires` and `unlock_token`."""

class _Compacted(TypedDict):
    row_count: int
    bytes_before: int
    bytes_after: int
    expired_grants_removed: int

def compact(
    file: Union[str, "os.PathLike[str]"],
    *,
    key: Optional[str] = None,
    password: Optional[str] = None,
    progress: Optional[Callable[[dict[str, Any]], object]] = None,
    **options: Any,
) -> _Compacted:
    """Writes the file again in full (an `update` with no changes): what appends left behind is gone. Gives the
    rows of its table afterwards, the file's size before and after, and `expired_grants_removed` (how many grants
    were dropped because their time had passed; 0 in a file that is not shared with access keys). The other
    keywords are `update`'s for how the file is written: `codec`, `level`, `chunk_rows`, `chunk_bytes`, `indexes`,
    `sorted_by`, `compact_indexes`, and `regroup` (True stores each partition's rows together, as `write`'s
    `regroup`, merging the many small chunks that appends from many keys leave behind)."""

def from_csv(
    csv: Union[str, bytes, bytearray, memoryview],
    file: Union[str, "os.PathLike[str]"],
    *,
    columns: Optional[Iterable[_Column]] = None,
    infer_types: bool = True,
    delimiter: str = ",",
    **options: Any,
) -> int:
    """Makes the file `file` from CSV text (spec 10.2) and gives the number of rows. Without `columns` they are
    worked out from every record (`infer_types=False`: every column is text); with `columns` the header's names
    are found among them and each value is read as its column's type. Every other keyword is the `Writer`'s."""

def import_csv_file(
    path: Union[str, "os.PathLike[str]"],
    file: Union[str, "os.PathLike[str]"],
    *,
    columns: Optional[Iterable[_Column]] = None,
    infer_types: bool = True,
    delimiter: str = ",",
    **options: Any,
) -> int:
    """As `from_csv`, from the CSV file at `path` (UTF-8), read a block at a time: a file of any size."""

def write_changes(
    source: Reader,
    changes: _Changes,
    *,
    key: Optional[str] = None,
    password: Optional[str] = None,
) -> bytes:
    """A change file (its bytes) for changes to `source`, an open file whose document lets its rows change (the
    package's `edit`), as its viewer makes one (spec 7.9). Rows to update give the key and the columns that
    change, rows to add the key and the columns they set, rows to delete the key alone. They are checked as far as
    the sender can, and the values the sender saw are taken from `source`. A file with a key or a password gives
    it, and the change file is sealed with it. In a file shared with access keys, `source` is opened with the
    sender's access key: the change file is sealed with its submission key, and holds only what its limit allows."""

class _ChangedColumn(TypedDict):
    name: str
    before: Any
    wanted: Any
    now: Any

class _Conflict(TypedDict, total=False):
    op: str
    key: dict[str, Any]
    kind: Literal["changed", "exists", "missing"]
    columns: list[_ChangedColumn]

class _Refusal(TypedDict):
    op: str
    key: dict[str, Any]
    reason: str

class _Applied(TypedDict):
    sender: Optional[str]
    file_changed: bool
    updated: int
    added: int
    deleted: int
    conflicts: list[_Conflict]
    refused: list[_Refusal]

def apply_changes(
    file: Union[str, "os.PathLike[str]"],
    change: Union[bytes, bytearray],
    *,
    key: Optional[str] = None,
    password: Optional[str] = None,
    overwrite: bool = False,
    dry_run: bool = False,
    key_id: Optional[str] = None,
    received_at: Optional[datetime] = None,
) -> _Applied:
    """Applies a change file (its bytes) to `file`, as its document lets its rows change now (spec 7.9), and
    gives what was done. Changes to rows that changed since the sender's copy, added keys that are there and rows
    that are gone are held as `conflicts`; `overwrite` applies them too. Changes the document does not allow are
    `refused`. `dry_run` writes nothing. The changed rows are appended (spec 11.2). The file's key or password
    opens the change file too.

    A file shared with access keys takes its change files with its owner key: the sender is the grant whose
    submission key opens the change file (`key_id`, its access key id, names it when known), and its changes are
    refused outside its partitions, column groups and limit. A grant that expires takes a change file written and
    received (`received_at`, a `datetime` with a time zone; now when not given) at or before it expires. In a
    sorted table, changes to rows that do not sort at its end write the file again."""

class _Updated(TypedDict):
    row_count: int
    inserted: int
    updated: int
    deleted: int

class _UpdateResult(_Updated, total=False):
    tables: dict[str, _Updated]

def update(
    file: Union[str, "os.PathLike[str]"],
    *,
    insert: Union[Iterable[_RowToWrite], _Table, None] = None,
    upsert: Union[Iterable[_RowToWrite], _Table, None] = None,
    key_columns: Optional[Iterable[str]] = None,
    delete: Optional[_Filter] = None,
    set: Optional[dict[str, Any]] = None,
    where: Optional[_Filter] = None,
    tables: Optional[dict[str, dict[str, Any]]] = None,
    metadata: Optional[dict[str, Any]] = None,
    note: Optional[str] = None,
    grants: Optional[Iterable[dict[str, Any]]] = None,
    revoke: Optional[Sequence[str]] = None,
    key: Optional[str] = None,
    password: Optional[str] = None,
    codec: Optional[Literal["deflate", "none"]] = None,
    level: Optional[int] = None,
    chunk_rows: Optional[int] = None,
    chunk_bytes: Optional[int] = None,
    add_files: Optional[Iterable[dict[str, Any]]] = None,
    remove_files: Optional[Iterable[str]] = None,
    package: Optional[dict[str, Any]] = None,
    add_shapes: Optional[Iterable[dict[str, Any]]] = None,
    remove_shapes: Optional[Iterable[str]] = None,
    indexes: Optional[dict[str, Union[str, Iterable[str], None]]] = None,
    columns: Optional[Iterable[_Column]] = None,
    sorted_by: Optional[Iterable[Union[str, dict[str, Any]]]] = None,
    masks: Optional[dict[str, Optional[dict[str, Any]]]] = None,
    add_tables: Optional[Iterable[dict[str, Any]]] = None,
    remove_tables: Optional[Iterable[str]] = None,
    rename_tables: Optional[dict[str, str]] = None,
    links: Optional[Iterable[dict[str, Any]]] = None,
    locks: Optional[Iterable[dict[str, Any]]] = None,
    remove_locks: Optional[Iterable[str]] = None,
    compact_indexes: Optional[bool] = None,
    regroup: bool = False,
    progress: Optional[Callable[[dict[str, Any]], object]] = None,
) -> _UpdateResult:
    """Changes the rows and metadata of a file and writes it again in its place (spec 11.1), and gives what was
    done: `row_count`, `inserted`, `updated` and `deleted` of its first table, and with `tables` a dict of the
    same for each table named there.

    `insert` rows are added after the others (in a sorted table, at their place); `upsert` rows replace the row
    with the same values in `key_columns`, or are added; `delete` is a filter of the rows to delete; `set` is a
    dict of values set in the rows the filter `where` matches (`{}` for every row). Rows are dicts by the
    columns' names, or tuples, as `write` takes them. `tables` gives other tables' changes by name, each a dict
    of the same. `metadata` is merged into the file's. A file with a key or a password needs it, and is written
    again with it.

    In a file shared with access keys, opened with its owner key, `grants` is a list of grants as `write` takes them
    and `revoke` a list of access keys. A grant of a key that has one replaces it whole (`rows` and `columns` left out
    are every one, with a FutureWarning: say "*"), but for `edit`, which the key keeps unless it is given (`{}` for no limit). Keys not named keep
    their grants, an online key its unlock token; a grant that has expired is dropped. A revoked key opens nothing of
    the new version, and a copy of the old one as before.

    The new version is written beside the file and takes its place only when complete: if anything fails, the
    file is as it was. `<file>.lock` is held meanwhile: another writer at work makes it fail.
    Stored files, settings, saved shapes, locks and masked columns stay as they are, and a row
    added or changed is masked, or not, by its mask's rule.

    `add_files` stores files and `add_shapes` saves export shapes, each a dict as `write` takes them in `files` and
    `shapes`: one whose path or name is there already takes its place. `remove_files` are the paths of files to
    remove and `remove_shapes` the names of shapes. `package` is the document's settings, as `write` takes them, in
    place of the file's: all of them.

    `indexes` is a dict of the indexes a column has afterwards: `'sorted'`, `'trigram'`, a list of both, or None for
    none; columns not named keep theirs. `columns` gives lists and objects new fields (spec 5.4), as `append` takes
    them. `sorted_by` puts the rows in a new order, as `write` takes it, with `[]` for none: a large table is sorted
    through temporary files, encrypted.

    `add_tables` are new tables, each a dict as `write` takes them in `tables`, with its `rows`: any iterable, read
    as the table is written, so that the rows need not all be in memory. With `sorted_by` they may come in any order.
    `remove_tables` are the names of tables to leave out, and `rename_tables` a dict of new names by the name a table
    has (`''` for a file's single unnamed table). `tables` names them as they are now, and the result by their names
    afterwards. Saved shapes, links and the document's settings follow a new name, and a table they read is not
    removed. `links` are the links between the tables, as `write` takes them, in place of the file's (`[]` for none).

    `compact_indexes` is True or False to write the sorted indexes compact or not, as `write` takes it; without it they
    stay as the file has them. `regroup=True` stores each partition's rows together, as `write`'s `regroup`: a file
    shared with access keys, partitioned, with no sort order or one that starts with the partition column; it merges the
    many small chunks that appends from different keys leave behind.

    `progress` is called with a dict as the update goes: `stage` is `'sort'` (rows put in a new order), `'write'` (rows
    written, after each chunk) or `'indexes'` (a table's indexes built), with `done` and `total`. The total is the rows
    the file's tables had, or None when tables are added. An exception it raises stops the update, and so does Ctrl+C,
    with or without `progress`: the file is left as it was.

    `locks` adds locks or changes them, each a dict as `write` takes it: one with the id of a lock the file has takes its
    place, and its old password no longer opens the new version. `online=True` in it goes on with the unlock token the lock has,
    and `key_service=''` takes its service away. `remove_locks` are the ids of locks to remove: their files stay, unlocked.
    Locks not named stay as they are.

    `masks` masks columns of a file shared with access keys, or changes or takes away the masks they have: a dict of a
    mask, as a column takes it in `write`, by the column's name, or None for no mask. Every key that had the column gets
    it masked, or reads it again. Filters, `set` and `key_columns` name the column itself, and find its values in every
    row."""

class _PublisherIdentity(TypedDict):
    name: Optional[str]
    organization: Optional[str]
    registration: Optional[str]
    country: Optional[str]
    domain: Optional[str]
    kind: Optional[str]

class _StatusAnswer(TypedDict):
    answer: str
    nonce: str

class _PublisherResult(_PublisherIdentity):
    status: Literal["certified", "withdrawn", "superseded", "signed", "none", "invalid", "changed", "not-verified"]
    reason: Optional[str]
    code: Optional[str]
    document_kind: Optional[str]
    credential: Optional[str]
    signed_at: Optional[datetime]
    timestamp: Optional[datetime]
    cosigners: list[_PublisherIdentity]
    facts: Optional[dict[str, str]]
    facts_need_key: bool
    # The stored status answer: {"status": ..., "from": datetime or None} ("from" is a keyword, so no TypedDict).
    status_answer: Optional[dict[str, Any]]
    checked_at: Optional[datetime]

def verify_publisher(
    file: Union[str, "os.PathLike[str]", bytes, bytearray],
    *,
    key: Optional[str] = None,
    password: Optional[str] = None,
    revocation_list: Optional[str] = None,
    status_answer: Optional[_StatusAnswer] = None,
) -> _PublisherResult:
    """Verifies a file's publisher signature (spec 6.9.8): who published it, that it hasn't changed since, and the
    facts and code they signed. Trusts only the built-in roots; there are none yet, so until SmithSoft's
    certification service launches a signed file is `"signed"`, never `"certified"`. `key` or `password` only
    read the facts of an encrypted file. `revocation_list` is a list you hold; `status_answer` an online answer
    for your own nonce. Times are datetimes in UTC."""

def generate_key() -> str:
    """A new key for a file, as text: `jzk1-...`. Whoever has it reads the files written with it: keep it as a
    password is kept, and out of source files and command lines."""

def generate_access_key(owner_key: str) -> str:
    """A new access key of an owner key, as text: `jza1-...`. On its own it opens nothing: a file written with
    that owner key and a grant for it gives it rows and columns."""

def generate_file_unlock_token() -> str:
    """A new file unlock token, as text: `jzf1-...`. A lock written with it (`"unlock_token"`) is an online lock:
    whoever is given the token opens it (`reader.unlock(id, unlock_token=...)`). Keep it: a file written again
    with the same token is opened by the tokens already given out."""

def generate_unlock_token() -> str:
    """A new unlock token, as text: `jzu1-...`. A grant written with it (`"unlock_token"`) is an online grant: its
    key opens the file only together with the token (`jazmin.open(..., unlock_token=...)`). Keep it, and give it
    out to whoever may open the file."""

def open(
    file: Union[str, "os.PathLike[str]", bytes, bytearray],
    *,
    key: Optional[str] = None,
    password: Optional[str] = None,
    table: Optional[str] = None,
    unlock_token: Optional[str] = None,
    now: Optional[datetime] = None,
    access_state: Union[str, "os.PathLike[str]", Literal[False], None] = None,
    as_of: Optional[int] = None,
) -> Reader:
    """Opens a file by its path, or from its bytes, and one of its tables (the first without `table`).

    An online access key also needs `unlock_token` (`jzu1-...`), from the file owner's key service. `now` is the
    time a key that expires is checked against (a datetime with a time zone): the system clock when not given.
    A key that expires keeps a record of when it last opened the file; `access_state` is the folder for it (by
    default one of the user's own), or False to keep none.

    `as_of` opens an earlier version (spec 11.3): the version number from `reader.versions()` — 0 is the full
    write, *k* the file after *k* appends. A version past the newest is refused."""

class FileResponse:
    status: int
    headers: dict[str, str]
    def body(self) -> bytes: ...
    def chunks(self) -> Iterator[bytes]: ...

class _FileHandler(Protocol):
    def __call__(
        self,
        request_path: str,
        *,
        method: str = ...,
        range: Optional[str] = ...,
        if_none_match: Optional[str] = ...,
    ) -> FileResponse: ...

def document_policy(settings: Optional[dict[str, Any]] = None, *, self_origin: Optional[str] = None) -> str:
    """The Content-Security-Policy the JAZMIN viewer gives a package's document (spec 24.1): the package's allowed
    origins are its only network access. `settings` is the document's package (`reader.package`); `self_origin`
    names where its own files are served from. The same text as the JavaScript and .NET libraries."""

def file_handler(reader: Reader, *, origin: str = "'self'", sandbox: bool = True) -> _FileHandler:
    """Answers requests for `reader`'s embedded files by path, with no server, for request interception or your own
    server. Only files the key can see are served (404 otherwise); a file behind a lock the reader has not unlocked
    is 403. Pages and SVG get the document policy (and a sandbox, by default). One byte range per request."""

def serve_files(
    reader: Reader,
    *,
    prefix: str = "/",
    origin: Optional[str] = None,
    fallback: Optional[Callable[..., Any]] = None,
) -> Callable[..., Any]:
    """A WSGI application serving `reader`'s embedded files under `prefix`. Requests outside `prefix`, and 404s, go
    to `fallback` (another WSGI application) when given. The body is streamed a block at a time."""

def serve_files_asgi(
    reader: Reader,
    *,
    prefix: str = "/",
    origin: Optional[str] = None,
    fallback: Optional[Callable[..., Any]] = None,
) -> Callable[..., Any]:
    """An ASGI 3 application serving `reader`'s embedded files under `prefix`, each read run off the event loop.
    Requests outside `prefix`, and 404s, go to `fallback` (another ASGI application) when given."""

def portable_html(
    file: Union[str, "os.PathLike[str]", bytes, bytearray, memoryview],
    *,
    name: Optional[str] = None,
) -> str:
    """The web viewer as one HTML file with `file` inside, as the viewer's "Save as HTML" makes it: its styles and
    scripts inline (the bundled viewer assets) and the .jzm embedded as base64, which the viewer opens when the page
    loads. Opened from disk, offline, it shows the file as the viewer does and asks for its key; the file inside is
    the encrypted file as it is. `file` is a path or bytes; anything under 64 bytes or without the `JZM1` magic is
    refused. `name` names the file in the viewer (default: the path's file name, or `file.jzm`). The text is
    byte-for-byte the JavaScript library's `portableHtml` and the .NET library's `JazminFile.PortableHtml`."""

def portable_script(
    file: Union[str, "os.PathLike[str]", bytes, bytearray, memoryview],
    *,
    name: Optional[str] = None,
) -> str:
    """The .jzm as a script for a page opened from disk: it registers the file (as base64) in
    `globalThis.JazminScripts`, which the browser reader's `JazminBrowser.openScript()` opens. `file` is a path or
    bytes; anything under 64 bytes or without the `JZM1` magic is refused. `name` names the file (default: the path's
    file name, or `file.jzm`). The text is byte-for-byte the JavaScript and .NET libraries'."""

def render_pdf(
    file: Union[str, "os.PathLike[str]", bytes, bytearray, Reader],
    *,
    browser: Any,
    key: Optional[str] = None,
    password: Optional[str] = None,
    unlock_token: Optional[str] = None,
    table: Optional[str] = None,
    entry: Optional[str] = None,
    filter: Optional[dict[str, Any]] = None,
    table_filters: Optional[dict[str, Any]] = None,
    pdf_defaults: Optional[dict[str, Any]] = None,
    pdf: Optional[dict[str, Any]] = None,
    wait_for: str = "ready",
    timeout: int = 30000,
    on_ready: Optional[Callable[[dict[str, Any]], Any]] = None,
    on_download: Optional[Callable[[dict[str, Any]], Any]] = None,
) -> bytes:
    """Renders a file's document (its package entry page, or `entry`) to PDF in a Playwright browser (Chromium) you
    supply, as JavaScript's `renderPdf` does, and returns the PDF bytes. The page gets the viewer's `window.jazmin`
    API (`jazmin.mode` 'print'), answered from the file; only the package's files and its allowed origins are
    reachable. Resolves when the document calls `jazmin.ready()`, or with `wait_for='load'` when it has loaded.
    `file` is a path, bytes or an open `Reader`. `filter` limits the document to those rows; `table_filters`
    ({table: filter or None}) gives another table its own. Page settings, each over the ones before: A4 with
    backgrounds; `pdf_defaults`; the package's; the page's file's; the stored page's; the page's own; `pdf`."""

def render_image(
    file: Union[str, "os.PathLike[str]", bytes, bytearray, Reader],
    *,
    browser: Any,
    key: Optional[str] = None,
    password: Optional[str] = None,
    unlock_token: Optional[str] = None,
    table: Optional[str] = None,
    entry: Optional[str] = None,
    filter: Optional[dict[str, Any]] = None,
    table_filters: Optional[dict[str, Any]] = None,
    viewport: Optional[dict[str, int]] = None,
    image: Optional[dict[str, Any]] = None,
    wait_for: str = "ready",
    timeout: int = 30000,
    on_ready: Optional[Callable[[dict[str, Any]], Any]] = None,
    on_download: Optional[Callable[[dict[str, Any]], Any]] = None,
) -> bytes:
    """Renders a file's document to an image (PNG by default), as `render_pdf` renders it to PDF: the whole page at
    `viewport` ({'width', 'height'}; default 1200 x 800). `image` is the browser's screenshot options (`type`,
    `quality`, `full_page`, `scale`). Other arguments are `render_pdf`'s."""

def check_page_settings(settings: Any) -> dict[str, Any]:
    """Checks page settings as a writer checks `package.pdf` (`format`, `landscape`, `margin`, `scale`,
    `print_background`, `prefer_css_page_size`): a clean copy with only the settings a browser takes, or a
    `JazminValidationError`. For settings from an untrusted place (a page's `jazmin.savePdf`) before they reach a
    browser. The same check as JavaScript's `checkPageSettings`."""
