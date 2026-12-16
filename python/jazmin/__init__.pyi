import os
from collections.abc import Iterator, Sequence
from datetime import datetime
from typing import Any, Literal, Optional, Union, final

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
    "__version__",
    "open",
]

_Row = dict[str, Any]
_Filter = dict[str, Any]

class JazminError(Exception):
    """Any error of this library that is about a file or a request."""

class JazminFormatError(JazminError):
    """The file is not a JAZMIN file, or is damaged."""

class JazminKeyError(JazminError):
    """No key, the wrong key or password, or a key for a file that has none."""

class JazminUnlockRequiredError(JazminKeyError):
    """The key is an online key: it opens the file only with an unlock token from the owner's key service."""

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
    def encrypted(self) -> bool: ...
    @property
    def sorted_by(self) -> list[str]: ...
    @property
    def indexes(self) -> list[dict[str, str]]: ...
    @property
    def reader_features(self) -> list[str]: ...
    @property
    def writer_features(self) -> list[str]: ...
    @property
    def closed(self) -> bool: ...
    def table(self, name: Optional[str] = None) -> "Reader": ...
    def rows(self, *, select: Optional[Sequence[str]] = None, offset: int = 0, limit: Optional[int] = None, reverse: bool = False) -> Rows: ...
    def find(
        self, filter: Optional[_Filter] = None, *, select: Optional[Sequence[str]] = None, offset: int = 0, limit: Optional[int] = None, reverse: bool = False
    ) -> Rows: ...
    def count(self, filter: Optional[_Filter] = None) -> int: ...
    def get(self, row: int) -> _Row: ...
    def verify(self) -> dict[str, Any]: ...
    def to_json(self, shape: Union[dict[str, Any], str], *, filter: Optional[_Filter] = None, pretty: bool = False) -> str: ...
    def to_xml(self, shape: Union[dict[str, Any], str], *, filter: Optional[_Filter] = None, root: str = "export") -> str: ...
    @property
    def shapes(self) -> list[dict[str, Any]]: ...
    @property
    def package(self) -> Optional[dict[str, Any]]: ...
    @property
    def files(self) -> list[dict[str, Any]]: ...
    @property
    def locks(self) -> list[dict[str, Any]]: ...
    @property
    def masked(self) -> list[dict[str, Any]]: ...
    def unlock(self, lock: str, *, password: Optional[str] = None, unlock_token: Optional[str] = None) -> None: ...
    def read_file(self, path: str) -> bytes: ...
    def read_file_range(self, path: str, start: int = 0, end: Optional[int] = None) -> bytes: ...
    def to_columns(
        self, filter: Optional[_Filter] = None, *, select: Optional[Sequence[str]] = None, offset: int = 0, limit: Optional[int] = None, reverse: bool = False
    ) -> dict[str, list[Any]]: ...
    def to_arrow_ipc(
        self, filter: Optional[_Filter] = None, *, select: Optional[Sequence[str]] = None, offset: int = 0, limit: Optional[int] = None, reverse: bool = False
    ) -> bytes: ...
    def to_arrow(
        self, filter: Optional[_Filter] = None, *, select: Optional[Sequence[str]] = None, offset: int = 0, limit: Optional[int] = None, reverse: bool = False
    ) -> Any: ...
    def to_pandas(self, filter: Optional[_Filter] = None, *, select: Optional[Sequence[str]] = None, offset: int = 0, limit: Optional[int] = None, reverse: bool = False) -> Any: ...
    def close(self) -> None: ...
    def __iter__(self) -> Rows: ...
    def __len__(self) -> int: ...
    def __enter__(self) -> "Reader": ...
    def __exit__(self, *_error: object) -> None: ...

def open(
    file: Union[str, "os.PathLike[str]", bytes, bytearray],
    *,
    key: Optional[str] = None,
    password: Optional[str] = None,
    table: Optional[str] = None,
    unlock_token: Optional[str] = None,
    now: Optional[datetime] = None,
    access_state: Union[str, "os.PathLike[str]", Literal[False], None] = None,
) -> Reader:
    """Opens a file by its path, or from its bytes, and one of its tables (the first without `table`).

    An online access key also needs `unlock_token` (`jzu1-...`), from the file owner's key service. `now` is the
    time a key that expires is checked against (a datetime with a time zone): the system clock when not given.
    A key that expires keeps a record of when it last opened the file; `access_state` is the folder for it (by
    default one of the user's own), or False to keep none."""
