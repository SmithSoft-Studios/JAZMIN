"""Reads, writes and updates JAZMIN files: a compact, indexed, optionally encrypted file format for
tables of data.

    import jazmin

    with jazmin.open("customers.jzm") as reader:
        for row in reader.find({"country": "ZA", "name": {"icontains": "smith"}}):
            print(row["name"])

    jazmin.write("people.jzm", [{"name": "id", "type": "int"}, {"name": "name", "type": "string"}],
                 [{"id": 1, "name": "Thandi"}, {"id": 2, "name": None}])

    jazmin.update("people.jzm", insert=[{"id": 3, "name": "Sipho"}], delete={"id": 2})
    jazmin.append("people.jzm", insert=[{"id": 4, "name": "Lerato"}])

The work is done by the same Rust core as the other new languages (https://jazmin.smithsoft.co.za/).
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
    ReaderCache,
    ReaderLease,
    Rows,
    Transaction,
    Writer,
    __version__,
    append,
    apply_changes,
    begin_append,
    generate_access_key,
    generate_file_unlock_token,
    generate_key,
    generate_unlock_token,
    grant_access,
    open,
    revoke_access,
    rotate_key,
    rotate_owner_key,
    access_key_id,
    access_key_of,
    inspect,
    issue_file_unlock_token,
    issue_unlock_token,
    list_file_unlock_tokens,
    list_unlock_tokens,
    update,
    verify_publisher,
    write,
    write_changes,
)
from ._group_writer import AppendWriter, open_writer
from ._compact import compact
from ._csv import from_csv, import_csv_file
from ._json import from_json, import_json_file
from ._xml import from_xml, import_xml_file
from ._server import document_policy, file_handler, serve_files, serve_files_asgi
from ._portable import portable_html, portable_script
from ._render import check_page_settings, render_image, render_pdf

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
    "ReaderCache",
    "ReaderLease",
    "Rows",
    "Transaction",
    "AppendWriter",
    "Writer",
    "__version__",
    "append",
    "begin_append",
    "open_writer",
    "compact",
    "from_csv",
    "import_csv_file",
    "from_json",
    "import_json_file",
    "from_xml",
    "import_xml_file",
    "document_policy",
    "file_handler",
    "serve_files",
    "serve_files_asgi",
    "portable_html",
    "portable_script",
    "render_pdf",
    "render_image",
    "check_page_settings",
    "apply_changes",
    "generate_access_key",
    "generate_file_unlock_token",
    "generate_key",
    "generate_unlock_token",
    "grant_access",
    "open",
    "revoke_access",
    "rotate_key",
    "rotate_owner_key",
    "access_key_id",
    "access_key_of",
    "inspect",
    "issue_file_unlock_token",
    "issue_unlock_token",
    "list_file_unlock_tokens",
    "list_unlock_tokens",
    "update",
    "verify_publisher",
    "write",
    "write_changes",
]
