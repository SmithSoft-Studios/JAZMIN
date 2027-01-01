"""The conformance suite (spec/conformance) through the C interface: every reading level, the write level, the
CSV vectors and new keys for the fixtures, with each call made to the built library as a C program makes it. The rows are read from the Arrow streams by pyarrow, and
those to write are made by it, so it also shows that an Arrow library reads and makes them.

    cargo build --release --package jazmin-c --features test-roots
    python rust/jazmin-c/tests/conformance.py <the built library> [write]

With `write` only the write level runs. With JAZMIN_WRITTEN set to a folder, the files of the write level are kept in
its folder `c`, for the JavaScript and .NET libraries to read (spec/conformance/README.md, "Writing").

Needs pyarrow. The feature adds the one function for the suite's test certificates, which no header has.
"""

import base64
import ctypes
import hashlib
import json
import math
import os
import re
import shutil
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

import pyarrow as pa

SPEC = Path(__file__).resolve().parents[3] / "spec"
LEVELS = ["plain", "query", "encrypted", "shared", "files", "signed", "merged", "versions"]
KINDS = {
    1: "format",
    2: "key",
    3: "unlock-required",
    4: "access-expired",
    5: "file-locked",
    6: "validation",
    7: "unsupported",
    8: "io",
    99: "internal",
}
END = 2**64 - 1


class Buffer(ctypes.Structure):
    _fields_ = [("data", ctypes.c_void_p), ("len", ctypes.c_size_t), ("owner", ctypes.c_void_p)]


class Failed(Exception):
    def __init__(self, kind, message):
        super().__init__(message)
        self.kind = kind


lib = ctypes.CDLL(str(Path(sys.argv[1]).resolve()))
TEXT, POINTER, U64 = ctypes.c_char_p, ctypes.c_void_p, ctypes.c_uint64
OUT, ERROR = ctypes.POINTER(Buffer), ctypes.POINTER(ctypes.c_void_p)
# jazmin_progress: int (*)(void *ctx, const char *stage, uint64_t done, const uint64_t *total). Non-zero stops the write.
PROGRESS = ctypes.CFUNCTYPE(ctypes.c_int32, ctypes.c_void_p, ctypes.c_char_p, ctypes.c_uint64, ctypes.POINTER(ctypes.c_uint64))
for name, arguments in {
    "jazmin_open_path": [TEXT, TEXT, TEXT, TEXT, TEXT, ERROR],
    "jazmin_open_memory": [TEXT, ctypes.c_size_t, TEXT, TEXT, TEXT, TEXT, ERROR],
    "jazmin_describe": [POINTER, TEXT, OUT],
    "jazmin_query": [POINTER, TEXT, TEXT, ERROR],
    "jazmin_stream_next": [POINTER, OUT],
    "jazmin_count": [POINTER, TEXT, TEXT, ctypes.POINTER(U64)],
    "jazmin_get_row": [POINTER, TEXT, U64, OUT],
    "jazmin_export": [POINTER, TEXT, TEXT, TEXT, OUT],
    "jazmin_shape_schema": [POINTER, TEXT, OUT],
    "jazmin_saved_shape_schema": [POINTER, TEXT, OUT],
    "jazmin_json_schema": [POINTER, TEXT, OUT],
    "jazmin_read_file": [POINTER, TEXT, U64, U64, OUT],
    "jazmin_open_file": [POINTER, TEXT, ERROR],
    "jazmin_file_next": [POINTER, OUT],
    "jazmin_unlock": [POINTER, TEXT, TEXT, TEXT],
    "jazmin_reader_changed": [POINTER, ctypes.POINTER(ctypes.c_uint8)],
    "jazmin_reader_refresh": [POINTER, ERROR],
    "jazmin_reader_cache_new": [ctypes.c_size_t, ERROR],
    "jazmin_reader_cache_open": [POINTER, TEXT, TEXT, TEXT, TEXT, TEXT, ERROR],
    "jazmin_inspect": [TEXT, OUT],
    "jazmin_access_key_id": [TEXT, OUT],
    "jazmin_issue_unlock_token": [TEXT, TEXT, TEXT, TEXT, OUT],
    "jazmin_list_unlock_tokens": [TEXT, TEXT, POINTER, OUT],
    "jazmin_access_key_of": [TEXT, TEXT, TEXT, OUT],
    "jazmin_list_file_unlock_tokens": [TEXT, TEXT, POINTER, OUT],
    "jazmin_issue_file_unlock_token": [TEXT, TEXT, TEXT, OUT],
    "jazmin_verify": [POINTER, OUT],
    "jazmin_verify_quick": [POINTER, OUT],
    "jazmin_versions": [POINTER, OUT],
    "jazmin_test_verify_publisher": [TEXT, TEXT, TEXT, TEXT, OUT, ctypes.c_size_t, TEXT, ctypes.c_int64, OUT],
    "jazmin_create": [TEXT, TEXT, TEXT, POINTER, TEXT, ERROR],
    "jazmin_append": [TEXT, TEXT, TEXT, POINTER, TEXT, ERROR],
    "jazmin_update": [TEXT, TEXT, TEXT, POINTER, TEXT, ERROR],
    "jazmin_compact": [TEXT, TEXT, TEXT, TEXT, OUT],
    "jazmin_writer_rows": [POINTER, TEXT, TEXT, TEXT, ctypes.c_size_t],
    "jazmin_writer_on_progress": [POINTER, PROGRESS, POINTER],
    "jazmin_writer_finish": [POINTER, OUT],
    "jazmin_arrow_columns": [TEXT, ctypes.c_size_t, OUT],
    "jazmin_writer_file": [POINTER, TEXT, TEXT, ctypes.c_size_t, TEXT],
    "jazmin_secrets_set": [POINTER, TEXT, TEXT],
    "jazmin_write_changes": [POINTER, TEXT, TEXT, TEXT, OUT],
    "jazmin_apply_changes": [TEXT, TEXT, ctypes.c_size_t, TEXT, TEXT, TEXT, OUT],
    "jazmin_csv_columns": [TEXT, ctypes.c_size_t, TEXT, TEXT, OUT],
    "jazmin_writer_csv": [POINTER, TEXT, TEXT, TEXT, ctypes.c_size_t, TEXT],
    "jazmin_json_columns": [TEXT, ctypes.c_size_t, TEXT, TEXT, OUT],
    "jazmin_writer_json": [POINTER, TEXT, TEXT, TEXT, TEXT, ctypes.c_size_t],
    "jazmin_xml_columns": [TEXT, ctypes.c_size_t, TEXT, TEXT, OUT],
    "jazmin_writer_xml": [POINTER, TEXT, TEXT, TEXT, TEXT, ctypes.c_size_t],
    "jazmin_export_csv": [POINTER, TEXT, TEXT, TEXT, ERROR],
    "jazmin_secrets_get": [POINTER, TEXT, OUT],
    "jazmin_rotate_key": [TEXT, TEXT, TEXT, TEXT, TEXT, TEXT, OUT],
    "jazmin_rotate_owner_key": [TEXT, TEXT, TEXT, POINTER, OUT],
    "jazmin_generate": [TEXT, TEXT, OUT],
    "jazmin_begin_append": [TEXT, TEXT, TEXT, POINTER, TEXT, ERROR],
    "jazmin_transaction_rows": [POINTER, TEXT, TEXT, TEXT, ctypes.c_size_t],
    "jazmin_transaction_csv": [POINTER, TEXT, TEXT, TEXT, ctypes.c_size_t, TEXT],
    "jazmin_transaction_json": [POINTER, TEXT, TEXT, TEXT, TEXT, ctypes.c_size_t],
    "jazmin_transaction_xml": [POINTER, TEXT, TEXT, TEXT, TEXT, ctypes.c_size_t],
    "jazmin_transaction_delete": [POINTER, TEXT, TEXT],
    "jazmin_transaction_commit": [POINTER, OUT],
    "jazmin_transaction_rollback": [POINTER],
}.items():
    function = getattr(lib, name)
    function.argtypes, function.restype = [*arguments, ERROR], ctypes.c_int32
lib.jazmin_secrets_new.argtypes, lib.jazmin_secrets_new.restype = [ERROR, ERROR], ctypes.c_int32
lib.jazmin_reader_cache_lease_reader.argtypes, lib.jazmin_reader_cache_lease_reader.restype = [POINTER], POINTER
for name in [
    "jazmin_error_free", "jazmin_reader_free", "jazmin_stream_free", "jazmin_file_free", "jazmin_writer_free",
    "jazmin_secrets_free", "jazmin_reader_cache_lease_free", "jazmin_reader_cache_clear", "jazmin_reader_cache_free",
    "jazmin_transaction_free",
]:
    getattr(lib, name).argtypes, getattr(lib, name).restype = [POINTER], None
lib.jazmin_buffer_free.argtypes, lib.jazmin_buffer_free.restype = [OUT], None
lib.jazmin_error_message.argtypes, lib.jazmin_error_message.restype = [POINTER], TEXT


def call(function, *arguments):
    error = ctypes.c_void_p()
    status = function(*arguments, ctypes.byref(error))
    if status:
        message = lib.jazmin_error_message(error).decode("utf-8")
        lib.jazmin_error_free(error)
        raise Failed(KINDS[status], message)


def given(function, *arguments):
    """The bytes a function gives, which are then freed."""
    out = Buffer()
    call(function, *arguments, ctypes.byref(out))
    data = ctypes.string_at(out.data, out.len) if out.data else b""
    lib.jazmin_buffer_free(ctypes.byref(out))
    return data


def text(value):
    return None if value is None else value.encode("utf-8")


def as_json(value):
    return None if value is None else json.dumps(value).encode("utf-8")


def stored_bytes(content):
    """A stored file's bytes (spec 6.8): its text as UTF-8, its base64, or a unit repeated to a size."""
    if "text" in content:
        return content["text"].encode("utf-8")
    if "base64" in content:
        return base64.b64decode(content["base64"])
    unit, size = base64.b64decode(content["repeat"]), content["size"]
    return (unit * (size // len(unit) + 1))[:size]


def milliseconds(moment):
    return (datetime.strptime(moment, "%Y-%m-%dT%H:%M:%S.%f%z") - EPOCH) // timedelta(milliseconds=1)


EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)


class Reader:
    def __init__(self, path, options, from_memory):
        self.handle = ctypes.c_void_p()
        members = {"accessState": False}  # the suite only reads: no record of a key's last use (README, "The clock")
        if "now" in options:
            members["now"] = milliseconds(options["now"])
        if "asOf" in options:  # open the file as of an earlier version (spec 11.3)
            members["asOf"] = options["asOf"]
        secrets = [text(options.get(name)) for name in ("key", "password", "unlockToken")]
        rest = [*secrets, as_json(members), ctypes.byref(self.handle)]
        if from_memory:
            data = path.read_bytes()
            call(lib.jazmin_open_memory, data, len(data), *rest)
        else:
            call(lib.jazmin_open_path, text(str(path)), *rest)

    def __enter__(self):
        return self

    def __exit__(self, *_error):
        lib.jazmin_reader_free(self.handle)

    def describe(self, what):
        return json.loads(given(lib.jazmin_describe, self.handle, text(what)))

    def table(self, name):
        """A table's description. Asking for its rows first: the library says that there is no such table, not this runner."""
        call(lib.jazmin_count, self.handle, text(name), None, ctypes.byref(U64()))
        tables = self.describe("file")["tables"]
        return tables[0] if name is None else next(t for t in tables if t["name"] == name)

    def rows(self, table, query):
        return self.canonical(table, self.stream(table, query))

    def merged(self, table, query):
        """The table with each masked column as one column (spec 7.6.8): its columns, which the stream's schema
        says, and its rows."""
        stream = self.stream(table, {**query, "masked": "merge"})
        columns = json.loads(given(lib.jazmin_arrow_columns, stream, len(stream)))
        return {"columns": [{"name": c["name"], "type": c["type"]} for c in columns], "rows": self.canonical(table, stream, columns)}

    def stream(self, table, query):
        """The rows of a query as a whole Arrow IPC stream, read a piece at a time."""
        stream = ctypes.c_void_p()
        call(lib.jazmin_query, self.handle, text(table), as_json(query), ctypes.byref(stream))
        try:
            pieces = list(iter(lambda: given(lib.jazmin_stream_next, stream), b""))
            assert given(lib.jazmin_stream_next, stream) == b"", "nothing after the end"
        finally:
            lib.jazmin_stream_free(stream)
        assert len(pieces) >= 2, "a schema and an end"
        return b"".join(pieces)

    def csv(self, table=None, query=None, options=None):
        """The rows of a query as CSV text, and how many pieces it came in."""
        stream = ctypes.c_void_p()
        call(lib.jazmin_export_csv, self.handle, text(table), as_json(query), as_json(options), ctypes.byref(stream))
        try:
            pieces = list(iter(lambda: given(lib.jazmin_stream_next, stream), b""))
            assert given(lib.jazmin_stream_next, stream) == b"", "nothing after the end"
        finally:
            lib.jazmin_stream_free(stream)
        return b"".join(pieces).decode("utf-8"), len(pieces)

    def canonical(self, table, stream, columns=None):
        """The rows of an Arrow stream as the suite writes them (README, "Values"). `columns`: the stream's own,
        when they are not the table's."""
        read = pa.ipc.open_stream(stream).read_all()
        read.validate(full=True)
        columns = {column["name"]: column for column in (self.table(table)["columns"] if columns is None else columns)}
        names = read.column_names
        cells = [[cell(columns[name], value) for value in read.column(i)] for i, name in enumerate(names)]
        return [dict(zip(names, row)) for row in zip(*cells)] if names else []


def moment_text(ms):
    moment = EPOCH + timedelta(milliseconds=ms)
    return moment.strftime("%Y-%m-%dT%H:%M:%S.") + f"{moment.microsecond // 1000:03d}Z"


def cell(column, scalar):
    if not scalar.is_valid:
        return None
    kind = column["type"]
    if kind == "datetime":
        assert scalar.type == pa.timestamp("ms", tz="UTC"), scalar.type
        return moment_text(scalar.value)
    if kind == "list":
        return [cell(column["item"], item) for item in scalar.values]
    if kind == "object":
        return {field["name"]: cell(field, scalar[i]) for i, field in enumerate(column["fields"])}
    if kind == "json":  # the extension type arrow.json, or its text where pyarrow does not know it
        return json.loads(scalar.as_py())
    value = scalar.as_py()
    if kind == "int":
        assert scalar.type == pa.int64(), scalar.type
        return str(value)
    if kind == "float":
        if math.isnan(value):
            return "NaN"
        if math.isinf(value):
            return "Infinity" if value > 0 else "-Infinity"
        return value
    if kind == "binary":
        return base64.b64encode(value).decode("ascii")
    return value  # bool, string, and a decimal, which is its text


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def resolve(value):
    """Replaces {"$ref": "<file>#<pointer>"} by the value it stands for (RFC 6901)."""
    if isinstance(value, dict):
        if list(value) == ["$ref"]:
            file, _, pointer = value["$ref"].partition("#")
            found = read_json(SPEC / file)
            for token in pointer.split("/")[1:]:
                token = token.replace("~1", "/").replace("~0", "~")
                found = found[int(token)] if isinstance(found, list) else found[token]
            return found
        return {name: resolve(member) for name, member in value.items()}
    return [resolve(item) for item in value] if isinstance(value, list) else value


def column_of(column):
    out = {name: column[name] for name in ("name", "type", "nullable")}
    if "item" in column:
        out["item"] = column_of(column["item"])
    if "fields" in column:
        out["fields"] = [column_of(field) for field in column["fields"]]
    return out


def describe(reader, name):
    file = reader.describe("file")
    table = reader.table(name)
    sort = [{"column": k["column"], "nocase": k.get("nocase", False), "natural": k.get("natural", False)} for k in table.get("sort", [])]
    return {
        "tables": [t["name"] for t in file["tables"]],
        "table": table["name"],
        "columns": [column_of(column) for column in table["columns"]],
        "indexes": sorted(f"{index['column']}:{index['kind']}" for index in table["indexes"]),
        "sortedBy": table["sortedBy"],
        **({"sort": sort} if sort else {}),
        "rowCount": table["rowCount"],
        "metadata": file["metadata"],
        "readerFeatures": sorted(file["readerFeatures"]),
        "writerFeatures": sorted(file["writerFeatures"]),
        "encrypted": file["encrypted"],
        # The PBKDF2 rounds of a password file (spec 7.2); left out for any other file.
        **({"kdfIterations": file["kdfIterations"]} if "kdfIterations" in file else {}),
    }


def comparable_xml(xml):
    """XML text in the form cases compare (README, "The XML of a shape"): no declaration, no whitespace between
    elements, an empty element as a start tag and an end tag, and no character reference but the four escapes."""
    named = {"amp": "&", "lt": "<", "gt": ">", "quot": '"', "apos": "'"}

    def decode(match):
        entity = match.group(1)
        if entity[0] != "#":
            return named[entity]
        return chr(int(entity[2:], 16) if entity[1] == "x" else int(entity[1:]))

    def encode(part, attribute=False):
        # The text as an XML reader gives it (XML 1.0, 2.11 and 3.3.3): a line end as written is a line feed, and in
        # an attribute's value a tab and a line end as written are each a space. A character reference is not text
        # as written: a carriage return that is to come back is written as one.
        part = re.sub(r"\r\n|[\t\r\n]", " ", part) if attribute else part.replace("\r\n", "\n").replace("\r", "\n")
        part = re.sub(r"&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);", decode, part)
        return part.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace('"', "&quot;")

    out = []
    for token in re.findall(r'<\?[^>]*\?>|<[^>"]*(?:"[^"]*"[^>"]*)*>|[^<]+', xml):
        if token.startswith("<?"):
            continue
        if token[0] != "<":
            if token.strip(" \t\r\n"):
                out.append(encode(token))
        elif token[1] == "/":
            out.append("</" + token[2:-1].strip(" \t\r\n") + ">")
        else:
            empty = token.endswith("/>")
            inner = token[1 : -2 if empty else -1]
            name = re.match(r"[^ \t\r\n]+", inner).group(0)
            attributes = "".join(f' {n}="{encode(v, True)}"' for n, v in re.findall(r'[ \t\r\n]([^ \t\r\n=]+)[ \t\r\n]*=[ \t\r\n]*"([^"]*)"', inner))
            out.append(f"<{name}{attributes}>" + (f"</{name}>" if empty else ""))
    return "".join(out)


def verify_publisher(case, path):
    """`verify-publisher` (README, "Publisher signatures"), trusting the roots the case names."""
    action, secrets, options = case["do"], resolve(case.get("open", {})), {}
    if "revocationList" in action:
        options["revocationList"] = (SPEC / action["revocationList"]).read_text(encoding="utf-8").strip()
    if "statusAnswer" in action:
        answer = (SPEC / action["statusAnswer"]["file"]).read_text(encoding="utf-8").strip()
        options["statusAnswer"] = {"answer": answer, "nonce": action["statusAnswer"]["nonce"]}
    held = [(SPEC / root).read_bytes() for root in action["roots"]]
    roots = (Buffer * len(held))()
    for root, data in zip(roots, held):
        root.data, root.len = ctypes.cast(ctypes.c_char_p(data), ctypes.c_void_p), len(data)
    r = json.loads(
        given(
            lib.jazmin_test_verify_publisher,
            text(str(path)),
            text(secrets.get("key")),
            text(secrets.get("password")),
            as_json(options),
            roots,
            len(held),
            text(action["arc"]),
            milliseconds(action["at"]),
        )
    )
    who = lambda p: {name: p.get(name) for name in ("name", "organization", "registration", "country", "domain", "kind")}
    stored = r.get("statusAnswer")
    # The suite writes what is not there as null; this interface leaves it out.
    return {
        "publisher": {
            **{name: r.get(name) for name in ("status", "reason", "code", "documentKind", "credential", "signedAt", "timestamp", "facts", "checkedAt")},
            **who(r.get("publisher", {})),
            "cosigners": [who(c) for c in r["cosigners"]],
            "factsNeedKey": r["factsNeedKey"],
            "statusAnswer": stored and {"status": stored["status"], "from": stored.get("from")},
        }
    }


def perform(case, path, from_memory):
    """Opens the file and does the case's one operation: the result as the suite writes it."""
    action, name = case["do"], case.get("table")
    op = action["op"]
    if op == "verify-publisher":
        return verify_publisher(case, path)
    options = resolve(case.get("open", {}))
    query = {member: action[member] for member in ("filter", "select", "offset", "limit", "reverse") if member in action}
    with Reader(path, options, from_memory) as reader:
        for unlock in options.get("unlock", []):
            call(lib.jazmin_unlock, reader.handle, text(unlock["lock"]), text(unlock.get("password")), text(unlock.get("unlockToken")))
        if op == "open":
            return {}
        if op == "send":
            # A change file made with this key (spec 7.9): {} when the key may send these changes, else the refusal.
            change_file(reader, action)
            return {}
        if op == "describe":
            return {"describe": describe(reader, name)}
        if op in ("rows", "find"):
            return {"rows": reader.rows(name, query or None)}
        if op == "count":
            count = ctypes.c_uint64()
            call(lib.jazmin_count, reader.handle, text(name), as_json(action.get("filter")), ctypes.byref(count))
            return {"count": count.value}
        if op == "get":
            row = given(lib.jazmin_get_row, reader.handle, text(name), action["row"])
            return {"row": reader.canonical(name, row)[0]}
        if op == "verify":
            return {"verify": {"checkedBy": json.loads(given(lib.jazmin_verify, reader.handle))["checkedBy"]}}
        if op == "versions":
            # The versions a file holds (spec 11.3), newest first; writtenAt is left out (it differs per fixture and
            # is text through the C interface), so the cases compare only version, note and rows.
            versions = json.loads(given(lib.jazmin_versions, reader.handle))
            return {"versions": [
                {"version": v["version"], "note": v["note"], "rows": [{"table": t["table"], "rows": t["rows"]} for t in v["rows"]]}
                for v in versions
            ]}
        if op == "read-all":
            for table in reader.describe("file")["tables"]:
                reader.rows(table["name"], None)
            given(lib.jazmin_verify, reader.handle)
            return {}
        if op == "files":
            return {"files": [{n: f[n] for n in ("path", "type", "size", "sha256", "lock") if n in f} for f in reader.describe("files")]}
        if op == "actions":
            found = [f for f in reader.describe("files") if f["path"] == action["path"]]
            if not found:  # a path that is not in the list is the caller's mistake
                raise Failed("validation", "no such file")
            return {"actions": found[0]["actions"]}
        if op == "merged":
            reader.table(name)
            return {"merged": reader.merged(name, {**query, **({"reveal": action["reveal"]} if "reveal" in action else {})})}
        if op == "masked":
            table = reader.table(name)["name"]
            return {"masked": [{n: v for n, v in m.items() if n != "table"} for m in reader.describe("masked") if m["table"] == table]}
        if op == "access":
            # What is said once for the file, with what is said for the table asked; the partitions in the order of
            # their names as text.
            info = reader.describe("access")
            if info is None:
                return {"access": None}
            table = reader.table(name)["name"]
            of_table = next(t for t in info["tables"] if t["table"] == table)
            merged = {n: v for n, v in info.items() if n != "tables"} | {n: v for n, v in of_table.items() if n != "table"}
            order = ["isOwner", "partitionBy", "columnGroups", "visiblePartitions", "visibleColumnGroups", "keyId", "online", "expires", "edit", "editLost", "grants", "groupColumns"]
            assert set(merged) <= set(order), sorted(merged)
            merged["visiblePartitions"] = sorted(merged["visiblePartitions"])
            return {"access": {n: merged[n] for n in order if n in merged}}
        if op in ("locks", "shapes", "package"):
            return {op: reader.describe(op)}
        if op == "shape":
            xml = action.get("format") == "xml"
            members = {n: action[n] for n in ("filter", "format", "root", "pretty") if n in action and not (xml and n == "pretty")}
            table = None if isinstance(action["shape"], str) else text(name)
            out = given(lib.jazmin_export, reader.handle, table, as_json(action["shape"]), as_json(members)).decode("utf-8")
            if xml:
                return {"xml": comparable_xml(out)}
            return {"json": re.sub(r'"(?:[^"\\]|\\.)*"|\s+', lambda token: token.group(0) if token.group(0)[0] == '"' else "", out)}
        if op == "read-file":
            data = given(lib.jazmin_read_file, reader.handle, text(action["path"]), 0, END)
            return {"file": {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()}}
        if op == "read-file-range":
            end = action.get("end")
            data = given(lib.jazmin_read_file, reader.handle, text(action["path"]), action.get("start", 0), END if end is None else end)
            return {"bytes": base64.b64encode(data).decode("ascii")}
        raise AssertionError(f"Unknown op {op}")


def same(expected, actual):
    """Whether two values are the same: numbers by value (never a bool for a number), objects by name."""
    if isinstance(expected, bool) or isinstance(actual, bool) or expected is None or actual is None:
        return expected is actual
    if isinstance(expected, dict):
        return isinstance(actual, dict) and expected.keys() == actual.keys() and all(same(v, actual[k]) for k, v in expected.items())
    if isinstance(expected, list):
        return isinstance(actual, list) and len(expected) == len(actual) and all(same(x, y) for x, y in zip(expected, actual))
    if isinstance(expected, (int, float)):
        return isinstance(actual, (int, float)) and expected == actual
    return type(expected) is type(actual) and expected == actual


def short(value):
    return json.dumps(value, default=str)[:600]


def failure(case, file, from_memory):
    """Why a case fails for one file, or None when it passes."""
    expected = resolve(case["expect"])
    kind = expected.get("error", expected.get("errorIfAny"))
    try:
        actual = perform(case, SPEC / "fixtures" / file, from_memory)
    except Failed as error:
        return None if error.kind == kind else f"{error.kind} error: {error}" + (f" (expected a {kind} error)" if kind else "")
    if "errorIfAny" in expected:
        return None
    if kind:
        return f"expected a {kind} error, got {short(actual)}"
    if "describe" in expected:  # compared on the members the case lists
        matches = all(same(value, actual["describe"].get(name)) for name, value in expected["describe"].items())
    else:
        matches = same(expected, actual)
    return None if matches else f"expected {short(expected)}, got {short(actual)}"


def arrow_type(column):
    """The Arrow type a case's values are given in for a column: the plain one that an Arrow library makes."""
    kind = column["type"]
    if kind == "list":
        return pa.list_(arrow_type(column["item"]))
    if kind == "object":
        return pa.struct([pa.field(field["name"], arrow_type(field)) for field in column["fields"]])
    plain = {"bool": pa.bool_(), "int": pa.int64(), "float": pa.float64(), "datetime": pa.timestamp("ms", tz="UTC"), "binary": pa.binary()}
    return plain.get(kind, pa.string())  # string; a decimal as its text and a json value as its JSON text


def arrow_value(column, value):
    """A value as a case gives it (README, "Values"), as pyarrow takes it for arrow_type(column)."""
    if value is None:
        return None
    kind = column["type"]
    if kind == "int":
        return int(value)
    if kind == "float":
        return float(value.replace("Infinity", "inf")) if isinstance(value, str) else float(value)
    if kind == "datetime":
        return milliseconds(value.replace("Z", "+0000"))
    if kind == "binary":
        return base64.b64decode(value)
    if kind == "json":
        return json.dumps(value)
    if kind == "list":
        return [arrow_value(column["item"], item) for item in value]
    if kind == "object":
        return {field["name"]: arrow_value(field, value.get(field["name"])) for field in column["fields"]}
    return value


def arrow_stream(columns, rows, batch=3):
    """The rows as a whole Arrow IPC stream, a few rows to a batch, with only the columns that some row gives."""
    given_columns = [column for column in columns if any(column["name"] in row for row in rows)] or columns[:1]
    schema = pa.schema([pa.field(column["name"], arrow_type(column)) for column in given_columns])
    arrays = [pa.array([arrow_value(column, row.get(column["name"])) for row in rows], type=field.type) for column, field in zip(given_columns, schema)]
    sink = pa.BufferOutputStream()
    with pa.ipc.new_stream(sink, schema) as writer:
        writer.write_table(pa.Table.from_arrays(arrays, schema=schema), max_chunksize=batch)
    return sink.getvalue().to_pybytes()


def write_case(given_case, path, cut):
    """Writes a write case to path through the library; Failed when it is refused. The stream of each table is given
    in pieces of `cut` bytes, wherever that falls."""
    tables = resolve(given_case.get("tables")) or [{"name": None, **{n: resolve(given_case[n]) for n in ("columns", "rows", "sortedBy") if n in given_case}}]
    options = {name: resolve(given_case[name]) for name in ("metadata", "chunkRows", "codec", "kdfIterations") if name in given_case}
    if "tables" in given_case:
        options["tables"] = [{n: t[n] for n in ("name", "columns", "sortedBy") if n in t} for t in tables]
    else:
        options.update({n: tables[0][n] for n in ("columns", "sortedBy") if n in tables[0]})
    # A shared file (README, "Sequences"): its owner key, its grants, and what its document lets keys send back. The
    # access keys go in as secrets, and each grant names its own.
    key, password, secrets = resolve(given_case.get("key")), resolve(given_case.get("password")), ctypes.c_void_p()
    if "access" in given_case:
        access = resolve(given_case["access"])
        call(lib.jazmin_secrets_new, ctypes.byref(secrets))
        for n, grant in enumerate(access.get("grants", [])):
            call(lib.jazmin_secrets_set, secrets, text(f"grant {n}"), text(grant["key"]))
            grant["key"] = f"grant {n}"
            timed(grant)
        options["access"] = access
        # The locks of masked columns: each password goes in as a secret too, and the lock names it.
        for lock in given_case.get("locks", []):
            call(lib.jazmin_secrets_set, secrets, text(f"lock {lock['id']}"), text(lock["password"]))
            options.setdefault("locks", []).append({**lock, "password": f"lock {lock['id']}"})
    if "edit" in given_case:
        options["package"] = {"edit": given_case["edit"]}
    writer = ctypes.c_void_p()
    try:
        call(lib.jazmin_create, text(str(path)), text(key) if key else None, text(password) if password else None, secrets, as_json(options), ctypes.byref(writer))
    finally:
        lib.jazmin_secrets_free(secrets)
    try:
        assert not path.exists(), "nothing is at the path before the file is finished"
        for table in tables:
            stream = arrow_stream(table["columns"], table.get("rows", []))
            for start in range(0, len(stream), cut):
                piece = stream[start : start + cut]
                call(lib.jazmin_writer_rows, writer, text(table["name"]), b"insert", piece, len(piece))
        # Files stored in the document (spec 6.8): each given as text, base64 or a repeated unit.
        for stored in given_case.get("files", []):
            data = stored_bytes(resolve(stored["content"]))
            file_json = {name: stored[name] for name in ("path", "type", "groups", "actions", "lock") if name in stored}
            call(lib.jazmin_writer_file, writer, as_json(file_json), data, len(data), None)
        done = json.loads(given(lib.jazmin_writer_finish, writer))
        assert [t["rowCount"] for t in done] == [len(t.get("rows", [])) for t in tables], done
    finally:
        lib.jazmin_writer_free(writer)


def write_level():
    """The write level: each case written through the library, refused when the case says so, else read back through
    it as its checks say. Gives (cases, failures as text)."""
    cases = [case for path in sorted((SPEC / "conformance" / "cases" / "write").glob("*.json")) for case in read_json(path)["cases"]]
    wrong = []
    kept = os.environ.get("JAZMIN_WRITTEN")
    with tempfile.TemporaryDirectory(prefix="jazmin-c-write-") as folder:
        if kept:
            folder = str(Path(kept) / "c")
            Path(folder).mkdir(parents=True, exist_ok=True)
        for n, case in enumerate(cases):
            path = Path(folder) / (case["id"].replace("/", "--") + ".jzm")
            cut = [1 << 20, 1, 7, 64][n % 4]  # whole, and cut small in turn
            try:
                write_case(case["write"], path, cut)
            except Failed as error:
                kind = case.get("expect", {}).get("error")
                if error.kind != kind:
                    wrong.append(f"{case['id']}: refused with a {error.kind} error: {error}")
                continue
            finally:
                left = [p.name for p in Path(folder).iterdir() if p.suffix != ".jzm"]
                if left:
                    wrong.append(f"{case['id']}: left beside the file: {left}")
            if "expect" in case:
                wrong.append(f"{case['id']}: written, and should have been refused")
                continue
            for check in case["checks"]:
                why = failure({**check, "files": []}, path, from_memory=False)
                if why:
                    wrong.append(f"{case['id']} {json.dumps(check['do'])}: {why}")
    return cases, wrong


def timed(grant):
    """A grant as the library takes it: the time it ends in milliseconds, where a case gives it as text."""
    if "expires" in grant:
        grant["expires"] = milliseconds(grant["expires"])
    return grant


def add_files(writer, step):
    """Stored files a step adds or replaces (spec 6.8), written through the open writer: each as text, base64 or a unit."""
    for stored in step.get("addFiles", []):
        data = stored_bytes(resolve(stored["content"]))
        file_json = {name: stored[name] for name in ("path", "type", "groups", "actions", "lock") if name in stored}
        call(lib.jazmin_writer_file, writer, as_json(file_json), data, len(data), None)


def append_step(case, step, path):
    """An `append` step of a `sequences` case, by the file's owner: rows inserted, and keys granted access."""
    given_case = case["write"]
    secrets, options = ctypes.c_void_p(), {}
    call(lib.jazmin_secrets_new, ctypes.byref(secrets))
    if "grants" in step:
        options["grants"] = resolve(step["grants"])
        for n, grant in enumerate(options["grants"]):
            call(lib.jazmin_secrets_set, secrets, text(f"grant {n}"), text(grant["key"]))
            grant["key"] = f"grant {n}"
            timed(grant)
    if "removeFiles" in step:
        options["removeFiles"] = step["removeFiles"]
    # A non-shared file opens and rewrites with its key or password; the new sections keep the file's keys.
    key, password = resolve(given_case.get("key")), resolve(given_case.get("password"))
    writer = ctypes.c_void_p()
    try:
        call(lib.jazmin_append, text(str(path)), text(key) if key else None, text(password) if password else None, secrets, as_json(options), ctypes.byref(writer))
    finally:
        lib.jazmin_secrets_free(secrets)
    try:
        stream = arrow_stream(resolve(given_case["columns"]), resolve(step.get("insert", [])))
        for start in range(0, len(stream), 11):
            piece = stream[start : start + 11]
            call(lib.jazmin_writer_rows, writer, None, b"insert", piece, len(piece))
        add_files(writer, step)
        done = json.loads(given(lib.jazmin_writer_finish, writer))
        assert done[0]["inserted"] == len(step.get("insert", [])), done
    finally:
        lib.jazmin_writer_free(writer)


def update_step(case, step, path):
    """An `update` step of a `sequences` case, by the file's owner: rows inserted and deleted, keys granted access or
    their grants taken away, and the document's settings given anew. The access keys go in as secrets."""
    given_case = case["write"]
    secrets, options, table = ctypes.c_void_p(), {}, {}
    call(lib.jazmin_secrets_new, ctypes.byref(secrets))
    names = 0
    for member in ("grants", "revoke"):
        if member in step:
            options[member] = resolve(step[member])
            for n, entry in enumerate(options[member]):
                names += 1
                call(lib.jazmin_secrets_set, secrets, text(f"key {names}"), text(entry["key"] if member == "grants" else entry))
                if member == "grants":
                    entry["key"] = f"key {names}"
                    timed(entry)
                else:
                    options[member][n] = f"key {names}"
    if "delete" in step:
        table["delete"] = resolve(step["delete"])
    if "masks" in step:
        table["masks"] = step["masks"]  # a mask given or changed; null takes it away
    if table:
        options["tables"] = {"": table}
    if "edit" in step:
        options["package"] = {"edit": step["edit"]} if step["edit"] else {}
    if "removeFiles" in step:
        options["removeFiles"] = step["removeFiles"]
    # Locks a step adds or changes (spec 6.8.1): each new password goes in as a secret the lock names, keeping its count.
    if "locks" in step:
        options["locks"] = []
        for lock in step["locks"]:
            if "password" in lock:
                call(lib.jazmin_secrets_set, secrets, text(f"lock {lock['id']}"), text(lock["password"]))
                options["locks"].append({**lock, "password": f"lock {lock['id']}"})
            else:
                options["locks"].append(lock)
    key, password = resolve(given_case.get("key")), resolve(given_case.get("password"))
    writer = ctypes.c_void_p()
    try:
        call(lib.jazmin_update, text(str(path)), text(key) if key else None, text(password) if password else None, secrets, as_json(options), ctypes.byref(writer))
    finally:
        lib.jazmin_secrets_free(secrets)
    try:
        stream = arrow_stream(resolve(given_case["columns"]), resolve(step.get("insert", [])))
        for start in range(0, len(stream), 13):
            piece = stream[start : start + 13]
            call(lib.jazmin_writer_rows, writer, b"", b"insert", piece, len(piece))
        add_files(writer, step)
        done = json.loads(given(lib.jazmin_writer_finish, writer))
        assert done[0]["inserted"] == len(step.get("insert", [])), done
    finally:
        lib.jazmin_writer_free(writer)
    assert not Path(str(path) + ".lock").exists(), "the lock is given back"


def change_file(reader, changes):
    """The change file that the reader's key makes of the rows `changes` updates, adds and deletes (spec 7.9). The
    file is a shared one, opened with an access key: no key is given to seal with."""
    asked = {name: changes[name] for name in ("update", "add", "delete") if name in changes}
    return given(lib.jazmin_write_changes, reader.handle, as_json(asked), None, None)


def apply_step(step, change, path, key):
    """An `apply` step: what applying the change file gave, in the form of the step's expect. A dry run first, which
    says the same and leaves the file as it was."""
    options = {"overwrite": True} if step.get("overwrite") else {}
    before = path.read_bytes()
    try:
        tried = json.loads(given(lib.jazmin_apply_changes, text(str(path)), change, len(change), text(key), None, as_json({**options, "dryRun": True})))
        assert path.read_bytes() == before, "a dry run changed the file"
        done = json.loads(given(lib.jazmin_apply_changes, text(str(path)), change, len(change), text(key), None, as_json(options) if options else None))
    except Failed as error:
        assert path.read_bytes() == before, "a change file that was refused changed the file"
        return {"error": error.kind}
    assert tried == done, (tried, done)
    assert set(done) == {"sender", "fileChanged", "updated", "added", "deleted", "conflicts", "refused"}, done
    assert not Path(str(path) + ".lock").exists(), "the lock is given back"
    return {**{name: done[name] for name in ("updated", "added", "deleted")}, "conflicts": len(done["conflicts"]), "refused": len(done["refused"])}


def grown_columns():
    """An append that gives an object column a new field (spec 5.4), with rows that have it: the rows written before
    read null in it. Arrow data with a struct needs an Arrow library to make, so this is checked here."""
    before = [{"name": "id", "type": "int"}, {"name": "who", "type": "object", "fields": [{"name": "name", "type": "string"}]}]
    after = [before[0], {**before[1], "fields": [*before[1]["fields"], {"name": "age", "type": "int"}]}]
    with tempfile.TemporaryDirectory(prefix="jazmin-c-grown-") as folder:
        path = Path(folder) / "grown.jzm"
        write_case({"columns": before, "rows": [{"id": "1", "who": {"name": "Thabo"}}]}, path, 3)
        writer = ctypes.c_void_p()
        call(lib.jazmin_append, text(str(path)), None, None, None, as_json({"columns": [after[1]], "keyColumns": ["id"]}), ctypes.byref(writer))
        try:
            for how, rows in (("insert", [{"id": "2", "who": {"name": "Zoë", "age": "41"}}]), ("upsert", [{"id": "3", "who": {"name": "Sipho", "age": "7"}}])):
                stream = arrow_stream(after, rows)
                call(lib.jazmin_writer_rows, writer, None, text(how), stream, len(stream))
            done = json.loads(given(lib.jazmin_writer_finish, writer))
        finally:
            lib.jazmin_writer_free(writer)
        assert (done[0]["rowCount"], done[0]["inserted"]) == (3, 2), done
        with Reader(path, {}, False) as reader:
            rows = reader.rows(None, {})
        expected = [{"id": "1", "who": {"name": "Thabo", "age": None}}, {"id": "2", "who": {"name": "Zoë", "age": "41"}}, {"id": "3", "who": {"name": "Sipho", "age": "7"}}]
        assert rows == expected, rows


def refusal_kept(path, lock_path, before, held, label):
    """A refused step leaves the file as it was and nothing of a writer's own beside it (spec 11, 11.2): the bytes
    unchanged, no half-written temp file, and a lock file only if a `hold` made it, holding the bytes it was given.
    Returns a reason it did not, or None."""
    if path.read_bytes() != before:
        return f"{label} changed the file"
    stray = [p.name for p in path.parent.iterdir() if p.name not in (path.name, path.name + ".lock") and p.name.startswith(path.name)]
    if stray:
        return f"{label} left {stray} beside the file"
    if held is None:
        if lock_path.exists():
            return f"{label} left a lock file"
    elif lock_path.read_bytes() != held.encode("utf-8"):
        return f"{label} changed the lock file"
    return None


def sequences_as_written():
    """The files the `sequences` cases start from, each written through the library: shared files with their grants,
    limits and edit settings. The steps that follow are made through it too: appends, updates, change files made with a
    key and applied by the owner. Then every check of the case. Gives (files written, cases checked, failures as text)."""
    cases = [case for path in sorted((SPEC / "conformance" / "cases" / "sequences").glob("*.json")) for case in read_json(path)["cases"]]
    wrong, checked = [], 0
    with tempfile.TemporaryDirectory(prefix="jazmin-c-sequences-") as folder:
        for n, case in enumerate(cases):
            path = Path(folder) / f"{n}.jzm"
            try:
                write_case(case["write"], path, [1 << 20, 5][n % 2])
            except Failed as error:
                wrong.append(f"{case['id']}: refused with a {error.kind} error: {error}")
                continue
            steps = [step for each in case.get("steps", []) for step in each.items()]
            change_files, stopped = {}, None
            lock_path = Path(str(path) + ".lock")
            held = None  # the text a hold step wrote into <path>.lock, as another writer would; None when none
            try:
                for kind, step in steps:
                    if kind == "hold":
                        # The runner makes <path>.lock, failing if it is there, as another writer on another computer would.
                        with open(lock_path, "xb") as handle:
                            handle.write(step["text"].encode("utf-8"))
                        held = step["text"]
                    elif kind == "release":
                        # The runner takes its own lock file back; it must still be there with the bytes it wrote (no library touched it).
                        if lock_path.read_bytes() != (held or "").encode("utf-8"):
                            stopped = "the lock file changed before release"
                            break
                        lock_path.unlink()
                        held = None
                    elif kind == "change":
                        # Made with a key, from the file as it is now, and kept until a later step applies it.
                        with Reader(path, {"key": resolve(step["key"])}, False) as reader:
                            change_files[step["id"]] = change_file(reader, resolve(step))
                    elif kind == "apply":
                        # A lock another writer holds refuses it too (refused: another-writer); making the change file only reads.
                        refused_another = step["expect"].get("refused") == "another-writer"
                        before = path.read_bytes() if refused_another else None
                        got = apply_step(step, change_files[step["change"]], path, resolve(case["write"]["key"]))
                        if refused_another:
                            stopped = ("error" not in got and f"applying {step['change']} was not refused") \
                                or refusal_kept(path, lock_path, before, held, f"applying {step['change']}")
                            if stopped:
                                break
                        elif got != step["expect"]:
                            stopped = f"applying {step['change']} gave {got}, not {step['expect']}"
                            break
                    else:
                        refuse = step.get("expect")
                        before = path.read_bytes() if refuse else None
                        try:
                            (append_step if kind == "append" else update_step)(case, step, path)
                        except Failed as error:
                            # A step the writer must refuse (spec 11.1, 11.2): the file is left as it was, nothing of its own
                            # beside it, a held lock kept. refused: another-writer passes on any error (decision 2); else the kind.
                            if not refuse:
                                raise
                            if refuse.get("refused") != "another-writer":
                                got = {"error": error.kind}
                                if got != refuse:
                                    stopped = f"{kind} refused with {got}, not {refuse}"
                                    break
                            stopped = refusal_kept(path, lock_path, before, held, kind)
                            if stopped:
                                break
                            continue
                        if refuse:
                            stopped = f"{kind} was not refused, expected {refuse}"
                            break
            except Failed as error:
                stopped = f"a step is refused with a {error.kind} error: {error}"
            if stopped:
                wrong.append(f"{case['id']}: {stopped}")
                continue
            checked += 1
            for check in case["checks"]:
                why = failure({**check, "files": []}, path, from_memory=False)
                if why:
                    wrong.append(f"{case['id']} {json.dumps(check['do'])}: {why}")
    return len(cases), checked, wrong


# What is wrong with an option, this library says in its own words, which name the JSON member it was given in. The
# vectors have the JavaScript library's words (which a library may use but need not): these are the same refusals.
OWN_WORDS = {
    "The CSV delimiter is one character": "options_json: delimiter is not one character",
    'The line end of CSV is "\\r\\n", "\\n" or "\\r"': 'options_json: newline is not "\\r\\n", "\\n" or "\\r"',
    "limit must be a whole number that is not negative": "query_json: limit is not a whole number from 0",
    "offset must be a whole number that is not negative": "query_json: offset is not a whole number from 0",
}


def csv_read(entry, path, cut):
    """What the library makes of a `reads` entry of the CSV vectors, in the entry's own form: the columns and the
    rows of the file its text makes, and that file as CSV again; or the error. The text is given `cut` bytes at a
    time, wherever that falls. An entry of `bytes` holds the bytes of a file as hex, which need not be UTF-8."""
    data = bytes.fromhex(entry["hex"]) if "hex" in entry else entry["csv"].encode("utf-8")
    options = {name: entry[name] for name in ("delimiter",) if name in entry}
    try:
        if entry["name"].startswith("columns given"):
            columns = entry["columns"]
            if "written" in entry:  # the answer's columns are the ones given, each nullable
                columns = [{"name": c["name"], "type": c["type"]} for c in columns]
        else:
            inferred = {**options, **({"inferTypes": entry["inferTypes"]} if "inferTypes" in entry else {})}
            columns = json.loads(given(lib.jazmin_csv_columns, data, len(data), None, as_json(inferred or None)))
        writer = ctypes.c_void_p()
        call(lib.jazmin_create, text(str(path)), None, None, None, as_json({"columns": columns}), ctypes.byref(writer))
        try:
            for start in range(0, len(data), cut):
                piece = data[start : start + cut]
                call(lib.jazmin_writer_csv, writer, None, b"insert", piece, len(piece), as_json(options or None))
            call(lib.jazmin_writer_csv, writer, None, b"insert", None, 0, None)
            done = json.loads(given(lib.jazmin_writer_finish, writer))
        finally:
            lib.jazmin_writer_free(writer)
    except Failed as error:
        return {"error": str(error)} if error.kind == "validation" else {"error": f"a {error.kind} error: {error}"}
    with Reader(path, {}, from_memory=False) as reader:
        columns = [{n: c[n] for n in ("name", "type", "nullable")} for c in reader.table(None)["columns"]]
        return {"columns": columns, "rows": done[0]["rowCount"], "written": reader.csv()[0]}


def csv_vectors():
    """The CSV vectors (spec/conformance/csv.json, spec 10.2): what CSV text gives, and the CSV text that files give.
    Gives (texts and files of bytes read, files written, failures as text)."""
    vectors = read_json(SPEC / "conformance" / "csv.json")
    wrong = []
    reads = vectors["reads"] + vectors["bytes"]
    if sum(entry.get("error") == "CSV is not UTF-8 text" for entry in vectors["bytes"]) < 94:
        wrong.append("csv: the files that are not UTF-8 are not in the vectors")
    with tempfile.TemporaryDirectory(prefix="jazmin-c-csv-") as folder:
        for n, entry in enumerate(reads):
            expected = {name: entry[name] for name in ("columns", "rows", "written", "error") if name in entry}
            if "error" in expected:
                expected = {"error": OWN_WORDS.get(expected["error"], expected["error"])}
            for cut in {1 << 20, [1, 2, 3, 7][n % 4]}:  # whole, and cut small in turn
                path = Path(folder) / f"read-{n}-{cut}.jzm"
                answer = csv_read(entry, path, cut)
                if answer != expected:
                    wrong.append(f"csv read '{entry['name']}' ({cut} bytes at a time): {short(answer)}, expected {short(expected)}")
                if "error" in answer and path.exists():
                    wrong.append(f"csv read '{entry['name']}': a file is left of text that was refused")
        left = [p.name for p in Path(folder).iterdir() if p.suffix != ".jzm"]
        if left:
            wrong.append(f"csv: left beside the files: {left}")
    for entry in vectors["writes"]:
        query = {name: entry[name] for name in ("select", "filter", "offset", "limit", "reverse") if name in entry}
        options = {name: entry[name] for name in ("delimiter", "newline") if name in entry}
        with Reader(SPEC / "fixtures" / entry["fixture"], {}, from_memory=False) as reader:
            # A delimiter or a line end with no meaning, and a negative limit or offset (spec 10.2, 9.6), are
            # refused when the text is asked for: no stream is made of them.
            try:
                written, _pieces = reader.csv(entry.get("table"), query or None, options or None)
                answer = {"csv": written}
            except Failed as error:
                answer = {"error": str(error)} if error.kind == "validation" else {"error": f"a {error.kind} error: {error}"}
        expected = {"error": OWN_WORDS.get(entry["error"], entry["error"])} if "error" in entry else {"csv": entry["csv"]}
        if answer != expected:
            wrong.append(f"csv write {json.dumps({n: v for n, v in entry.items() if n != 'csv'})}: {short(answer)}, expected {short(expected)}")
    refused = sum("error" in entry for entry in vectors["writes"])
    if refused < 15:
        wrong.append(f"csv: {refused} entries of writes are refused: the vectors have at least 15")
    return len(reads), len(vectors["writes"]), wrong


def seen(path, **options):
    """What a key reads of a file: every table's columns and rows as the suite writes them, or the kind of error."""
    try:
        with Reader(path, options, from_memory=False) as reader:
            tables = reader.describe("file")["tables"]
            return [(t.get("name"), [c["name"] for c in t["columns"]], reader.rows(t.get("name") or None, None)) for t in tables]
    except Failed as failed:
        return failed.kind


def key_id(path, key):
    """The id of an access key that opens the file with no unlock token and whose time has not passed; else None."""
    try:
        with Reader(path, {"key": key}, from_memory=False) as reader:
            return reader.describe("access")["keyId"]
    except Failed:
        return None


def grants_of(path, owner):
    with Reader(path, {"key": owner}, from_memory=False) as reader:
        return reader.describe("access")["grants"]


def reader_changed(reader):
    flag = ctypes.c_uint8(0)
    call(lib.jazmin_reader_changed, reader.handle, ctypes.byref(flag))
    return flag.value != 0


def reader_refresh(reader):
    """The new reader's handle, or None when the file has not changed (see jazmin_reader_refresh)."""
    handle = ctypes.c_void_p()
    call(lib.jazmin_reader_refresh, reader.handle, ctypes.byref(handle))
    return handle.value


def reader_lifecycle():
    """changed()/refresh() on the C reader (spec 11.2, J-11): a file that has not changed since it was opened, a
    reader opened from bytes refused, and a file replaced by a new version that refresh() reads. Gives the wrong."""
    wrong = []
    folder = Path(tempfile.mkdtemp(prefix="jazmin-c-refresh-"))
    try:
        path = folder / "f.jzm"
        shutil.copyfile(SPEC / "fixtures" / "js-plain.jzm", path)
        with Reader(path, {}, from_memory=False) as reader:
            if reader_changed(reader):
                wrong.append("a file not touched reports changed")
            if reader_refresh(reader) is not None:
                wrong.append("refresh gave a new reader for an unchanged file")
            # A new version, with a new file id, put in the file's place (as update/compact/rotation does).
            shutil.copyfile(SPEC / "fixtures" / "js-appended.jzm", path)
            if not reader_changed(reader):
                wrong.append("a file replaced by a new version was not seen as changed")
            fresh = reader_refresh(reader)
            if fresh is None:
                wrong.append("refresh gave no reader after the file changed")
            else:
                rows = ctypes.c_uint64(0)
                call(lib.jazmin_count, fresh, None, None, ctypes.byref(rows))
                if rows.value == 0:
                    wrong.append("the refreshed reader read no rows")
                lib.jazmin_reader_free(ctypes.c_void_p(fresh))
        with Reader(path, {}, from_memory=True) as reader:
            for name, run in (("changed", reader_changed), ("refresh", reader_refresh)):
                try:
                    run(reader)
                    wrong.append(f"a reader opened from bytes allowed {name}")
                except Failed as error:
                    if error.kind != "validation":
                        wrong.append(f"{name} on a bytes reader gave a {error.kind} error")
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    return wrong


def cache_count(lease):
    reader = lib.jazmin_reader_cache_lease_reader(lease)
    rows = ctypes.c_uint64(0)
    call(lib.jazmin_count, reader, None, None, ctypes.byref(rows))
    return rows.value


def owner_service():
    """The owner-side key service through the C library (#568): what a file says of itself with no key
    (jazmin_inspect), a key's id (jazmin_access_key_id), and, with the owner key, the unlock tokens of online keys
    and locks (list/issue) and an access key by its id (access_key_of). Uses the shared fixtures, whose owner key is
    keys.json#/key; keys.json is published on purpose. Gives the wrong."""
    wrong = []
    hexd = set("0123456789abcdef")
    fixtures = SPEC / "fixtures"
    owner = read_json(fixtures / "keys.json")["key"]

    def inspect(name):
        return json.loads(given(lib.jazmin_inspect, text(str(fixtures / name))))

    plain = inspect("js-plain.jzm")
    if len(plain["fileId"]) != 32 or any(c not in hexd for c in plain["fileId"]):
        wrong.append(f"js-plain fileId is not 32 hex digits: {plain['fileId']!r}")
    if plain["version"] != "1.0":
        wrong.append(f"js-plain version is {plain['version']!r}")
    if plain["encrypted"] or plain["passwordProtected"] or plain["accessControlled"] or plain["appended"]:
        wrong.append("js-plain should be a plain file (nothing set)")
    password = inspect("js-password.jzm")
    if not (password["encrypted"] and password["passwordProtected"]) or password["accessControlled"]:
        wrong.append("js-password should be encrypted and password-protected, not access-controlled")
    access = inspect("js-access.jzm")
    if not (access["encrypted"] and access["accessControlled"]) or access["passwordProtected"]:
        wrong.append("js-access should be encrypted and access-controlled, not password-protected")

    # An access key's id is 16 hex digits, derived from the key alone and stable.
    bob = "jza1-WBqAjJn-XZIHbsq2p7LwpjfRqOdCaHQk3xo3rCNEEh90TCWaGwd2phoAYcM"
    if given(lib.jazmin_access_key_id, text(bob)).decode("utf-8") != "b0c526483f3bd767":
        wrong.append("bob's access key id is not the expected 16 hex digits")
    try:
        given(lib.jazmin_access_key_id, text("jzk1-not-an-access-key"))
        wrong.append("jazmin_access_key_id took a non-access key")
    except Failed:
        pass

    # Online keys: js-access.jzm grants Carol an online key (id 7885e28aafacc91a, label "Carol", expires 2099).
    shared = str(fixtures / "js-access.jzm")
    carol = "7885e28aafacc91a"
    made = ctypes.c_void_p()
    call(lib.jazmin_secrets_new, ctypes.byref(made))
    try:
        listed = json.loads(given(lib.jazmin_list_unlock_tokens, text(shared), text(owner), made))
        entry = next((e for e in listed if e["keyId"] == carol), None)
        if entry is None:
            wrong.append("list_unlock_tokens did not list Carol's online key")
        else:
            if entry["label"] != "Carol" or not entry["expires"].startswith("2099-01-01"):
                wrong.append(f"Carol's token entry is wrong: {entry}")
            in_made = given(lib.jazmin_secrets_get, made, text(entry["token"])).decode("utf-8")
            issued = given(lib.jazmin_issue_unlock_token, text(shared), text(owner), text(carol), None).decode("utf-8")
            if not (in_made.startswith("jzu1-") and in_made == issued):
                wrong.append("the listed token, the one in `made`, and issue_unlock_token do not agree")
        # access_key_of gives Carol's key back; its id round-trips to Carol's id.
        carol_key = given(lib.jazmin_access_key_of, text(shared), text(owner), text(carol)).decode("utf-8")
        if not carol_key.startswith("jza1-") or given(lib.jazmin_access_key_id, text(carol_key)).decode("utf-8") != carol:
            wrong.append("access_key_of did not give a key whose id is Carol's")
    finally:
        lib.jazmin_secrets_free(made)

    # Online locks: js-locks-access.jzm has board (both) and payroll (online); contracts is a password lock.
    locked = str(fixtures / "js-locks-access.jzm")
    made = ctypes.c_void_p()
    call(lib.jazmin_secrets_new, ctypes.byref(made))
    try:
        locks = {e["lockId"]: e for e in json.loads(given(lib.jazmin_list_file_unlock_tokens, text(locked), text(owner), made))}
        if set(locks) != {"board", "payroll"}:
            wrong.append(f"list_file_unlock_tokens listed {sorted(locks)}, not board and payroll")
        else:
            if locks["payroll"]["kind"] != "online" or locks["payroll"]["keyService"] != "https://pay.example/unlock":
                wrong.append(f"payroll lock entry is wrong: {locks['payroll']}")
            if locks["board"]["kind"] != "both":
                wrong.append(f"board lock kind is {locks['board']['kind']!r}, not both")
            in_made = given(lib.jazmin_secrets_get, made, text(locks["payroll"]["token"])).decode("utf-8")
            issued = given(lib.jazmin_issue_file_unlock_token, text(locked), text(owner), text("payroll")).decode("utf-8")
            if not (in_made.startswith("jzf1-") and in_made == issued):
                wrong.append("the listed file-lock token, the one in `made`, and issue_file_unlock_token do not agree")
        try:
            given(lib.jazmin_issue_file_unlock_token, text(locked), text(owner), text("contracts"))
            wrong.append("issue_file_unlock_token gave a token for a password lock (contracts)")
        except Failed:
            pass
    finally:
        lib.jazmin_secrets_free(made)
    return wrong


def reader_cache():
    """JazminReaderCache through the C library (J-11): a reader kept open across opens, a change seen on the next
    open, clear() leaving the cache usable, and a file opened fresh afterwards. Gives the wrong."""
    wrong = []
    folder = Path(tempfile.mkdtemp(prefix="jazmin-c-cache-"))
    try:
        path = folder / "f.jzm"
        shutil.copyfile(SPEC / "fixtures" / "js-plain.jzm", path)
        options = as_json({"accessState": False})
        cache = ctypes.c_void_p()
        call(lib.jazmin_reader_cache_new, 10, ctypes.byref(cache))
        try:
            for _ in range(2): # opened twice: the second is the cached reader
                lease = ctypes.c_void_p()
                call(lib.jazmin_reader_cache_open, cache, text(str(path)), None, None, None, options, ctypes.byref(lease))
                if cache_count(lease) != 500:
                    wrong.append("a cached reader read the wrong number of rows")
                lib.jazmin_reader_cache_lease_free(lease)
            # A new version in the file's place is seen on the next open.
            shutil.copyfile(SPEC / "fixtures" / "js-appended.jzm", path)
            lease = ctypes.c_void_p()
            call(lib.jazmin_reader_cache_open, cache, text(str(path)), None, None, None, options, ctypes.byref(lease))
            if cache_count(lease) == 500:
                wrong.append("the cache did not see the file change on the next open")
            lib.jazmin_reader_cache_lease_free(lease)
            # clear() drops the cached readers but leaves the cache usable.
            lib.jazmin_reader_cache_clear(cache)
            lease = ctypes.c_void_p()
            call(lib.jazmin_reader_cache_open, cache, text(str(path)), None, None, None, options, ctypes.byref(lease))
            if cache_count(lease) == 0:
                wrong.append("the cache was not usable after clear()")
            lib.jazmin_reader_cache_lease_free(lease)
        finally:
            lib.jazmin_reader_cache_free(cache)
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    return wrong


def rows_of(path, **options):
    """The number of rows of the (single, unnamed) table of a plain or password file at path."""
    reader = ctypes.c_void_p()
    call(lib.jazmin_open_path, text(str(path)), options.get("key"), options.get("password"), None,
         as_json({"accessState": False}), ctypes.byref(reader))
    try:
        count = U64(0)
        call(lib.jazmin_count, reader, None, None, ctypes.byref(count))
        return count.value
    finally:
        lib.jazmin_reader_free(reader)


def compact():
    """jazmin_compact (spec 11.1): a copy of a fixture written again in full, with the size before and after, and what
    it did to each table, and still readable afterwards. A plain file, and a password file with a write option. Gives
    the wrong."""
    wrong = []
    keys = read_json(SPEC / "fixtures" / "keys.json")
    folder = Path(tempfile.mkdtemp(prefix="jazmin-c-compact-"))
    try:
        # A plain file: no key, no options. The size is read while the lock is held.
        plain = folder / "plain.jzm"
        shutil.copyfile(SPEC / "fixtures" / "js-plain.jzm", plain)
        before = plain.stat().st_size
        done = json.loads(given(lib.jazmin_compact, text(str(plain)), None, None, None))
        if [t["table"] for t in done["tables"]] != [""] or done["tables"][0]["rowCount"] != 500:
            wrong.append(f"compact: a plain file's tables were {done['tables']}, not one table of 500 rows")
        if done["bytesBefore"] != before or done["bytesAfter"] != plain.stat().st_size:
            wrong.append(f"compact: sizes {done['bytesBefore']}/{done['bytesAfter']} not {before}/{plain.stat().st_size}")
        if rows_of(plain) != 500:
            wrong.append("compact: a plain file did not read 500 rows afterwards")
        # A password file, with a write option: opened by its password and read back by it.
        secret = folder / "pw.jzm"
        shutil.copyfile(SPEC / "fixtures" / "js-password.jzm", secret)
        done = json.loads(given(lib.jazmin_compact, text(str(secret)), None, text(keys["password"]),
                                as_json({"compactIndexes": True})))
        if done["tables"][0]["rowCount"] != 500 or done["bytesAfter"] <= 0:
            wrong.append(f"compact: a password file gave {done['tables']} / {done['bytesAfter']}")
        if rows_of(secret, password=text(keys["password"])) != 500:
            wrong.append("compact: a password file did not read 500 rows afterwards")
        # An option that an update takes but a compaction does not is refused before the lock.
        try:
            given(lib.jazmin_compact, text(str(plain)), None, None, as_json({"removeTables": ["x"]}))
            wrong.append("compact: a row/share option was not refused")
        except Failed:
            pass
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    return wrong


def progress():
    """jazmin_writer_on_progress (roadmap item 4): a long write reports {stage, done, total}, and a callback that
    returns non-zero stops it, leaving nothing of a new file and a file being appended to as it was. Gives failures."""
    wrong = []
    columns = [{"name": "id", "type": "int"}, {"name": "name", "type": "string"}]
    rows = [{"id": i, "name": f"p{i}"} for i in range(2000)]
    stream = arrow_stream(columns, rows, batch=250)
    held = []  # the ctypes callbacks must outlive the calls that use them

    def recorder(seen):
        def record(_ctx, stage, done, total):
            seen.append((stage.decode("ascii"), done, total[0] if total else None))
            return 0
        callback = PROGRESS(record)
        held.append(callback)
        return callback

    def stopper():
        def stop(_ctx, _stage, _done, _total):
            return 1
        callback = PROGRESS(stop)
        held.append(callback)
        return callback

    folder = Path(tempfile.mkdtemp(prefix="jazmin-c-progress-"))
    try:
        # A new file reports its write: increasing `done`, a known stage, and no total (a writer does not know how many
        # rows are to come, spec/USER-GUIDE §16).
        seen = []
        made = folder / "reported.jzm"
        writer = ctypes.c_void_p()
        call(lib.jazmin_create, text(str(made)), None, None, None, as_json({"columns": columns, "chunkRows": 250}), ctypes.byref(writer))
        try:
            call(lib.jazmin_writer_on_progress, writer, recorder(seen), None)
            call(lib.jazmin_writer_rows, writer, None, b"insert", stream, len(stream))
            done = json.loads(given(lib.jazmin_writer_finish, writer))
        finally:
            lib.jazmin_writer_free(writer)
        if done[0]["rowCount"] != 2000:
            wrong.append(f"progress: a reported write made {done[0]['rowCount']} rows, not 2000")
        if not seen:
            wrong.append("progress: a long write reported nothing")
        if any(stage not in ("sort", "write", "indexes") for stage, _, _ in seen):
            wrong.append(f"progress: an unknown stage was reported: {seen}")
        writes = [at for stage, at, _ in seen if stage == "write"]
        if not writes:
            wrong.append(f"progress: no 'write' stage was reported: {seen}")
        elif writes != sorted(writes) or writes[-1] != 2000:
            wrong.append(f"progress: 'write' done was {writes}, not rising to 2000")
        if any(total is not None for _, _, total in seen):
            wrong.append(f"progress: a new file reported a total, which it does not know: {seen}")

        # A callback that returns non-zero stops a new file: the call is a validation error and nothing is at the path.
        stopped = folder / "stopped.jzm"
        writer = ctypes.c_void_p()
        call(lib.jazmin_create, text(str(stopped)), None, None, None, as_json({"columns": columns, "chunkRows": 250}), ctypes.byref(writer))
        why = None
        try:
            call(lib.jazmin_writer_on_progress, writer, stopper(), None)
            try:
                call(lib.jazmin_writer_rows, writer, None, b"insert", stream, len(stream))
                given(lib.jazmin_writer_finish, writer)
            except Failed as error:
                why = error.kind
        finally:
            lib.jazmin_writer_free(writer)
        if why != "validation":
            wrong.append(f"progress: a stopped new file gave {why}, not a validation error")
        if stopped.exists():
            wrong.append("progress: a stopped new file was left at its path")

        # A stopped append leaves the file as it was, byte for byte (spec 11.2).
        if not wrong:
            before = made.read_bytes()
            more = arrow_stream(columns, [{"id": i, "name": f"q{i}"} for i in range(2000, 2500)], batch=100)
            writer = ctypes.c_void_p()
            call(lib.jazmin_append, text(str(made)), None, None, None, as_json({"chunkRows": 100}), ctypes.byref(writer))
            why = None
            try:
                call(lib.jazmin_writer_on_progress, writer, stopper(), None)
                call(lib.jazmin_writer_rows, writer, None, b"insert", more, len(more))
                try:
                    given(lib.jazmin_writer_finish, writer)
                except Failed as error:
                    why = error.kind
            finally:
                lib.jazmin_writer_free(writer)
            if why != "validation":
                wrong.append(f"progress: a stopped append gave {why}, not a validation error")
            if made.read_bytes() != before:
                wrong.append("progress: a stopped append changed the file")
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    return wrong


def new_keys():
    """New keys for copies of the fixtures (spec 11.1, 7.6.6): every file with a key or a password is written again
    under another key and under a password, and every shared file under a new owner key. What each key read before,
    its new key reads after, and the old ones open nothing. Gives (files given a new key, shared files given a new
    owner key, grants followed to their new keys, failures as text)."""
    keys = read_json(SPEC / "fixtures" / "keys.json")
    people = [keys[name] for name in ("bob", "sally", "carol", "erin")]
    new_key = given(lib.jazmin_generate, b"key", None).decode("ascii")
    now = datetime.now(timezone.utc)
    rekeyed, owners, followed, wrong = 0, 0, 0, []
    with tempfile.TemporaryDirectory(prefix="jazmin-c-keys-") as folder:
        for fixture in sorted((SPEC / "fixtures").glob("*.jzm")):
            path = Path(folder) / fixture.name
            shutil.copyfile(fixture, path)
            before = seen(path, key=keys["key"])
            opened_with = {"key": keys["key"]}
            if before == "key":
                before, opened_with = seen(path, password=keys["password"]), {"password": keys["password"]}
            if isinstance(before, str):
                continue  # no key opens it (a file with none, or one made to be refused)
            with Reader(path, opened_with, from_memory=False) as reader:
                shared = reader.describe("access") is not None
            if not shared:
                # Another key, then a password, then what opened it at first: the rows are those there were each time.
                for opens in ({"key": new_key}, {"password": "battery staple"}, dict(opened_with)):
                    rounds = b'{"kdfIterations": 1000}' if "password" in opens else None
                    done = json.loads(given(lib.jazmin_rotate_key, text(str(path)), text(opened_with.get("key")), text(opened_with.get("password")),
                                            text(opens.get("key")), text(opens.get("password")), rounds))
                    if done != {"bytes": path.stat().st_size}:
                        wrong.append(f"new key [{fixture.name}]: the answer is {done}")
                    if seen(path, **opens) != before:
                        wrong.append(f"new key [{fixture.name}]: the rows are not those there were, with a new {list(opens)[0]}")
                    if seen(path, **opened_with) != "key":
                        wrong.append(f"new key [{fixture.name}]: what opened the file before still opens it")
                    opened_with = opens
                rekeyed += 1
                continue
            grants = grants_of(path, keys["key"])
            lasting = [g for g in grants if "expires" not in g or datetime.fromisoformat(g["expires"].replace("Z", "+00:00")) > now]
            read_by = {key_id(path, key): (key, seen(path, key=key)) for key in people if key_id(path, key)}
            made = ctypes.c_void_p()
            call(lib.jazmin_secrets_new, ctypes.byref(made))
            try:
                answer = given(lib.jazmin_rotate_owner_key, text(str(path)), text(keys["key"]), None, made).decode("utf-8")
                if any(mark in answer for mark in ("jzk1-", "jza1-", "jzu1-")):
                    wrong.append(f"new owner key [{fixture.name}]: a key or a token is in the answer")
                answer = json.loads(answer)
                owner = given(lib.jazmin_secrets_get, made, text(answer["ownerKey"])).decode("ascii")
                if [k["previous"] for k in answer["accessKeys"]] != [g["keyId"] for g in lasting]:
                    wrong.append(f"new owner key [{fixture.name}]: the keys are not those of the grants whose time has not passed, in their order")
                    continue
                if seen(path, key=owner) != before or seen(path, key=keys["key"]) != "key":
                    wrong.append(f"new owner key [{fixture.name}]: the new owner key does not read what the old one read, or the old one still opens the file")
                # The owner's list: each grant as it was, under its new key's id.
                ids = {k["previous"]: k["keyId"] for k in answer["accessKeys"]}
                if grants_of(path, owner) != [{**g, "keyId": ids[g["keyId"]]} for g in lasting]:
                    wrong.append(f"new owner key [{fixture.name}]: a grant is not as it was")
                for new in answer["accessKeys"]:
                    if (new.get("label"), new["mode"], new.get("expires")) != next((g.get("label"), g["mode"], g.get("expires")) for g in lasting if g["keyId"] == new["previous"]):
                        wrong.append(f"new owner key [{fixture.name}]: a key's label, kind or time is not its grant's")
                    if ("unlockToken" in new) != (new["mode"] == "online"):
                        wrong.append(f"new owner key [{fixture.name}]: an online key has no new token, or another key has one")
                    if new["previous"] not in read_by:
                        continue  # an online key, or one of no person of keys.json
                    old, read = read_by[new["previous"]]
                    key = given(lib.jazmin_secrets_get, made, text(new["key"])).decode("ascii")
                    if seen(path, key=key) != read or seen(path, key=old) == read:
                        wrong.append(f"new owner key [{fixture.name}]: a new access key does not read what the old one read, or the old one still does")
                    followed += 1
                owners += 1
            finally:
                lib.jazmin_secrets_free(made)
        left = sorted(p.name for p in Path(folder).iterdir() if p.suffix != ".jzm")
        if left:
            wrong.append(f"new keys: left beside the files: {left}")
    return rekeyed, owners, followed, wrong


def json_read(entry, path, source):
    """What the library makes of a `reads` entry of the JSON vectors, in the entry's own form: the columns and rows of
    the file its JSON makes, and that file as CSV; or the error. `source`: the path of a file holding the entry's
    bytes, so the JSON is streamed from disk (data NULL, len 0); None gives it as bytes (data and len). An entry of
    `bytes` holds the bytes of a file as hex, which need not be UTF-8."""
    data = bytes.fromhex(entry["hex"]) if "hex" in entry else entry["json"].encode("utf-8")
    try:
        if entry["name"].startswith("columns given"):
            # The JSON vectors give the columns with their nullability, and those are the answer's too.
            columns = entry["columns"]
        else:
            detect = {"detectDates": entry["detectDates"]} if "detectDates" in entry else None
            if source is None:
                columns = json.loads(given(lib.jazmin_json_columns, data, len(data), None, as_json(detect)))
            else:
                columns = json.loads(given(lib.jazmin_json_columns, None, 0, text(str(source)), as_json(detect)))
        writer = ctypes.c_void_p()
        call(lib.jazmin_create, text(str(path)), None, None, None, as_json({"columns": columns}), ctypes.byref(writer))
        try:
            if source is None:
                call(lib.jazmin_writer_json, writer, None, b"insert", None, data, len(data))
            else:
                call(lib.jazmin_writer_json, writer, None, b"insert", text(str(source)), None, 0)
            done = json.loads(given(lib.jazmin_writer_finish, writer))
        finally:
            lib.jazmin_writer_free(writer)
    except Failed as error:
        return {"error": str(error)} if error.kind == "validation" else {"error": f"a {error.kind} error: {error}"}
    with Reader(path, {}, from_memory=False) as reader:
        columns = [{n: c[n] for n in ("name", "type", "nullable")} for c in reader.table(None)["columns"]]
        return {"columns": columns, "rows": done[0]["rowCount"], "written": reader.csv()[0]}


def json_vectors():
    """The JSON vectors (spec/conformance/json.json, spec 10.1): what JSON gives. Each entry is read both as bytes
    (data and len) and streamed from a file on disk (from_path), which must give the same answer. Gives (reads run,
    failures as text)."""
    vectors = read_json(SPEC / "conformance" / "json.json")
    wrong, run = [], 0
    reads = vectors["reads"] + vectors["bytes"]
    if sum(entry.get("error") == "JSON is not UTF-8 text" for entry in vectors["bytes"]) < 150:
        wrong.append("json: the files that are not UTF-8 are not in the vectors")
    with tempfile.TemporaryDirectory(prefix="jazmin-c-json-") as folder:
        for n, entry in enumerate(reads):
            data = bytes.fromhex(entry["hex"]) if "hex" in entry else entry["json"].encode("utf-8")
            on_disk = Path(folder) / f"source-{n}.json"
            on_disk.write_bytes(data)
            expected = {name: entry[name] for name in ("columns", "rows", "written", "error") if name in entry}
            if "error" in expected:
                expected = {"error": OWN_WORDS.get(expected["error"], expected["error"])}
            # As bytes, then streamed from the file: the same answer either way.
            for source in (None, on_disk):
                run += 1
                how = "bytes" if source is None else "from_path"
                path = Path(folder) / f"read-{n}-{how}.jzm"
                answer = json_read(entry, path, source)
                if answer != expected:
                    wrong.append(f"json read '{entry['name']}' ({how}): {short(answer)}, expected {short(expected)}")
                if "error" in answer and path.exists():
                    wrong.append(f"json read '{entry['name']}' ({how}): a file is left of text that was refused")
    return run, wrong


def xml_read(entry, path, source):
    """The success answer for a `reads` entry of the XML vectors: the columns and rows of the file its XML makes, and
    that file as CSV. `source`: the path of a file holding the entry's bytes, so the XML is streamed from disk (data
    NULL, len 0); None gives it as bytes (data and len). Raises Failed when the text is refused."""
    data = bytes.fromhex(entry["hex"]) if "hex" in entry else entry["xml"].encode("utf-8")
    if entry["name"].startswith("columns given"):
        # The XML vectors give the columns with their nullability, and those are the answer's too.
        columns = entry["columns"]
    else:
        infer = {"inferTypes": entry["inferTypes"]} if "inferTypes" in entry else None
        if source is None:
            columns = json.loads(given(lib.jazmin_xml_columns, data, len(data), None, as_json(infer)))
        else:
            columns = json.loads(given(lib.jazmin_xml_columns, None, 0, text(str(source)), as_json(infer)))
    writer = ctypes.c_void_p()
    call(lib.jazmin_create, text(str(path)), None, None, None, as_json({"columns": columns}), ctypes.byref(writer))
    try:
        if source is None:
            call(lib.jazmin_writer_xml, writer, None, b"insert", None, data, len(data))
        else:
            call(lib.jazmin_writer_xml, writer, None, b"insert", text(str(source)), None, 0)
        done = json.loads(given(lib.jazmin_writer_finish, writer))
    finally:
        lib.jazmin_writer_free(writer)
    with Reader(path, {}, from_memory=False) as reader:
        columns = [{n: c[n] for n in ("name", "type", "nullable")} for c in reader.table(None)["columns"]]
        return {"columns": columns, "rows": done[0]["rowCount"], "written": reader.csv()[0]}


def xml_vectors():
    """The XML vectors (spec/conformance/xml.json, spec 10.3): what XML text gives. Each entry is read both as bytes
    (data and len) and streamed from a file on disk (from_path), which must give the same answer. An entry is one of
    three kinds: `"refused": true` is refused with any validation error (the parser's words, not compared); `"error"`
    gives the exact message; else the columns, rows and CSV text are compared. Gives (reads run, failures as text)."""
    vectors = read_json(SPEC / "conformance" / "xml.json")
    wrong, run = [], 0
    reads = vectors["reads"] + vectors["bytes"]
    if sum(entry.get("error") == "XML is not UTF-8 text" for entry in vectors["bytes"]) < 83:
        wrong.append("xml: the files that are not UTF-8 are not in the vectors")
    with tempfile.TemporaryDirectory(prefix="jazmin-c-xml-") as folder:
        for n, entry in enumerate(reads):
            data = bytes.fromhex(entry["hex"]) if "hex" in entry else entry["xml"].encode("utf-8")
            on_disk = Path(folder) / f"source-{n}.xml"
            on_disk.write_bytes(data)
            # As bytes, then streamed from the file: the same answer either way.
            for source in (None, on_disk):
                run += 1
                how = "bytes" if source is None else "from_path"
                path = Path(folder) / f"read-{n}-{how}.jzm"
                try:
                    answer = xml_read(entry, path, source)
                except Failed as error:
                    if entry.get("refused"):
                        if error.kind != "validation":
                            wrong.append(f"xml read '{entry['name']}' ({how}): a {error.kind} error: {error}, expected a refusal")
                    elif "error" in entry:
                        got = str(error) if error.kind == "validation" else f"a {error.kind} error: {error}"
                        want = OWN_WORDS.get(entry["error"], entry["error"])
                        if got != want:
                            wrong.append(f"xml read '{entry['name']}' ({how}): refused with '{got}', expected '{want}'")
                    else:
                        wrong.append(f"xml read '{entry['name']}' ({how}): a {error.kind} error: {error}")
                    if path.exists():
                        wrong.append(f"xml read '{entry['name']}' ({how}): a file is left of text that was refused")
                    continue
                if entry.get("refused") or "error" in entry:
                    wrong.append(f"xml read '{entry['name']}' ({how}): {short(answer)}, expected a refusal")
                    continue
                expected = {"columns": entry["columns"], "rows": entry["rows"], "written": entry["written"]}
                if answer != expected:
                    wrong.append(f"xml read '{entry['name']}' ({how}): {short(answer)}, expected {short(expected)}")
    return run, wrong


def shape_schema():
    """jazmin_shape_schema and jazmin_saved_shape_schema (#623): the JSON Schema (draft 2020-12) of a shape and of a
    saved shape, which must equal what the core (and so the JavaScript and .NET libraries) give. Uses the shared
    js-shapes-key.jzm fixture, opened with the owner key from keys.json (published on purpose). Gives the wrong."""
    wrong = []
    draft = "https://json-schema.org/draft/2020-12/schema"
    owner = read_json(SPEC / "fixtures" / "keys.json")["key"]
    with Reader(SPEC / "fixtures" / "js-shapes-key.jzm", {"key": owner}, from_memory=False) as reader:
        def schema_of(shape):
            return json.loads(given(lib.jazmin_shape_schema, reader.handle, as_json(shape)))

        def saved(name):
            return json.loads(given(lib.jazmin_saved_shape_schema, reader.handle, text(name)))

        first = reader.table(None)["name"]
        # A shape with a $one link over the first table: an array whose items hold a nullable object for the link
        # (the same shape the JavaScript and Python tests describe).
        linked = {"$rows": {"id": "id", "country": {"$from": "countries", "$on": {"country": "country"}, "$one": {"people": "people"}}}}
        schema = schema_of(linked)
        if schema.get("$schema") != draft:
            wrong.append(f"shape schema: $schema is {schema.get('$schema')!r}, not the draft 2020-12 URL")
        if schema.get("type") != "array":
            wrong.append(f"shape schema: a $rows shape is {schema.get('type')!r}, not an array")
        else:
            country = schema["items"]["properties"]["country"]
            if country.get("type") != ["object", "null"]:  # a $one link is the linked object, or null
                wrong.append(f"shape schema: a $one link is {country.get('type')!r}, not [object, null]")
        # Every saved shape by name equals the same shape given directly (when it reads the first table, as the
        # direct call does), and carries the draft $schema — as JavaScript's shapeSchema(r, name) does.
        for s in reader.describe("shapes"):
            by_name = saved(s["name"])
            if by_name.get("$schema") != draft:
                wrong.append(f"shape schema: saved '{s['name']}' has no draft $schema")
            if s.get("table") in (None, first) and by_name != schema_of(s["shape"]):
                wrong.append(f"shape schema: saved '{s['name']}' differs from its shape given directly")
        # A saved shape that is not there is a validation error that names it.
        try:
            given(lib.jazmin_saved_shape_schema, reader.handle, text("Nope"))
            wrong.append("shape schema: a missing saved shape was not refused")
        except Failed as error:
            if error.kind != "validation" or "Nope" not in str(error):
                wrong.append(f"shape schema: a missing saved shape gave {error.kind}: {error}")
        # A shape that is not an object is refused, as the core checks it.
        try:
            given(lib.jazmin_shape_schema, reader.handle, as_json(["id"]))
            wrong.append("shape schema: a non-object shape was not refused")
        except Failed as error:
            if error.kind != "validation":
                wrong.append(f"shape schema: a non-object shape gave a {error.kind} error")
    return wrong


def json_schema():
    """jazmin_json_schema (J-8): one row of a table as a JSON Schema (draft 2020-12), from the table's columns. Every
    fixture in the shared golden spec/conformance/json-schema.json must give its named schema byte-for-byte, the same
    text the core, JavaScript and .NET libraries give. A fixture not yet written (cross-writer) is skipped. The wrong."""
    wrong = []
    golden = read_json(SPEC / "conformance" / "json-schema.json")
    schemas = golden["schemas"]
    for entry in golden["fixtures"]:
        path = SPEC / "fixtures" / entry["file"]
        if not path.exists():
            continue
        table = entry.get("table")
        where = f"{entry['file']}{f' (table {table})' if table else ''}"
        with Reader(path, {}, from_memory=False) as reader:
            schema = json.loads(given(lib.jazmin_json_schema, reader.handle, text(table)))
        if schema != schemas[entry["schema"]]:
            wrong.append(f"json schema of {where}: {short(schema)}, expected the golden '{entry['schema']}'")
    return wrong


def verify_quick():
    """jazmin_verify_quick (#626, roadmap item 8): a quick whole-file check that reads each section's CRC-32, envelope
    and codec without decompressing it. On a clean file it must give the very same Verified as jazmin_verify (same
    shape and bytes), for a plain file and for a compressed one. Gives the wrong."""
    wrong = []
    for file in ("js-plain.jzm", "js-brotli.jzm"):
        with Reader(SPEC / "fixtures" / file, {}, from_memory=False) as reader:
            full = json.loads(given(lib.jazmin_verify, reader.handle))
            quick = json.loads(given(lib.jazmin_verify_quick, reader.handle))
        if set(quick) != {"checkedBy", "sections", "bytes", "unusedBytes", "publisherBytes"}:
            wrong.append(f"verify quick [{file}]: the result shape is {sorted(quick)}")
        if quick != full:
            wrong.append(f"verify quick [{file}]: {short(quick)} differs from the full check {short(full)}")
    return wrong


def open_file():
    """jazmin_open_file / jazmin_file_next / jazmin_file_free (roadmap Tier-2 item 7): a single stored file streamed
    block by block, holding about one block at a time. The blocks join back to exactly what jazmin_read_file gives,
    and the end is an empty buffer. js-files-key.jzm holds docs/za.bin (600,000 bytes, more than one 256 KiB block).
    Gives the wrong."""
    wrong = []
    key = read_json(SPEC / "fixtures" / "keys.json")["key"]

    def blocks_of(reader, path):
        """Every block of a stored file, read to the empty-buffer end, with the stream then freed."""
        chunks = []
        stream = ctypes.c_void_p()
        call(lib.jazmin_open_file, reader.handle, text(path), ctypes.byref(stream))
        try:
            while True:
                out = Buffer()
                call(lib.jazmin_file_next, stream, ctypes.byref(out))
                length = out.len
                if length:
                    chunks.append(ctypes.string_at(out.data, length))
                lib.jazmin_buffer_free(ctypes.byref(out))
                if length == 0:
                    break  # the empty buffer that ends the stream
        finally:
            lib.jazmin_file_free(stream)
        return chunks

    with Reader(SPEC / "fixtures" / "js-files-key.jzm", {"key": key}, from_memory=False) as reader:
        whole = given(lib.jazmin_read_file, reader.handle, text("docs/za.bin"), 0, END)
        blocks = blocks_of(reader, "docs/za.bin")
        if len(blocks) <= 1:
            wrong.append(f"open file: docs/za.bin came in {len(blocks)} block(s), not more than one")
        if any(len(block) > 256 * 1024 for block in blocks):
            wrong.append("open file: a block was larger than 256 KiB")
        if b"".join(blocks) != whole:
            wrong.append("open file: the blocks joined do not equal jazmin_read_file")
        # A short file is one block, and an empty file no block.
        short_file = blocks_of(reader, "index.html")
        if b"".join(short_file) != given(lib.jazmin_read_file, reader.handle, text("index.html"), 0, END):
            wrong.append("open file: a short file streamed does not equal jazmin_read_file")
        if blocks_of(reader, "empty.txt"):
            wrong.append("open file: an empty file gave a block")
        # A path this key does not see is refused up front, before any block, as jazmin_read_file is.
        try:
            stream = ctypes.c_void_p()
            call(lib.jazmin_open_file, reader.handle, text("docs/none.bin"), ctypes.byref(stream))
            lib.jazmin_file_free(stream)
            wrong.append("open file: a path the key does not see was not refused")
        except Failed as error:
            if error.kind != "validation":
                wrong.append(f"open file: a missing path gave a {error.kind} error")
    return wrong


def enriched_files():
    """Per-file embedded-file enrichment (spec 6.8, format 1.7, roadmap "Embedded files"): a shared file's per-group
    actions and a page, authored through jazmin_writer_file and read back through jazmin_describe; the cross-library
    fixtures read (interop); and the refusal of enrichment on a file that is not shared. Gives the wrong."""
    wrong = []
    keys = read_json(SPEC / "fixtures" / "keys.json")
    columns = [{"name": "id", "type": "int", "nullable": False}, {"name": "country", "type": "string", "nullable": False}]
    # The enrichment every library writes and the others read: report.html is seen through two groups whose actions
    # differ, and is a page. The owner reads all three members back.
    group_actions = {"ZA": {"print": False, "pdf": False}, "template": {"print": True}}
    page = {"title": "Report", "order": 2}

    # (a) Author a shared file through the library, then read the enrichment back with the owner key.
    with tempfile.TemporaryDirectory(prefix="jazmin-c-enriched-") as folder:
        path = Path(folder) / "enriched.jzm"
        options = {
            "columns": columns,
            "access": {"partitionBy": "country", "grants": [{"key": "bob", "rows": ["ZA"], "files": ["template"]}]},
            "package": {"entry": "index.html", "title": "Enriched"},
        }
        secrets = ctypes.c_void_p()
        call(lib.jazmin_secrets_new, ctypes.byref(secrets))
        call(lib.jazmin_secrets_set, secrets, text("bob"), text(keys["bob"]))
        writer = ctypes.c_void_p()
        try:
            call(lib.jazmin_create, text(str(path)), text(keys["key"]), None, secrets, as_json(options), ctypes.byref(writer))
        finally:
            lib.jazmin_secrets_free(secrets)
        try:
            call(lib.jazmin_writer_file, writer, as_json({"path": "index.html"}), b"<h1>Enriched</h1>", 17, None)
            report = {"path": "report.html", "groups": ["ZA", "template"], "groupActions": group_actions, "page": page}
            call(lib.jazmin_writer_file, writer, as_json(report), b"<h1>Report</h1>", 15, None)
            stream = arrow_stream(columns, [{"id": i, "country": ["ZA", "BW", "NA"][i % 3]} for i in range(30)])
            call(lib.jazmin_writer_rows, writer, None, b"insert", stream, len(stream))
            given(lib.jazmin_writer_finish, writer)
        finally:
            lib.jazmin_writer_free(writer)
        with Reader(path, {"key": keys["key"]}, from_memory=False) as reader:
            files = {f["path"]: f for f in reader.describe("files")}
            report = files.get("report.html", {})
            if report.get("groups") != ["ZA", "template"]:
                wrong.append(f"enriched author: groups {report.get('groups')}")
            if report.get("groupActions") != group_actions:
                wrong.append(f"enriched author: groupActions {report.get('groupActions')}")
            if report.get("page") != page:
                wrong.append(f"enriched author: page {report.get('page')}")
            # A file with no enrichment reports neither groupActions nor page (describe is unchanged for it).
            index = files.get("index.html", {})
            if "groupActions" in index or "page" in index:
                wrong.append(f"enriched author: index.html carries enrichment {short(index)}")
            if index.get("groups") != ["*"]:
                wrong.append(f"enriched author: index.html groups {index.get('groups')}")

    # (b) The cross-library fixtures each carry the same enrichment: read them with the owner key (interop proof).
    for fixture in ("rust-files-enriched.jzm", "js-files-enriched.jzm"):
        with Reader(SPEC / "fixtures" / fixture, {"key": keys["key"]}, from_memory=False) as reader:
            report = next((f for f in reader.describe("files") if f["path"] == "report.html"), {})
            if report.get("groups") != ["ZA", "template"]:
                wrong.append(f"enriched [{fixture}]: groups {report.get('groups')}")
            if report.get("groupActions") != group_actions:
                wrong.append(f"enriched [{fixture}]: groupActions {report.get('groupActions')}")
            if report.get("page") != page:
                wrong.append(f"enriched [{fixture}]: page {report.get('page')}")

    # (c) group_actions and a page need an access-controlled file: a file that is not shared refuses them.
    with tempfile.TemporaryDirectory(prefix="jazmin-c-enriched-no-") as folder:
        path = Path(folder) / "plain.jzm"
        writer = ctypes.c_void_p()
        call(lib.jazmin_create, text(str(path)), None, None, None, as_json({"columns": columns[:1]}), ctypes.byref(writer))
        try:
            for bad in ({"path": "a.html", "groupActions": {"ZA": {"print": False}}}, {"path": "b.html", "page": page}):
                try:
                    call(lib.jazmin_writer_file, writer, as_json(bad), b"<p/>", 4, None)
                    wrong.append(f"enriched non-shared: {sorted(k for k in bad if k != 'path')} was not refused")
                except Failed as error:
                    if error.kind != "validation":
                        wrong.append(f"enriched non-shared: {sorted(k for k in bad if k != 'path')} gave a {error.kind} error")
        finally:
            lib.jazmin_writer_free(writer)
    return wrong


TX_COLUMNS = [
    {"name": "id", "type": "int", "nullable": False},
    {"name": "name", "type": "string", "nullable": True},
    {"name": "country", "type": "string", "nullable": True},
]
NOW = 1766232000000  # a fixed time, so two writes of the same rows give the same bytes


def tx_base(path):
    """A plain, unsorted file with ids 1..6 (id 3 in country NA), written through the library."""
    rows = [{"id": n, "name": f"p{n}", "country": "NA" if n == 3 else "ZA"} for n in range(1, 7)]
    writer = ctypes.c_void_p()
    call(lib.jazmin_create, text(str(path)), None, None, None, as_json({"columns": TX_COLUMNS}), ctypes.byref(writer))
    try:
        stream = arrow_stream(TX_COLUMNS, rows)
        call(lib.jazmin_writer_rows, writer, None, b"insert", stream, len(stream))
        json.loads(given(lib.jazmin_writer_finish, writer))
    finally:
        lib.jazmin_writer_free(writer)


def tx_rows(columns, rows):
    return arrow_stream(columns, rows)


def transactions():
    """Transactions through the C interface (docs/design/transactions.md): a committed batch is byte-for-byte a single
    append of the merged rows; a clash leaves the file untouched; rollback, a spent handle, and no lock until commit."""
    wrong = []
    inserts = [{"id": n, "name": "ins", "country": "ZA"} for n in (100, 101, 102)]
    upserts = [{"id": 2, "name": "upd", "country": "ZA"}]  # id 2 exists: an update, not a new row
    options = {"keyColumns": ["id"], "now": NOW}
    with tempfile.TemporaryDirectory(prefix="jazmin-c-tx-") as folder:
        folder = Path(folder)

        # 1) Byte-equality: a transaction of three calls (insert, upsert, delete) equals one append of the merged rows.
        by_tx, by_append = folder / "tx.jzm", folder / "append.jzm"
        tx_base(by_tx)
        shutil.copyfile(by_tx, by_append)
        txn = ctypes.c_void_p()
        call(lib.jazmin_begin_append, text(str(by_tx)), None, None, None, as_json(options), ctypes.byref(txn))
        try:
            ins = tx_rows(TX_COLUMNS, inserts)
            ups = tx_rows(TX_COLUMNS, upserts)
            call(lib.jazmin_transaction_rows, txn, None, b"insert", ins, len(ins))
            call(lib.jazmin_transaction_rows, txn, None, b"upsert", ups, len(ups))
            call(lib.jazmin_transaction_delete, txn, None, as_json({"country": "NA"}))
            tx_done = json.loads(given(lib.jazmin_transaction_commit, txn))
        finally:
            lib.jazmin_transaction_free(txn)
        # The same change as one append: insert and upsert as its two streams, delete and now as its options.
        writer = ctypes.c_void_p()
        call(lib.jazmin_append, text(str(by_append)), None, None, None, as_json({**options, "delete": {"country": "NA"}}), ctypes.byref(writer))
        try:
            call(lib.jazmin_writer_rows, writer, None, b"insert", ins, len(ins))
            call(lib.jazmin_writer_rows, writer, None, b"upsert", ups, len(ups))
            ap_done = json.loads(given(lib.jazmin_writer_finish, writer))
        finally:
            lib.jazmin_writer_free(writer)
        if by_tx.read_bytes() != by_append.read_bytes():
            wrong.append("a committed transaction is not byte-for-byte a single append of the merged rows")
        if tx_done != ap_done:
            wrong.append(f"the commit result {tx_done} is not the append result {ap_done}")
        if not (tx_done[0]["inserted"] == 3 and tx_done[0]["updated"] == 1 and tx_done[0]["deleted"] == 1 and tx_done[0]["rowCount"] == 8):
            wrong.append(f"the commit counts are wrong: {tx_done}")
        if Path(str(by_tx) + ".lock").exists():
            wrong.append("the lock was not given back after commit")

        # 2) Clash: a delete that matches a row an earlier call adds is refused, and the file is left as it was.
        clash = folder / "clash.jzm"
        tx_base(clash)
        before = clash.read_bytes()
        txn = ctypes.c_void_p()
        call(lib.jazmin_begin_append, text(str(clash)), None, None, None, as_json(options), ctypes.byref(txn))
        try:
            one = tx_rows(TX_COLUMNS, [{"id": 200, "name": "x", "country": "ZA"}])
            call(lib.jazmin_transaction_rows, txn, None, b"insert", one, len(one))
            call(lib.jazmin_transaction_delete, txn, None, as_json({"id": 200}))
            try:
                given(lib.jazmin_transaction_commit, txn)
                wrong.append("a clashing commit was not refused")
            except Failed as error:
                if error.kind != "validation":
                    wrong.append(f"a clashing commit gave a {error.kind} error, not validation")
            if clash.read_bytes() != before:
                wrong.append("a clashing commit changed the file")
            # The handle is spent after a failed commit: a further call is refused.
            try:
                call(lib.jazmin_transaction_rows, txn, None, b"insert", one, len(one))
                wrong.append("a call after a failed commit was not refused")
            except Failed as error:
                if error.kind != "validation":
                    wrong.append(f"a call after a failed commit gave a {error.kind} error, not validation")
        finally:
            lib.jazmin_transaction_free(txn)

        # 3) Rollback discards the calls and writes nothing; a spent handle refuses further calls.
        back = folder / "rollback.jzm"
        tx_base(back)
        before = back.read_bytes()
        txn = ctypes.c_void_p()
        call(lib.jazmin_begin_append, text(str(back)), None, None, None, as_json(options), ctypes.byref(txn))
        try:
            one = tx_rows(TX_COLUMNS, [{"id": 300, "name": "y", "country": "ZA"}])
            call(lib.jazmin_transaction_rows, txn, None, b"insert", one, len(one))
            call(lib.jazmin_transaction_rollback, txn)
            if back.read_bytes() != before:
                wrong.append("a rolled-back transaction changed the file")
            try:
                call(lib.jazmin_transaction_rollback, txn)
                wrong.append("a second rollback was not refused")
            except Failed:
                pass
        finally:
            lib.jazmin_transaction_free(txn)

        # 4) No lock until commit: another append can run while a transaction is still collecting its calls.
        live = folder / "live.jzm"
        tx_base(live)
        txn = ctypes.c_void_p()
        call(lib.jazmin_begin_append, text(str(live)), None, None, None, as_json(options), ctypes.byref(txn))
        try:
            one = tx_rows(TX_COLUMNS, [{"id": 400, "name": "z", "country": "ZA"}])
            call(lib.jazmin_transaction_rows, txn, None, b"insert", one, len(one))
            # The transaction holds no lock: a plain append of the same file succeeds here.
            writer = ctypes.c_void_p()
            call(lib.jazmin_append, text(str(live)), None, None, None, as_json({"now": NOW}), ctypes.byref(writer))
            other = tx_rows(TX_COLUMNS, [{"id": 500, "name": "w", "country": "ZA"}])
            call(lib.jazmin_writer_rows, writer, None, b"insert", other, len(other))
            json.loads(given(lib.jazmin_writer_finish, writer))
            lib.jazmin_writer_free(writer)
            # And the transaction still commits afterwards, on top of that append.
            json.loads(given(lib.jazmin_transaction_commit, txn))
            with Reader(live, {}, from_memory=False) as reader:
                if reader.table(None)["rowCount"] != 8:  # 6 + id 500 + id 400
                    wrong.append("the file after an interleaved append and commit has the wrong row count")
        finally:
            lib.jazmin_transaction_free(txn)

        # 5) A spent handle after a successful commit refuses further calls.
        done_path = folder / "spent.jzm"
        tx_base(done_path)
        txn = ctypes.c_void_p()
        call(lib.jazmin_begin_append, text(str(done_path)), None, None, None, as_json(options), ctypes.byref(txn))
        try:
            one = tx_rows(TX_COLUMNS, [{"id": 600, "name": "s", "country": "ZA"}])
            call(lib.jazmin_transaction_rows, txn, None, b"insert", one, len(one))
            json.loads(given(lib.jazmin_transaction_commit, txn))
            try:
                call(lib.jazmin_transaction_rows, txn, None, b"insert", one, len(one))
                wrong.append("a call after a committed transaction was not refused")
            except Failed:
                pass
        finally:
            lib.jazmin_transaction_free(txn)
    return wrong


def main():
    known = sorted(path.name for path in (SPEC / "conformance" / "cases").iterdir())
    assert known == sorted([*LEVELS, "write", "sequences"]), f"a level this does not know: {known}"
    failures = 0
    for level in [] if sys.argv[2:] == ["write"] else LEVELS:
        cases = [case for path in sorted((SPEC / "conformance" / "cases" / level).glob("*.json")) for case in read_json(path)["cases"]]
        assert cases, level
        wrong = []
        for case in cases:
            for i, file in enumerate(case["files"]):
                why = failure(case, file, from_memory=i % 2 == 1)  # by path, and from memory, in turn
                if why:
                    wrong.append(f"{case['id']} [{file}]: {why}")
        print(f"level {level}: {len(cases) - len({w.split(' ')[0] for w in wrong})} of {len(cases)} cases pass")
        print("\n".join(wrong), end="\n" if wrong else "")
        failures += len(wrong)
    cases, wrong = write_level()
    assert len(cases) >= 15, len(cases)
    print(f"level write: {len(cases) - len({w.split(' ')[0].rstrip(':') for w in wrong})} of {len(cases)} cases pass")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)
    written, checked, wrong = sequences_as_written()
    assert written >= 70 and checked >= 70, (written, checked)
    print(f"level sequences: {written} files written, {checked} cases with every step and check done, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)
    grown_columns()
    print("an append that gives a column a new field: its rows are read back")
    reads, writes, wrong = csv_vectors()
    assert reads >= 279 and writes >= 29, (reads, writes)
    print(f"csv: {reads} texts and files of bytes read and {writes} files written, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)
    reads, wrong = json_vectors()
    assert reads >= 200, reads
    print(f"json: {reads} texts and files of bytes read, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)
    run, wrong = xml_vectors()
    assert run >= 480, run
    print(f"xml: {run} reads (each as bytes and streamed from a file), {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)
    rekeyed, owners, followed, wrong = new_keys()
    assert rekeyed >= 10 and owners >= 20 and followed >= 20, (rekeyed, owners, followed)
    print(f"new keys: {rekeyed} files under another key and a password, {owners} shared files under a new owner key "
          f"with {followed} grants followed to their new keys, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)

    wrong = reader_lifecycle()
    print(f"reader lifecycle: changed()/refresh() over a written file, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)

    wrong = reader_cache()
    print(f"reader cache: a reader kept open across opens, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)

    wrong = owner_service()
    print(f"owner key service: inspect, key ids, unlock tokens of keys and locks, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)

    wrong = compact()
    print(f"compact: a file written again in full, with its sizes, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)

    wrong = progress()
    print(f"progress: a long write reports its steps and a callback stops it, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)

    wrong = shape_schema()
    print(f"shape schema: the JSON Schema of a shape and of a saved shape, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)

    wrong = json_schema()
    print(f"json schema: one row of a table as a JSON Schema, against the golden, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)

    wrong = verify_quick()
    print(f"verify quick: a quick whole-file check agrees with the full check, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)

    wrong = open_file()
    print(f"open file: a stored file streamed block by block joins back to jazmin_read_file, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)

    wrong = enriched_files()
    print(f"enriched files: per-group actions and a page authored and read back, and the fixtures read, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)

    wrong = transactions()
    print(f"transactions: a committed batch equals one append, a clash leaves the file, lifecycle holds, {len(wrong)} wrong")
    print("\n".join(wrong), end="\n" if wrong else "")
    failures += len(wrong)
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
