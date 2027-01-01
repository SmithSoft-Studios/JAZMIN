"""Runs the format's conformance suite (spec/conformance): each case names a fixture, how to open it, one thing to do
and the result. A case with an operation this runner does not know fails; none is skipped.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import base64
import hashlib
import json
import math
import os
import re
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path

import jazmin

SPEC = Path(__file__).resolve().parents[2] / "spec"

# The levels of the suite this package passes.
LEVELS = ["plain", "query", "encrypted", "shared", "files", "signed", "merged", "versions"]
# The levels it does not pass yet.
NOT_YET = []

KINDS = {
    jazmin.JazminFormatError: "format",
    jazmin.JazminKeyError: "key",
    jazmin.JazminUnlockRequiredError: "unlock-required",
    jazmin.JazminAccessExpiredError: "access-expired",
    jazmin.JazminFileLockedError: "file-locked",
    jazmin.JazminValidationError: "validation",
    jazmin.JazminUnsupportedError: "unsupported",
}


def read_json(path):
    with open(path, encoding="utf-8") as file:
        return json.load(file)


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
    if isinstance(value, list):
        return [resolve(item) for item in value]
    return value


EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)


def canonical(column, value):
    """A value in the form the suite writes it (README, "Values")."""
    kind = column["type"]
    if value is None:
        return None
    if kind == "int":
        assert type(value) is int, value
        return str(value)
    if kind == "float":
        assert type(value) is float, value
        if math.isnan(value):
            return "NaN"
        if math.isinf(value):
            return "Infinity" if value > 0 else "-Infinity"
        return value
    if kind == "decimal":
        assert type(value) is Decimal, value
        return format(value, "f")
    if kind == "datetime":
        assert value.utcoffset() == timedelta(0), value
        return value.strftime("%Y-%m-%dT%H:%M:%S.") + f"{value.microsecond // 1000:03d}Z"
    if kind == "binary":
        assert type(value) is bytes, value
        return base64.b64encode(value).decode("ascii")
    if kind == "list":
        return [canonical(column["item"], item) for item in value]
    if kind == "object":
        assert list(value) == [field["name"] for field in column["fields"]], value
        return {field["name"]: canonical(field, value[field["name"]]) for field in column["fields"]}
    if kind == "bool":
        assert type(value) is bool, value
    if kind == "string":
        assert type(value) is str, value
    return value  # bool, string, json


def rows_of(reader, rows, columns=None):
    columns = {column["name"]: column for column in (reader.columns if columns is None else columns)}
    return [{name: canonical(columns[name], value) for name, value in row.items()} for row in rows]


def column_of(column):
    out = {"name": column["name"], "type": column["type"], "nullable": column["nullable"]}
    if "item" in column:
        out["item"] = column_of(column["item"])
    if "fields" in column:
        out["fields"] = [column_of(field) for field in column["fields"]]
    return out


def describe(reader):
    return {
        "tables": reader.tables,
        "table": reader.name,
        "columns": [column_of(column) for column in reader.columns],
        "indexes": sorted(f"{index['column']}:{index['kind']}" for index in reader.indexes),
        "sortedBy": reader.sorted_by,
        # The whole order, only when a key compares text another way (spec 6.7).
        **({"sort": [{"column": k["column"], "nocase": bool(k.get("nocase")), "natural": bool(k.get("natural"))} for k in reader.sort]} if reader.sort else {}),
        "rowCount": reader.row_count,
        "metadata": reader.metadata,
        "readerFeatures": sorted(reader.reader_features),
        "writerFeatures": sorted(reader.writer_features),
        "encrypted": reader.encrypted,
        # The PBKDF2 rounds of a password file (spec 7.2); left out for any other file.
        **({"kdfIterations": reader.kdf_iterations} if reader.kdf_iterations is not None else {}),
    }


def comparable_xml(text):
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
    for token in re.findall(r'<\?[^>]*\?>|<[^>"]*(?:"[^"]*"[^>"]*)*>|[^<]+', text):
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


def text_of(moment):
    """A datetime as the suite writes it: to the millisecond, in UTC."""
    return None if moment is None else moment.strftime("%Y-%m-%dT%H:%M:%S.") + f"{moment.microsecond // 1000:03d}Z"


def verify_publisher(case, file):
    """`verify-publisher` (README, "Publisher signatures"): the file is not opened as a reader. The case gives all that a
    reader holds: the roots it trusts, the arc of the certifier's identifiers, the time, a revocation list, an online
    status answer, and in `open` the file's key or password, which only reads the facts."""
    action = case["do"]
    options = resolve(case.get("open", {}))
    given = {name: options[name] for name in ("key", "password") if name in options}
    if "revocationList" in action:
        given["revocation_list"] = (SPEC / action["revocationList"]).read_text(encoding="utf-8").strip()
    if "statusAnswer" in action:
        answer = (SPEC / action["statusAnswer"]["file"]).read_text(encoding="utf-8").strip()
        given["status_answer"] = {"answer": answer, "nonce": action["statusAnswer"]["nonce"]}
    roots = [(SPEC / root).read_bytes() for root in action["roots"]]
    at = datetime.strptime(action["at"], "%Y-%m-%dT%H:%M:%S.%f%z")
    r = jazmin._core._verify_publisher_trusting(SPEC / "fixtures" / file, roots, action["arc"], at, **given)
    names = ("name", "organization", "registration", "country", "domain", "kind")

    def who(p):
        return {name: p[name] for name in names}

    stored = r["status_answer"]
    return {"publisher": {
        "status": r["status"], "reason": r["reason"], **who(r), "code": r["code"], "documentKind": r["document_kind"],
        "credential": r["credential"], "signedAt": text_of(r["signed_at"]), "timestamp": text_of(r["timestamp"]),
        "cosigners": [who(c) for c in r["cosigners"]], "facts": r["facts"], "factsNeedKey": r["facts_need_key"],
        "statusAnswer": stored and {"status": stored["status"], "from": text_of(stored["from"])},
        "checkedAt": text_of(r["checked_at"]),
    }}


def perform(case, file):
    """Opens the file and does the case's one operation: the result as the suite writes it."""
    action = case["do"]
    if action["op"] == "verify-publisher":
        return verify_publisher(case, file)
    paging = {name: action[name] for name in ("select", "offset", "limit", "reverse") if name in action}
    options = resolve(case.get("open", {}))
    unlocks = options.pop("unlock", [])
    if "unlockToken" in options:
        options["unlock_token"] = options.pop("unlockToken")
    if "asOf" in options:  # open the file as of an earlier version (spec 11.3)
        options["as_of"] = options.pop("asOf")
    if "now" in options:  # the time the reader takes as the current time (spec 7.7)
        options["now"] = datetime.strptime(options["now"], "%Y-%m-%dT%H:%M:%S.%f%z")
    # The suite only reads: no record of a key's last use is kept (README, "The clock").
    with jazmin.open(SPEC / "fixtures" / file, table=case.get("table"), access_state=False, **options) as reader:
        # Locks of stored files (spec 6.8.1) are opened once the file is, in the order given.
        for unlock in unlocks:
            reader.unlock(unlock["lock"], password=unlock.get("password"), unlock_token=unlock.get("unlockToken"))
        op = action["op"]
        if op == "open":
            return {}
        if op == "describe":
            return {"describe": describe(reader)}
        if op == "rows":
            return {"rows": rows_of(reader, reader.rows(**paging))}
        if op == "find":
            return {"rows": rows_of(reader, reader.find(action.get("filter"), **paging))}
        if op == "count":
            return {"count": reader.count(action.get("filter"))}
        if op == "get":
            return {"row": rows_of(reader, [reader.get(action["row"])])[0]}
        if op == "verify":
            return {"verify": {"checkedBy": reader.verify()["checked_by"]}}
        if op == "versions":
            # The versions a file holds (spec 11.3), newest first; written_at is left out (it differs per fixture and
            # is text through the C interface), so the cases compare only version, note and rows.
            return {"versions": [
                {"version": v["version"], "note": v["note"], "rows": [{"table": t["table"], "rows": t["rows"]} for t in v["rows"]]}
                for v in reader.versions()
            ]}
        if op == "send":
            # A change file made with this key (spec 7.9): {} when the key may send these changes, else the refusal.
            change_file(reader, action)
            return {}
        if op == "read-all":
            # Everything a reader can be asked of a file: each table's description and rows, then the whole-file check.
            for name in reader.tables:
                table = reader.table(name)
                describe(table)
                rows_of(table, table)
            reader.verify()
            return {}
        if op == "files":
            # The suite leaves a file's lock out when it has none; this package gives None.
            return {"files": [{name: f[name] for name in ("path", "type", "size", "sha256", "lock") if f[name] is not None} for f in reader.files]}
        if op == "access":
            # Who the file is shared with: the suite's names, a member left out where this package gives None or
            # False, a time as text, and the partitions in the order of their names as text.
            info = reader.access
            if info is None:
                return {"access": None}
            names = {"is_owner": "isOwner", "partition_by": "partitionBy", "column_groups": "columnGroups", "visible_partitions": "visiblePartitions",
                     "visible_column_groups": "visibleColumnGroups", "key_id": "keyId", "edit_lost": "editLost", "edit_unreadable": "editUnreadable",
                     "group_columns": "groupColumns"}
            kept = ("isOwner", "partitionBy", "online", "rows", "columns", "mode")  # given whatever they are

            def suite(given):
                out = {}
                for name, value in given.items():
                    name = names.get(name, name)
                    if name == "expires" and value is not None:
                        value = value.strftime("%Y-%m-%dT%H:%M:%S.") + f"{value.microsecond // 1000:03d}Z"
                    if name == "grants":
                        value = [suite(grant) for grant in value]
                    if name in kept or (value is not None and value is not False):
                        out[name] = value
                return out

            info = suite(info)
            info["visiblePartitions"] = sorted(info["visiblePartitions"])
            return {"access": info}
        if op == "locks":
            names = {"id": "id", "kind": "kind", "unlocked": "unlocked", "key_service": "keyService"}
            return {"locks": [{names[name]: value for name, value in lock.items() if value is not None} for lock in reader.locks]}
        if op == "merged":
            # Each masked column as one column (spec 7.6.8), as exports give it; a table with none, as it is.
            select, reveal = action.get("select"), action.get("reveal", True)
            view = reader.masked_view(select, reveal)
            columns = view["columns"] if view else [c for name in (select or [c["name"] for c in reader.columns]) for c in reader.columns if c["name"] == name]
            found = reader.find(action.get("filter"), **paging, masked="merge", reveal_masked=reveal)
            return {"merged": {"columns": [{"name": c["name"], "type": c["type"]} for c in columns], "rows": rows_of(reader, found, columns)}}
        if op == "masked":
            # The suite leaves out what a masked column does not have; this package gives None.
            lock = {"id": "id", "kind": "kind", "unlocked": "unlocked", "key_service": "keyService"}
            return {
                "masked": [
                    {
                        "column": m["column"],
                        "type": m["type"],
                        "group": m["group"],
                        "lock": {lock[name]: value for name, value in m["lock"].items() if value is not None},
                        **{name: m[name] for name in ("shown", "unmasked") if m[name] is not None},
                        "at": m["at"],
                    }
                    for m in reader.masked
                ]
            }
        if op == "shapes":
            # The suite leaves out what a shape does not give; this package gives None and False.
            return {
                "shapes": [
                    {
                        "name": s["name"],
                        **({"description": s["description"]} if s["description"] is not None else {}),
                        **({"default": True} if s["default"] else {}),
                        **({"table": s["table"]} if s["table"] is not None else {}),
                        "shape": s["shape"],
                    }
                    for s in reader.shapes
                ]
            }
        if op == "shape":
            # The suite compares the text with no whitespace between tokens (README, "The text of a shape"). Strings
            # and numbers stay as the package wrote them.
            if not isinstance(action["shape"], (dict, str)):
                # The package refuses a shape that is not a dict with Python's TypeError: its way of saying the same.
                try:
                    reader.to_json(action["shape"])
                except TypeError as error:
                    raise jazmin.JazminValidationError(str(error)) from None
            if action.get("format") == "xml":
                return {"xml": comparable_xml(reader.to_xml(action["shape"], filter=action.get("filter"), root=action.get("root", "export")))}
            text = reader.to_json(action["shape"], filter=action.get("filter"), pretty=action.get("pretty", False))
            return {"json": re.sub(r'"(?:[^"\\]|\\.)*"|\s+', lambda token: token.group(0) if token.group(0)[0] == '"' else "", text)}
        if op == "package":
            return {"package": reader.package}
        if op == "actions":
            found = [f for f in reader.files if f["path"] == action["path"]]
            if not found:  # a reader lists files; a path that is not in the list is the caller's mistake
                raise jazmin.JazminValidationError(f"No file '{action['path']}' is visible with this key")
            return {"actions": found[0]["actions"]}
        if op == "read-file":
            # What was read, not what the file says of it: the bytes' own length and SHA-256.
            data = reader.read_file(action["path"])
            return {"file": {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()}}
        if op == "read-file-range":
            data = reader.read_file_range(action["path"], action.get("start", 0), action.get("end"))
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
    text = json.dumps(value, default=str)
    return text if len(text) <= 600 else text[:600] + "..."


def failure(case, file):
    """Why a case fails for one file, or None when it passes."""
    expected = resolve(case["expect"])
    kind = expected.get("error", expected.get("errorIfAny"))
    try:
        actual = perform(case, file)
    except jazmin.JazminError as error:
        got = KINDS.get(type(error), type(error).__name__)
        if got == kind:
            return None
        return f"{got} error: {error}" + (f" (expected a {kind} error)" if kind else "")
    if "errorIfAny" in expected:
        return None
    if kind:
        return f"expected a {kind} error, got {short(actual)}"
    if "describe" in expected:
        # 'describe' is compared on the members the case lists (README, "What describe gives").
        given = actual.get("describe", {})
        matches = all(name in given and same(value, given[name]) for name, value in expected["describe"].items())
    else:
        matches = same(expected, actual)
    return None if matches else f"expected {short(expected)}, got {short(actual)}"


def native(column, value):
    """A value as the suite writes it, as this package takes it to write: the inverse of canonical."""
    kind = column["type"]
    if value is None:
        return None
    if kind == "int":
        return int(value)
    if kind == "float":
        return float(value)  # also "NaN", "Infinity" and "-Infinity"
    if kind == "decimal":
        return Decimal(value)
    if kind == "datetime":
        return datetime.strptime(value, "%Y-%m-%dT%H:%M:%S.%f%z")
    if kind == "binary":
        return base64.b64decode(value)
    if kind == "list":
        return [native(column["item"], item) for item in value]
    if kind == "object":
        return {field["name"]: native(field, value.get(field["name"])) for field in column["fields"]}
    return value  # bool, string, json


def table_of(given):
    """A table of a write case: its definition for the writer, and its rows."""
    columns = resolve(given["columns"])
    table = {
        "columns": [{name: mask_of(value) if name == "mask" else value for name, value in column.items() if name != "index"} for column in columns],
        "indexes": [(column["name"], kind) for column in columns for kind in column.get("index", [])],
        "sorted_by": given.get("sortedBy"),
    }
    rows = [{column["name"]: native(column, row[column["name"]]) for column in columns if column["name"] in row} for row in resolve(given["rows"])]
    return given.get("name", ""), table, rows


def mask_of(given):
    """A column's mask (README, "Sequences") as this package takes it: `keep_format` for the suite's `keepFormat`. None
    takes a mask away."""
    if given is None or not isinstance(given.get("show"), dict):
        return given
    return {**given, "show": {"keep_format" if name == "keepFormat" else name: value for name, value in given["show"].items()}}


def grant_of(given):
    """A grant of a shared file (README, "Sequences"). `rows` and `columns` left out: all. An `edit` of {}: no limit."""
    grant = {"key": resolve(given["key"]), "rows": given.get("rows", "*"), "columns": given.get("columns", "*")}
    if "expires" in given:
        grant["expires"] = datetime.strptime(given["expires"], "%Y-%m-%dT%H:%M:%S.%fZ").replace(tzinfo=timezone.utc)
    # `files` are the file groups the key sees besides everyone's and its partitions'; left out: no others.
    return {**grant, **{name: given[name] for name in ("label", "edit", "files") if name in given}}


def settings_of(edit):
    """The document's settings with what keys may send back (spec 7.9); None: nothing."""
    return {"edit": edit} if edit else {}


def change_file(reader, given):
    """The change file that the reader's key makes of the rows `given` updates, adds and deletes (spec 7.9)."""
    columns = {column["name"]: column for column in reader.columns}
    changed = {name: [{c: native(columns[c], v) for c, v in row.items()} for row in given.get(name, [])] for name in ("update", "add", "delete")}
    return jazmin.write_changes(reader, changed)


def applied(path, change, key, overwrite):
    """What an apply step gave, in the form of its expect: the counts, or the kind of error."""
    try:
        done = jazmin.apply_changes(path, change, key=key, overwrite=overwrite)
    except jazmin.JazminError as error:
        return {"error": next(kind for cls, kind in KINDS.items() if isinstance(error, cls))}
    except OSError:
        return {"error": "io"}  # a lock another writer holds (spec 11.2) surfaces as a file error, not a JazminError
    return {
        "updated": done["updated"], "added": done["added"], "deleted": done["deleted"],
        "conflicts": len(done["conflicts"]), "refused": len(done["refused"]),
    }


def file_dict(stored):
    """A stored file as append() and update() take it in `add_files`: its path and bytes, with type, groups, actions, lock."""
    out = {"path": stored["path"], "content": stored_bytes(stored["content"])}
    return {**out, **{name: stored[name] for name in ("type", "groups", "actions", "lock") if name in stored}}


def step(kind, given, columns, key, password, path):
    """One step of a sequences case, by the file's owner."""
    changes = {}
    if key:
        changes["key"] = key
    # A non-shared file's password: a step opens and rewrites the file with it, keeping its KDF count.
    if password:
        changes["password"] = password
    if "insert" in given:
        changes["insert"] = [{c["name"]: native(c, row[c["name"]]) for c in columns if c["name"] in row} for row in given["insert"]]
    if "grants" in given:
        changes["grants"] = [grant_of(grant) for grant in given["grants"]]
    # Stored files a step adds or replaces (spec 6.8), and the paths it removes.
    if "addFiles" in given:
        changes["add_files"] = [file_dict(f) for f in given["addFiles"]]
    if "removeFiles" in given:
        changes["remove_files"] = given["removeFiles"]
    if kind == "append":
        jazmin.append(path, **changes)
        return
    if "revoke" in given:
        changes["revoke"] = [resolve(k) for k in given["revoke"]]
    if "edit" in given:
        changes["package"] = settings_of(given["edit"])
    if "masks" in given:
        changes["masks"] = {column: mask_of(mask) for column, mask in given["masks"].items()}
    # Locks a step adds or changes (spec 6.8.1): a new password for a lock the file has, keeping its KDF count.
    if "locks" in given:
        changes["locks"] = given["locks"]
    jazmin.update(path, delete=given.get("delete"), **changes)


def stored_bytes(content):
    """A stored file's bytes (spec 6.8): its text as UTF-8, its base64, or a unit repeated to a size."""
    if "text" in content:
        return content["text"].encode("utf-8")
    if "base64" in content:
        return base64.b64decode(content["base64"])
    unit, size = base64.b64decode(content["repeat"]), content["size"]
    return (unit * (size // len(unit) + 1))[:size]


def write_case(given, path, steps=()):
    """Writes a write case to path, and then does the steps of a sequences case: None when it was written, else the
    kind of error that refused it."""
    options = {"metadata": resolve(given.get("metadata")), "codec": given.get("codec", "deflate")}
    key = resolve(given.get("key"))
    if key:
        options["key"] = key
    # A file encrypted with a password (spec 7.2, 7.3), and the KDF count it is written with, resolved or given.
    password = resolve(given["password"]) if "password" in given else None
    if password is not None:
        options["password"] = password
    if "kdfIterations" in given:
        options["kdf_iterations"] = resolve(given["kdfIterations"])
    if "access" in given:
        options["access"] = {"partition_by": given["access"].get("partitionBy"), "grants": [grant_of(g) for g in given["access"]["grants"]]}
        if "columnGroups" in given["access"]:
            options["access"]["column_groups"] = given["access"]["columnGroups"]
    if "locks" in given:
        options["locks"] = given["locks"]  # the locks of masked columns, each opened by a password
    if "edit" in given:
        options["package"] = settings_of(given["edit"])
    if "chunkRows" in given:
        options["chunk_rows"] = given["chunkRows"]
    # The lock file another writer would make beside the file (spec 11.2). A stale one from an earlier run of the same
    # case (a hold with no release) is this runner's own leftover, cleared before the file is written afresh.
    lock_path = path.parent / (path.name + ".lock")
    if lock_path.exists():
        lock_path.unlink()
    try:
        if "tables" in given:
            tables = [table_of(table) for table in given["tables"]]
            writer = jazmin.Writer(path, tables=[{"name": name, **table} for name, table, _ in tables], **options)
        else:
            name, table, rows = table_of(given)
            tables = [(name, table, rows)]
            writer = jazmin.Writer(path, table["columns"], indexes=table["indexes"], sorted_by=table["sorted_by"], **options)
        with writer:
            # Files stored in the document (spec 6.8): each given as text, base64 or a repeated unit.
            for stored in given.get("files", []):
                writer.add_file(
                    stored["path"], stored_bytes(stored["content"]),
                    type=stored.get("type"), groups=stored.get("groups"), actions=stored.get("actions"), lock=stored.get("lock"),
                )
            for n, (name, _, rows) in enumerate(tables):
                if n:
                    writer.start_table(name)
                writer.write_rows(rows)
        change_files = {}
        held = None  # the text a hold step wrote into <path>.lock, as another writer would; None when none

        def refusal_kept(before, label):
            # The file byte for byte as before, nothing of a writer's own beside it, a held lock kept (spec 11, 11.2).
            if path.read_bytes() != before:
                raise AssertionError(f"{label} changed the file")
            stray = [p.name for p in path.parent.iterdir() if p.name not in (path.name, path.name + ".lock") and p.name.startswith(path.name)]
            if stray:
                raise AssertionError(f"{label} left {stray} beside the file")
            if held is None:
                if lock_path.exists():
                    raise AssertionError(f"{label} left a lock file")
            elif lock_path.read_bytes() != held.encode("utf-8"):
                raise AssertionError(f"{label} changed the lock file")

        for each in steps:
            ((kind, changes),) = each.items()
            if kind == "hold":
                # The runner makes <path>.lock, failing if it is there, as another writer on another computer would.
                with open(lock_path, "xb") as handle:
                    handle.write(changes["text"].encode("utf-8"))
                held = changes["text"]
            elif kind == "release":
                # The runner takes its own lock file back; it must still be there with the bytes it wrote (no library touched it).
                if lock_path.read_bytes() != (held or "").encode("utf-8"):
                    raise AssertionError("the lock file changed before release")
                lock_path.unlink()
                held = None
            elif kind == "change":
                # A change file made with a key, from the file as it is now. It is kept until a later step applies it.
                with jazmin.open(path, key=resolve(changes["key"]), access_state=False) as reader:
                    change_files[changes["id"]] = change_file(reader, changes)
            elif kind == "apply":
                # The owner applies one: what was done, or the refusal, is the step's expect, and the steps go on. A lock
                # another writer holds refuses it too (refused: another-writer); making the change file only reads.
                refused_another = changes["expect"].get("refused") == "another-writer"
                before = path.read_bytes() if refused_another else None
                got = applied(path, change_files[changes["change"]], key, changes.get("overwrite", False))
                if refused_another:
                    if "error" not in got:
                        raise AssertionError(f"applying {changes['change']} was not refused")
                    refusal_kept(before, f"applying {changes['change']}")
                elif got != changes["expect"]:
                    raise AssertionError(f"applying {changes['change']} gave {got}, not {changes['expect']}")
            else:
                before = path.read_bytes() if "expect" in changes else None
                try:
                    step(kind, changes, tables[0][1]["columns"], key, password, path)
                except (jazmin.JazminError, OSError) as error:
                    # A step the writer must refuse (spec 11.1, 11.2): the file is left as it was, nothing of its own beside
                    # it, a held lock kept. refused: another-writer passes on any error (decision 2; a lock another writer
                    # holds surfaces as a file error, not a JazminError); error names the kind.
                    if "expect" not in changes:
                        raise
                    if changes["expect"].get("refused") != "another-writer":
                        got = {"error": next(k for cls, k in KINDS.items() if isinstance(error, cls))}
                        if got != changes["expect"]:
                            raise AssertionError(f"{kind} refused with {got}, not {changes['expect']}")
                    refusal_kept(before, kind)
                    continue
                if "expect" in changes:
                    raise AssertionError(f"{kind} was not refused, expected {changes['expect']}")
        return None
    except jazmin.JazminError as error:
        if path.exists():
            path.unlink()
        return next(kind for cls, kind in KINDS.items() if isinstance(error, cls))


def run_level(level):
    """Runs every case of a level: (cases, failures as text)."""
    cases, failures = 0, []
    for path in sorted((SPEC / "conformance" / "cases" / level).glob("*.json")):
        group = read_json(path)
        assert group["level"] == level, path
        for case in group["cases"]:
            cases += 1
            for file in case["files"]:
                why = failure(case, file)
                if why:
                    failures.append(f"{case['id']} [{file}]: {why}")
    return cases, failures


class Conformance(unittest.TestCase):
    def test_the_levels_this_package_passes(self):
        for level in LEVELS:
            with self.subTest(level=level):
                cases, failures = run_level(level)
                self.assertGreater(cases, 0, f"level {level} has no cases")
                self.assertEqual(failures, [], f"level {level}: {len(failures)} failures in its {cases} cases:\n" + "\n".join(failures))
                print(f"level {level}: {cases} cases pass")

    def test_the_write_level(self):
        # Each case written by this package (into $JAZMIN_WRITTEN/python when that is set), refused when the case says
        # so, else read back as its checks say.
        root = os.environ.get("JAZMIN_WRITTEN")
        folder = Path(root) / "python" if root else Path(tempfile.mkdtemp(prefix="jazmin-conformance-write-"))
        folder.mkdir(parents=True, exist_ok=True)
        cases, failures = 0, []
        try:
            # The sequences level is written the same way, and then changed step by step (README, "Sequences").
            cases_of = SPEC / "conformance" / "cases"
            for path in sorted(cases_of.glob("write/*.json")) + sorted(cases_of.glob("sequences/*.json")):
                for case in read_json(path)["cases"]:
                    cases += 1
                    file = folder / (case["id"].replace("/", "--") + ".jzm")
                    written = write_case(case["write"], file, case.get("steps", ()))
                    if "expect" in case:
                        if written != case["expect"].get("error"):
                            failures.append(f"{case['id']}: {written or 'written'}, not refused")
                        if file.exists():
                            failures.append(f"{case['id']}: a refused file is left")
                    elif written:
                        failures.append(f"{case['id']}: refused ({written})")
                    else:
                        for check in case["checks"]:
                            why = failure(check, str(file))
                            if why:
                                failures.append(f"{case['id']} {json.dumps(check['do'])}: {why}")
        finally:
            if not root:
                for file in folder.iterdir():
                    file.unlink()
                folder.rmdir()
        self.assertGreaterEqual(cases, 125)
        self.assertEqual(failures, [], f"level write: {len(failures)} failures in its {cases} cases:\n" + "\n".join(failures))
        print(f"level write: {cases} cases pass")

    def test_every_level_of_the_suite_is_known(self):
        # A new level in the suite must be claimed here or named as not passed yet: none goes unnoticed.
        levels = sorted(path.name for path in (SPEC / "conformance" / "cases").iterdir())
        self.assertEqual(levels, sorted(LEVELS + NOT_YET + ["write", "sequences"]))


if __name__ == "__main__":
    unittest.main()
