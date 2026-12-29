"""Reading JAZMIN files from Python: each numbered part prints what it shows.

    python examples/quickstart.py          (in python/, with the package installed)

It reads the test files of the repository (spec/fixtures). Their key and password are made up and published on
purpose: never use them for real data.
"""

import json
import sys
from datetime import datetime, timezone
from decimal import Decimal
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
SECRETS = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))

# The test data has names in many scripts. A console that cannot show a character (an older Windows console, or
# output sent to a file there) prints its code instead of stopping the program.
sys.stdout.reconfigure(errors="backslashreplace")

print("1. Open a file and see what is in it")
with jazmin.open(FIXTURES / "js-plain.jzm") as reader:
    print("  ", reader)
    print("   columns:", ", ".join(f"{c['name']} ({c['type']})" for c in reader.columns))
    print("   metadata:", reader.metadata)

    print("2. Rows are dicts, read a part of the table at a time")
    for row in reader.rows(select=["id", "name", "balance", "joined"], offset=3, limit=2):
        print("  ", row)

    print("3. Filters: the same filter language as the JavaScript and .NET libraries")
    found = reader.find({"country": "ZA", "score": {"gte": 50}}, select=["id", "name", "score"], limit=3)
    for row in found:
        print("  ", row)
    print("   rows with a name that has 'SMITH' in it, in any case:", reader.count({"name": {"icontains": "SMITH"}}))

    print("4. Python values in a filter: a Decimal, and a datetime with its time zone")
    since = datetime(2015, 3, 1, tzinfo=timezone.utc)
    print("   balance over 250.50 and joined since March 2015:", reader.count({"balance": {"gt": Decimal("250.50")}, "joined": {"gte": since}}))

    print("5. One row by its number, and the last rows first")
    print("  ", reader.get(42)["name"], "|", [row["id"] for row in reader.rows(select=["id"], reverse=True, limit=3)])

    print("6. Check the whole file before you trust it")
    print("  ", reader.verify())
    # quick=True checks a plain file's sections by their CRC-32 and envelope without decompressing them: faster, and
    # it gives the same result on a good file. A file with a key or password is checked in full either way.
    print("   quick:", reader.verify(quick=True))

print("7. A file with a key, and a file with a password")
with jazmin.open(FIXTURES / "js-key.jzm", key=SECRETS["key"]) as reader:
    print("  ", reader.row_count, "rows; encrypted:", reader.encrypted, "; checked by:", reader.verify()["checked_by"])
with jazmin.open(FIXTURES / "dotnet-password.jzm", password=SECRETS["password"]) as reader:
    print("  ", reader.row_count, "rows, written by the .NET library")
try:
    jazmin.open(FIXTURES / "dotnet-password.jzm", password="not the password")
except jazmin.JazminKeyError as error:
    print("   the wrong password:", error)

print("8. A file with several tables")
with jazmin.open(FIXTURES / "js-tables.jzm") as reader:
    for name in reader.tables:
        print(f"   {name}: {reader.table(name).row_count} rows")

print("9. Lists and objects are lists and dicts")
with jazmin.open(FIXTURES / "js-nested.jzm") as reader:
    print("  ", next(row for row in reader if row["staff"] and row["head"]))

print("10. A file shared with access keys: each key reads the rows and columns it was granted")
for who in ("key", "bob", "sally"):
    with jazmin.open(FIXTURES / "js-access.jzm", key=SECRETS[who]) as reader:
        countries = sorted({row["country"] or "(none)" for row in reader.rows(select=["country"])})
        print(f"   {who}: {reader.row_count} rows of {', '.join(countries)}; {len(reader.columns)} columns")
try:
    jazmin.open(FIXTURES / "js-access.jzm", key=SECRETS["carol"])
except jazmin.JazminUnlockRequiredError as error:
    print("   an online key:", error)
# Such a key opens the file with the unlock token that the owner's key service gives out for that file.
# These are the test files' tokens, published with the conformance suite. Her key expires (in 2099), so opening
# the file keeps a record of when it was last used, in a folder of yours (access_state=False keeps none).
tokens = json.loads((FIXTURES.parent / "conformance" / "unlock-tokens.json").read_text(encoding="utf-8"))
with jazmin.open(FIXTURES / "js-access.jzm", key=SECRETS["carol"], unlock_token=tokens["js-access.jzm"]["carol"]) as reader:
    print(f"   with its unlock token: {reader.row_count} rows; {len(reader.columns)} columns")

print("11. Embedded files: other files kept in the same file, listed and read whole or in part")
with jazmin.open(FIXTURES / "js-files-key.jzm", key=SECRETS["key"]) as reader:
    print("   package settings:", reader.package)
    for f in reader.files:
        print(f"   {f['path']}: {f['type']}, {f['size']} bytes")
    print("   index.html:", reader.read_file("index.html").decode("utf-8"))
    print("   bytes 262140 to 262150 of docs/za.bin:", reader.read_file_range("docs/za.bin", 262_140, 262_150).hex())
    # Stream a whole file block by block (about one block in memory at a time) instead of reading it whole; the
    # blocks join back to read_file(path), and the SHA-256 is checked once the last block has been read.
    blocks = list(reader.open_file("docs/za.bin"))
    print(f"   docs/za.bin streamed: {len(blocks)} blocks, {sum(len(b) for b in blocks)} bytes, joins back to read_file:",
          b"".join(blocks) == reader.read_file("docs/za.bin"))

print("12. An export shape: rows as nested JSON, with groups and totals; and a shape saved in the file, by name")
with jazmin.open(FIXTURES / "js-shapes-key.jzm", key=SECRETS["key"]) as reader:
    shape = {
        "$groupBy": "country",
        "$sort": ["-country"],
        "$limit": 2,
        "$rows": {"country": "country", "people": {"$count": True}, "total": {"$sum": "balance"}, "first": {"$rows": "name", "$limit": 2}},
    }
    print("  ", reader.to_json(shape))
    print("   saved shapes:", ", ".join(s["name"] for s in reader.shapes))
    print("   'People by country', for South Africa:", reader.to_json("People by country", filter={"country": "ZA"}))
    # Describe a shape's JSON output as a standard JSON Schema (draft 2020-12), without reading a row.
    print("   JSON Schema of 'People by country':", json.dumps(reader.shape_schema("People by country")))
    # A shape can link to the file's other tables: each country, with the people of the other table that name it.
    people = {"$from": "people", "$on": {"country": "country"}}
    linked = {"$rows": {"country": "country", "people": {**people, "$one": {"$count": True}}, "last": {**people, "$rows": "id", "$sort": ["-id"], "$limit": 2}}, "$limit": 2}
    print("   countries with their people:", reader.table("countries").to_json(linked))
    print("   the same as XML:")
    print("     " + reader.table("countries").to_xml(linked, root="countries").replace("\n", "\n     ").rstrip())

print("13. A table for analysis (pandas is optional: pip install jazmin[pandas])")
with jazmin.open(FIXTURES / "js-plain.jzm") as reader:
    try:
        frame = reader.to_pandas({"country": "ZA"}, select=["id", "score", "joined"])
        print(frame.head(3).to_string(index=False))
    except ImportError as error:
        print("  ", error)
    # As Arrow: the stream needs no other package; a pyarrow Table needs pyarrow (pip install jazmin[arrow]).
    print("   an Arrow stream of the same rows:", len(reader.to_arrow_ipc({"country": "ZA"}, select=["id", "score", "joined"])), "bytes")
    try:
        print("  ", str(reader.to_arrow({"country": "ZA"}, select=["id", "score", "joined"]).schema).replace("\n", ", "))
    except ImportError as error:
        print("  ", error)
    # A live-row window by position, as an Arrow stream, for a data grid: the same as to_arrow_ipc(offset, limit).
    print("   get_rows(start=5, count=10): a 10-live-row window is", len(reader.get_rows(start=5, count=10)), "bytes")

print("14. Embedded files behind locks: a password opens one lock, and the owner key opens them all")
with jazmin.open(FIXTURES / "js-locks-access.jzm", key=SECRETS["bob"]) as reader:
    print("   locks:", [(lock["id"], lock["kind"], lock["unlocked"]) for lock in reader.locks])
    try:
        reader.read_file("contracts/za.txt")
    except jazmin.JazminFileLockedError as error:
        print("  ", error)
    reader.unlock("contracts", password="open-contracts")
    print("   after unlock:", reader.read_file("contracts/za.txt").decode())

print("15. Masked columns: a key sees what a value shows, and the value once the column's lock is opened")
with jazmin.open(FIXTURES / "js-masks-access.jzm", key=SECRETS["bob"]) as reader:
    print("   masked:", [(m["column"], m["lock"]["id"], m["lock"]["kind"], m["shown"]) for m in reader.masked])
    print("   columns:", [c["name"] for c in reader.columns])
    print("   a masked name shows:", next(reader.find({"id": 155}))["name_shown"])
    reader.unlock("scores", password="see-scores")
    print("   columns after unlock:", [c["name"] for c in reader.columns])
    print("   score of row 155:", next(reader.find({"id": 155}))["score"])

print("16. Write a file: rows as dicts or tuples, read back; a table that was read, written again")
import tempfile

with tempfile.TemporaryDirectory() as folder:
    columns = [
        {"name": "id", "type": "int", "nullable": False},
        {"name": "name", "type": "string"},
        {"name": "paid", "type": "decimal", "description": "What was paid"},
        {"name": "at", "type": "datetime"},
        # A list of objects: stored by field, so a filter on a field inside passes over chunks.
        {"name": "lines", "type": "list", "item": {"type": "object", "fields": [{"name": "what", "type": "string"}, {"name": "qty", "type": "int"}]}},
    ]
    with jazmin.Writer(Path(folder) / "payments.jzm", columns, metadata={"title": "Payments"}) as writer:
        writer.write_row({"id": 1, "name": "Thandi", "paid": Decimal("120.50"), "at": datetime(2026, 1, 5, 9, 30, tzinfo=timezone.utc),
                          "lines": [{"what": "paper", "qty": 2}, {"what": "ink"}]})
        writer.write_row((2, None, Decimal("80.00"), None, []))
        try:
            writer.write_row({"id": "three"})
        except jazmin.JazminValidationError as error:
            print("   refused:", error)
        print("   rows written:", writer.row_count)
    with jazmin.open(Path(folder) / "payments.jzm") as reader:
        print("   read back:", list(reader), reader.metadata, reader.verify()["checked_by"])
        print("   paid for ink:", [row["id"] for row in reader.find({"lines": {"any": {"what": "ink"}}})])
    with jazmin.open(FIXTURES / "js-plain.jzm") as reader:
        copied = jazmin.write(Path(folder) / "copy.jzm", reader.columns, reader, metadata=reader.metadata)
    with jazmin.open(Path(folder) / "copy.jzm") as copy:
        print("   copied", copied, "rows; ZA with a score over 40:", copy.count({"country": "ZA", "score": {"gt": 40}}))
    # Several tables in one file: rows by table name, each table with its own columns, indexes and order.
    tables = [
        {"name": "payments", "columns": columns[:4], "indexes": [("name", "sorted")]},
        {"name": "people", "columns": [{"name": "name", "type": "string"}, {"name": "town", "type": "string"}], "sorted_by": ["name"]},
    ]
    payments = [(1, "Thandi", Decimal("120.50"), None), (2, "Sipho", Decimal("80.00"), None)]
    # A link between them: each payment's name finds its person. It is checked against the tables when written, and
    # check_links checks it against the rows.
    link = {"name": "payer", "from": {"table": "payments", "columns": ["name"]}, "to": {"table": "people", "columns": ["name"]}}
    written = jazmin.write(Path(folder) / "both.jzm", rows={"payments": payments, "people": [("Sipho", "Paarl"), ("Thandi", "George")]}, tables=tables, links=[link])
    with jazmin.open(Path(folder) / "both.jzm", table="people") as people:
        print("   tables:", people.tables, "rows in all:", written, "; Thandi lives in", next(iter(people.find({"name": "Thandi"})))["town"])
        check = people.check_links()[0]
        print("   link", check["name"] + ":", check["rows"], "payments,", check["missing"], "with no person")
    # A file with a key: every part of it is encrypted, and it opens with that key only.
    key = jazmin.generate_key()  # "jzk1-...": in real use, keep it in a secrets store, never in a source file
    jazmin.write(Path(folder) / "secret.jzm", columns[:4], payments, key=key)
    with jazmin.open(Path(folder) / "secret.jzm", key=key) as secret:
        print("   with a key:", secret.encrypted, secret.verify()["checked_by"], [row["name"] for row in secret])
    try:
        jazmin.open(Path(folder) / "secret.jzm")
    except jazmin.JazminKeyError as error:
        print("   without the key:", error)
    # A file shared with access keys: the owner key reads all of it, and each access key what it was granted.
    owner = jazmin.generate_key()
    thandi = jazmin.generate_access_key(owner)  # "jza1-...": for Thandi
    access = {"partition_by": "name", "column_groups": {"money": ["paid"]}, "grants": [{"key": thandi, "rows": ["Thandi"], "columns": ["*"]}]}
    # A second key that expires and is an online key: it opens the file only together with its unlock token.
    sipho, token = jazmin.generate_access_key(owner), jazmin.generate_unlock_token()
    access["grants"].append({"key": sipho, "rows": ["Sipho"], "columns": "*", "expires": datetime(2099, 1, 1, tzinfo=timezone.utc), "unlock_token": token})
    # A stored file for everyone, and one for Thandi's partition only: each key sees the files of its groups.
    files = [{"path": "readme.txt", "content": "Payments"}, {"path": "thandi.txt", "content": "Hers", "groups": ["Thandi"]}]
    jazmin.write(Path(folder) / "shared.jzm", columns[:4], payments, key=owner, access=access, files=files)
    with jazmin.open(Path(folder) / "shared.jzm", key=owner) as all_of_it, jazmin.open(Path(folder) / "shared.jzm", key=thandi) as hers:
        print("   shared: the owner reads", len(list(all_of_it)), "rows; Thandi's key reads", list(hers))
        print("   shared files: the owner sees", [f["path"] for f in all_of_it.files], "and Thandi's key", [f["path"] for f in hers.files])
    # access_state=False keeps no record of the key's use: by default a key that expires leaves one in your own folder.
    with jazmin.open(Path(folder) / "shared.jzm", key=sipho, unlock_token=token, access_state=False) as his:
        print("   shared: Sipho's online key, with its token, reads", len(list(his)), "row")
    # Rows that come with their partitions mixed, as they happened: regroup=True stores each partition's rows together,
    # so that a chunk is not ended at nearly every row (each partition's rows in the order given).
    happened = [{"id": i, "name": ["Thandi", "Sipho"][i % 2], "paid": Decimal(i)} for i in range(1, 7)]
    jazmin.write(Path(folder) / "grouped.jzm", columns[:3], happened, key=owner, access={"partition_by": "name", "grants": [{"key": thandi, "rows": ["Thandi"], "columns": "*"}]}, regroup=True)
    with jazmin.open(Path(folder) / "grouped.jzm", key=owner) as grouped:
        print("   regrouped: stored as", [(row["id"], row["name"]) for row in grouped])
    # A stored file behind a lock, and a column masked under the same lock: Thandi's key sees "paid" as "••••50"
    # until the lock is opened (a password here; an unlock token from jazmin.generate_file_unlock_token() also works).
    locks = [{"id": "money", "password": "a long passphrase of yours"}]
    masked = [*columns[:2], {**columns[2], "mask": {"lock": "money", "show": {"last": 2}}}, columns[3]]
    grants = [{"key": thandi, "rows": ["Thandi"], "columns": "*"}]
    jazmin.write(Path(folder) / "locked.jzm", masked, payments, key=owner, access={"partition_by": "name", "grants": grants}, locks=locks,
                 files=[{"path": "contract.txt", "content": "Signed", "lock": "money"}])
    with jazmin.open(Path(folder) / "locked.jzm", key=thandi) as hers:
        print("   masked: Thandi's key reads", [(row["name"], row["paid_shown"]) for row in hers], "behind the lock", hers.locks[0]["id"])
        hers.unlock("money", password="a long passphrase of yours")
        print("   unlocked:", [(row["name"], row["paid"]) for row in hers], hers.read_file("contract.txt"))
    # An update by the owner keeps the lock and the mask: the same password opens the new version.
    jazmin.update(Path(folder) / "locked.jzm", key=owner, set={"paid": Decimal("99.75")}, where={"name": "Thandi"})
    with jazmin.open(Path(folder) / "locked.jzm", key=thandi) as hers:
        print("   updated, still masked:", [(row["name"], row["paid_shown"]) for row in hers])
        hers.unlock("money", password="a long passphrase of yours")
        print("   and unlocked:", [(row["name"], row["paid"]) for row in hers])
    # The lock gets another password: the old one does not open the new version.
    changed = [{"id": "money", "password": "another long passphrase"}]
    jazmin.update(Path(folder) / "locked.jzm", key=owner, locks=changed)
    with jazmin.open(Path(folder) / "locked.jzm", key=thandi) as hers:
        hers.unlock("money", password="another long passphrase")
        print("   with a new password:", hers.read_file("contract.txt"))
    # Masks change the same way: "paid" is no longer masked, and "at" is, under the same lock.
    jazmin.update(Path(folder) / "locked.jzm", key=owner, masks={"paid": None, "at": {"lock": "money"}})
    with jazmin.open(Path(folder) / "locked.jzm", key=thandi) as hers:
        print("   other masks:", [(row["name"], row["paid"]) for row in hers], "masked:", [m["column"] for m in hers.masked])
    # A file that stores other files: a page that opens first, and an image that viewers offer no "save" for.
    with jazmin.Writer(Path(folder) / "report.jzm", columns[:4], package={"title": "Payments", "pages": [{"path": "index.html", "title": "All"}], "pdf": {"format": "A4", "landscape": True}, "files": ["img/"]},
                       shapes=[{"name": "Names", "shape": {"$rows": "name"}, "default": True}]) as writer:
        writer.write_rows(payments)
        writer.add_file("index.html", "<h1>Payments</h1><img src='img/dot.svg'>")
        writer.add_file("img/dot.svg", b"<svg xmlns='http://www.w3.org/2000/svg'><circle r='4'/></svg>", actions={"save": False})
    with jazmin.open(Path(folder) / "report.jzm") as report:
        print("   stored files:", [(f["path"], f["type"], f["size"]) for f in report.files], "opens with", report.package["entry"], "and PDFs on", report.package["pdf"]["format"])
        print("   saved shape", report.shapes[0]["name"], "gives", report.to_json("Names"))
    # Indexes, and the order the rows come in: a filter then reads only the rows it is after.
    with jazmin.open(FIXTURES / "js-plain.jzm") as reader:
        jazmin.write(Path(folder) / "indexed.jzm", reader.columns, reader, indexes=[("country", "sorted"), ("name", "trigram")], sorted_by=["id"])
    with jazmin.open(Path(folder) / "indexed.jzm") as indexed:
        print("   indexes:", indexed.indexes, "sorted by", indexed.sorted_by)
        print("   in NA:", indexed.count({"country": "NA"}), "; with 'son 49' in the name:", [row["id"] for row in indexed.find({"name": {"contains": "son 49"}})][:3])
    # An order of text that ignores case and accents, with the numbers in it by value: a row out of it is refused.
    files = [("Émile",), ("file1",), ("File2",), ("file10",)]
    jazmin.write(Path(folder) / "names.jzm", [{"name": "name", "type": "string"}], files, sorted_by=[{"column": "name", "nocase": True, "natural": True}])
    with jazmin.open(Path(folder) / "names.jzm") as names:
        print("   in text order:", [row["name"] for row in names], names.sort)

    print("   A table of another package as it is, with its own columns (needs pyarrow: pip install jazmin[arrow])")
    try:
        import pandas

        frame = pandas.DataFrame({"id": [1, 2], "town": ["George", None], "paid": [Decimal("120.50"), Decimal("80")]})
        jazmin.write(Path(folder) / "frame.jzm", rows=frame)
        jazmin.append(Path(folder) / "frame.jzm", insert=frame.assign(id=[3, 4]))
        with jazmin.open(Path(folder) / "frame.jzm") as reader:
            print("  ", [f"{c['name']} ({c['type']})" for c in reader.columns], [tuple(row.values()) for row in reader])
    except ImportError as error:
        print("  ", error)

    print("17. Update a file in its place: a row inserted, one upserted by its key, one set; the metadata merged")
    done = jazmin.update(Path(folder) / "payments.jzm",
                         insert=[{"id": 3, "name": "Lerato", "paid": Decimal("15.00")}],
                         upsert=[(2, "Sipho", Decimal("95.00"), None, [])], key_columns=["id"],
                         set={"name": "Thandi M."}, where={"id": 1},
                         metadata={"checked": True})
    print("   ", done)
    with jazmin.open(Path(folder) / "payments.jzm") as updated:
        print("   rows now:", [(row["id"], row["name"], row["paid"]) for row in updated], updated.metadata)

    print("18. Append to it: a row added and one deleted, without writing the file again")
    done = jazmin.append(Path(folder) / "payments.jzm",
                         insert=[{"id": 4, "name": "Naledi", "paid": Decimal("42.00")}],
                         delete={"id": 3})
    print("   ", done)
    with jazmin.open(Path(folder) / "payments.jzm") as appended:
        print("   rows now:", [(row["id"], row["name"], row["paid"]) for row in appended])
    # A file shared with access keys takes appends from its owner key: each key sees what its grant opens of them.
    jazmin.append(Path(folder) / "shared.jzm", key=owner, insert=[{"id": 5, "name": "Thandi", "paid": Decimal("15.00")}])
    with jazmin.open(Path(folder) / "shared.jzm", key=thandi) as hers:
        print("   shared, appended by its owner: Thandi's key reads", [(row["id"], row["name"]) for row in hers], "(not paid: her grant leaves out its group)")
    # Stored files are added and removed in the same way; those that stay are not written again.
    jazmin.append(Path(folder) / "shared.jzm", key=owner, remove_files=["readme.txt"],
                  add_files=[{"path": "notice.txt", "content": "Paid on Friday"}])
    with jazmin.open(Path(folder) / "shared.jzm", key=thandi) as hers:
        print("   shared files now: Thandi's key sees", [f["path"] for f in hers.files], "and reads", hers.read_file("notice.txt"))
    # A key can be granted more by an append, or a new key granted some; less only by an update, which makes new secrets.
    lindiwe = jazmin.generate_access_key(owner)
    jazmin.append(Path(folder) / "shared.jzm", key=owner, grants=[{"key": lindiwe, "rows": "*", "columns": "*", "label": "Lindiwe"}])
    with jazmin.open(Path(folder) / "shared.jzm", key=lindiwe) as hers:
        print("   shared, granted by an append: Lindiwe's new key reads", len(list(hers)), "rows")
    # An update of a shared file may also change who opens it: here Sipho's key is granted, and Thandi's revoked, which
    # then opens nothing of the new version.
    team = Path(folder) / "team.jzm"
    jazmin.write(team, [{"name": "id", "type": "int"}], [(1,), (2,)], key=owner, access={"grants": [{"key": thandi, "rows": "*", "columns": "*"}]})
    sipho = jazmin.generate_access_key(owner)
    jazmin.update(team, key=owner, insert=[(3,)], grants=[{"key": sipho, "rows": "*", "columns": "*", "label": "Sipho"}], revoke=[thandi])
    with jazmin.open(team, key=sipho) as his:
        print("   shared, updated by its owner: Sipho's new key reads", [row["id"] for row in his])
    try:
        jazmin.open(team, key=thandi)
    except jazmin.JazminKeyError as refused:
        print("   and Thandi's is refused:", refused)
    # An update gives columns other indexes: text is then found inside the names without reading every row.
    # Compact indexes take less room; JAZMIN 1.2 and later read them.
    jazmin.update(Path(folder) / "payments.jzm", indexes={"name": ["sorted", "trigram"]}, compact_indexes=True)
    with jazmin.open(Path(folder) / "payments.jzm") as updated:
        print("   indexes now:", updated.indexes, "and 'andi' is in", [row["name"] for row in updated.find({"name": {"contains": "andi"}})])
    # And puts its rows in another order, which readers rely on: the names here, ignoring case. It says how far it is.
    stages = []
    jazmin.update(Path(folder) / "payments.jzm", sorted_by=[{"column": "name", "nocase": True}], progress=stages.append)
    print("   reported:", stages[0])
    with jazmin.open(Path(folder) / "payments.jzm") as updated:
        print("   in the new order:", [row["name"] for row in updated])
    # It adds, renames and removes tables too. The new table's rows may come from any iterable, in any order.
    jazmin.update(Path(folder) / "payments.jzm", rename_tables={"": "payments"}, add_tables=[
        {"name": "towns", "columns": [{"name": "town", "type": "string"}], "sorted_by": ["town"], "rows": ((town,) for town in ["Paarl", "Knysna"])}])
    with jazmin.open(Path(folder) / "payments.jzm", table="towns") as towns:
        print("   its tables:", towns.tables, "and the towns:", [row["town"] for row in towns])
    # An update also changes what a document is made of: its stored files, its settings (all of them) and its saved shapes.
    jazmin.update(Path(folder) / "report.jzm",
                  add_files=[{"path": "index.html", "content": "<h1>Payments, March</h1>"}], remove_files=["img/dot.svg"],
                  package={"title": "Payments, March", "entry": "index.html"},
                  add_shapes=[{"name": "Paid", "shape": {"$rows": {"who": "name", "paid": "paid"}}}], remove_shapes=["Names"])
    with jazmin.open(Path(folder) / "report.jzm") as report:
        print("   the report now:", report.package, [f["path"] for f in report.files], [shape["name"] for shape in report.shapes])

    print("19. Change a document's rows through a change file: made as its viewer makes one, then applied")
    claims = Path(folder) / "claims.jzm"
    jazmin.write(claims, [{"name": "claim", "type": "string", "nullable": False}, {"name": "status", "type": "string"}],
                 [("C-1", "open"), ("C-2", "open")],
                 package={"edit": {"key": ["claim"], "columns": ["status"], "add": True, "delete": True}})
    with jazmin.open(claims) as document:
        change = jazmin.write_changes(document, {"update": [{"claim": "C-1", "status": "paid"}],
                                                 "add": [{"claim": "C-3", "status": "new"}]})
    print("   change file of", len(change), "bytes; applied:", jazmin.apply_changes(claims, change))
    with jazmin.open(claims) as changed:
        print("   rows now:", sorted((row["claim"], row["status"]) for row in changed))
    # A document shared with access keys: Thandi's key sends changes to the rows of her ward, sealed so that only the
    # owner opens them, and the owner applies them; the sender is the key whose grant opens the change file.
    ward_claims = Path(folder) / "ward-claims.jzm"
    jazmin.write(ward_claims, [{"name": "claim", "type": "string", "nullable": False},
                               {"name": "ward", "type": "string", "nullable": False}, {"name": "status", "type": "string"}],
                 [("C-1", "W1", "open"), ("C-2", "W2", "open")], key=owner,
                 access={"partition_by": "ward", "grants": [{"key": thandi, "rows": ["W1"], "columns": "*"}]},
                 package={"edit": {"key": ["claim"], "columns": ["status"]}})
    with jazmin.open(ward_claims, key=thandi) as hers:
        change = jazmin.write_changes(hers, {"update": [{"claim": "C-1", "status": "paid"}]})
    done = jazmin.apply_changes(ward_claims, change, key=owner)
    print("   shared: applied", done["updated"], "change sent by key", done["sender"], "; refused:", done["refused"])
    # Limits per key (spec 7.9.1): the document lets keys set status and note; Sipho's grant narrows that to note.
    limited = Path(folder) / "limited-claims.jzm"
    jazmin.write(limited, [{"name": "claim", "type": "string", "nullable": False}, {"name": "ward", "type": "string", "nullable": False},
                           {"name": "status", "type": "string"}, {"name": "note", "type": "string"}],
                 [("C-1", "W1", "open", None)], key=owner,
                 access={"partition_by": "ward", "grants": [{"key": thandi, "rows": "*", "columns": "*"},
                                                            {"key": sipho, "rows": "*", "columns": "*", "edit": {"columns": ["note"], "add": False}}]},
                 package={"edit": {"key": ["claim"], "columns": ["status", "note"]}})
    with jazmin.open(limited, key=sipho) as his:
        try:
            jazmin.write_changes(his, {"update": [{"claim": "C-1", "status": "paid"}]})
        except jazmin.JazminValidationError as refused:
            print("   limited: Sipho's key may not set status:", refused)
        change = jazmin.write_changes(his, {"update": [{"claim": "C-1", "note": "called the clinic"}]})
    print("   limited: his note applied:", jazmin.apply_changes(limited, change, key=owner)["updated"])

    print("20. Who published a file: its publisher signature (spec 6.9), checked without a key")
    print("   claims.jzm:", jazmin.verify_publisher(claims)["status"], "(no publisher signed it)")
    signed = Path(__file__).resolve().parents[2] / "spec" / "fixtures" / "publisher" / "signed-plain.jzm"
    if signed.exists():  # in a checkout of the repository: a file signed under the test PKI
        result = jazmin.verify_publisher(signed)
        print("   signed-plain.jzm:", result["status"], "- signed, but by no publisher a release trusts yet: no roots are built in")

    print("21. CSV out and in (spec 10.2): read and written by the core, a block at a time")
    with jazmin.open(claims) as reader:
        print("   as text:", repr(reader.to_csv(limit=2)))
        exported = Path(folder) / "claims.csv"
        print("   to a file:", reader.to_csv(exported), "rows in", exported.stat().st_size, "bytes")
        columns = reader.columns
    again = Path(folder) / "claims-again.jzm"
    print("   and back, with the file's own columns:", jazmin.import_csv_file(exported, again, columns=columns), "rows")
    worked_out = Path(folder) / "people-from-csv.jzm"
    jazmin.from_csv("id,name,score,member\n1,Thandi,71.5,true\n2,,64,FALSE\n", worked_out)
    with jazmin.open(worked_out) as reader:
        print("   columns worked out from the data:", [(c["name"], c["type"], c["nullable"]) for c in reader.columns])

    print("22. Compacting a file that appends have grown, and progress while a file is written")
    grown = Path(folder) / "grown.jzm"
    said = []
    jazmin.write(grown, [{"name": "id", "type": "int"}, {"name": "name", "type": "string"}],
                 ({"id": i, "name": f"person {i}"} for i in range(20_000)), chunk_rows=5_000, progress=said.append)
    print("   written:", ", ".join(f"{at['stage']} {at['done']}" for at in said))
    for step in range(3):
        jazmin.append(grown, insert=[{"id": 20_000 + step, "name": "new"}], delete={"id": {"lt": (step + 1) * 1_000}})
    done = jazmin.compact(grown)
    print("   compacted:", done["row_count"], "rows,", done["bytes_before"], "bytes before and", done["bytes_after"], "after")
    # A shared file grown by syncs: each append leaves a chunk per person. regroup=True stores each person's rows
    # together, and the result also says how many grants were dropped because their time had passed (0 here).
    syncs = Path(folder) / "syncs.jzm"
    jazmin.write(syncs, [{"name": "person", "type": "string", "nullable": False}, {"name": "visit", "type": "int"}],
                 [{"person": "ann", "visit": 0}, {"person": "ben", "visit": 0}], key=owner,
                 access={"partition_by": "person",
                         "grants": [{"key": jazmin.generate_access_key(owner), "rows": [who], "columns": ["*"]} for who in ("ann", "ben")]})
    for day in range(1, 6):
        jazmin.append(syncs, key=owner, insert=[{"person": "ann", "visit": day}, {"person": "ben", "visit": day}])
    regrouped = jazmin.compact(syncs, key=owner, regroup=True)
    print("   regrouped:", regrouped["row_count"], "rows,", regrouped["expired_grants_removed"], "expired grants dropped")

    print("23. Giving a key more access, keeping what it has, and taking access away (the owner key does both)")
    with jazmin.open(ward_claims, key=thandi) as hers:
        print("   Thandi reads", hers.row_count, "row before")
    jazmin.grant_access(ward_claims, owner, thandi, rows=["W1", "W2"])  # her columns, label and limit stay as they are
    with jazmin.open(ward_claims, key=thandi) as hers:
        print("   and", hers.row_count, "rows after grant_access")
    jazmin.revoke_access(ward_claims, owner, thandi)
    try:
        jazmin.open(ward_claims, key=thandi)
    except jazmin.JazminKeyError as refused:
        print("   after revoke_access:", refused)

    print("24. New keys: a file's key changed, and a shared file given a new owner key")
    mine = Path(folder) / "mine.jzm"
    old_key, new_key = jazmin.generate_key(), jazmin.generate_key()
    jazmin.write(mine, [{"name": "id", "type": "int"}], [{"id": 1}, {"id": 2}], key=old_key)
    print("   rotate_key:", jazmin.rotate_key(mine, key=old_key, new_key=new_key)["bytes"], "bytes, opened by the new key only")
    team = Path(folder) / "team.jzm"
    lerato = jazmin.generate_access_key(owner)
    jazmin.write(team, [{"name": "id", "type": "int"}, {"name": "ward", "type": "string"}], [(1, "W1"), (2, "W2")], key=owner,
                 access={"partition_by": "ward", "grants": [{"key": lerato, "rows": ["W1"], "columns": "*", "label": "Lerato"}]})
    rotated = jazmin.rotate_owner_key(team, owner)
    hers = rotated["access_keys"][0]
    with jazmin.open(team, key=hers["key"]) as reader:
        print("   rotate_owner_key:", hers["label"], "has a new key and reads", reader.row_count, "row; the old keys open nothing")

    print("25. A key service: what a file says with no key, and the unlock token of an online key")
    online = Path(folder) / "online.jzm"
    sipho = jazmin.generate_access_key(owner)
    jazmin.write(online, [{"name": "id", "type": "int"}], [{"id": 1}, {"id": 2}], key=owner,
                 access={"grants": [{"key": sipho, "rows": "*", "columns": "*", "label": "Sipho", "unlock_token": jazmin.generate_unlock_token()}]})
    said = jazmin.inspect(online)
    print("   inspect:", "file", said["file_id"][:8] + "...", "shared" if said["access_controlled"] else "not shared")
    token = jazmin.issue_unlock_token(online, owner, jazmin.access_key_id(sipho))
    with jazmin.open(online, key=sipho, unlock_token=token) as reader:
        print("   issue_unlock_token: with it", jazmin.list_unlock_tokens(online, owner)[0]["label"], "reads", reader.row_count, "rows")
    print("26. A masked column as one column, as viewers show it (rows, columns and CSV)")
    with jazmin.open(Path(folder) / "locked.jzm", key=thandi) as hers:
        print("   as stored:", hers.rows().columns)
        print("   merged:   ", hers.rows(masked="merge").columns, "->", next(iter(hers.find(masked="merge")))["paid"])
        print("   to_csv writes it merged:", hers.to_csv(limit=1, newline="\n").strip().replace("\n", " | "))
        print("   to_columns, as to_arrow and to_pandas, when asked:", list(hers.to_columns(masked="merge")), "not", list(hers.to_columns()))

    print("27. An online key with no token: the error says what to ask the key service for")
    try:
        jazmin.open(online, key=sipho)
    except jazmin.JazminUnlockRequiredError as needed:
        token = jazmin.issue_unlock_token(online, owner, needed.key_id)  # what the key service does, with the owner key
        print("   file", needed.file_id[:8] + "...", "key", needed.key_id[:8] + "...", "-> token", token[:9] + "...")

    print("28. Portable copies for a page opened from disk: the file as a script, and the whole viewer as one page")
    statement = FIXTURES / "js-files-access.jzm"
    script = jazmin.portable_script(statement)  # byte-for-byte the Node and .NET libraries' portableScript
    print("   portable_script:", len(script), "chars; the browser reader's openScript() opens it (still encrypted)")
    page = jazmin.portable_html(statement, name="statement.jzm")  # the viewer's "Save as HTML", byte-for-byte portableHtml
    saved = Path(folder) / "statement.html"
    with open(saved, "w", encoding="utf-8", newline="") as handle:  # newline="" keeps the page's bytes as they are
        handle.write(page)
    print("   portable_html:", len(page), "chars ->", saved.name, "- open it in a browser, offline, and enter the key")
