"""Reader for JAZMIN files: a compact, indexed, optionally encrypted file format for tables of data.

    import jazmin

    with jazmin.open("customers.jzm") as reader:
        for row in reader.find({"country": "ZA", "name": {"icontains": "smith"}}):
            print(row["name"])

The reading is done by the same Rust core as the other new languages (https://jazmin.smithsoft.co.za/).
"""

from ._core import (
    JazminAccessExpiredError,
    JazminFileLockedError,
    JazminError,
    JazminFormatError,
    JazminKeyError,
    JazminUnlockRequiredError,
    JazminUnsupportedError,
    JazminValidationError,
    Reader,
    Rows,
    __version__,
    open,
)

__all__ = [
    "JazminAccessExpiredError",
    "JazminFileLockedError",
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
