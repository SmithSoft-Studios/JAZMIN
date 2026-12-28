"""What the Python package adds to the core: Python values, exceptions, closing, threads and pandas.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import gc
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
PLAIN = FIXTURES / "js-plain.jzm"
SECRETS = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))  # made up, and published on purpose


class Values(unittest.TestCase):
    def test_each_type_is_the_python_type(self):
        with jazmin.open(PLAIN) as reader:
            row = next(r for r in reader if all(v is not None for v in r.values()))
        self.assertIs(type(row["id"]), int)
        self.assertIs(type(row["name"]), str)
        self.assertIs(type(row["score"]), float)
        self.assertIs(type(row["balance"]), Decimal)
        self.assertIs(type(row["joined"]), datetime)
        self.assertEqual(row["joined"].utcoffset(), timedelta(0))
        self.assertIs(type(row["active"]), bool)
        self.assertIs(type(row["blob"]), bytes)
        self.assertEqual(list(row), ["id", "name", "country", "score", "balance", "joined", "active", "blob", "extra"])

    def test_a_decimal_keeps_its_digits_and_a_datetime_its_milliseconds(self):
        written = {row["id"]: row for row in json.loads((FIXTURES / "dataset.json").read_text(encoding="utf-8"))["rows"]}
        with jazmin.open(PLAIN) as reader:
            checked = 0
            for row in reader:
                source = written[str(row["id"])]
                if row["balance"] is not None:
                    self.assertEqual(str(row["balance"]), source["balance"])  # '250.50', not '250.5'
                    checked += 1
                if row["joined"] is not None:
                    self.assertEqual(row["joined"], datetime.fromisoformat(source["joined"].replace("Z", "+00:00")))
        self.assertGreater(checked, 100)

    def test_lists_and_objects_are_lists_and_dicts(self):
        with jazmin.open(FIXTURES / "js-nested.jzm") as reader:
            rows = [row for row in reader if row["staff"] and row["head"]]
        self.assertTrue(rows)
        self.assertIs(type(rows[0]["staff"]), list)
        self.assertIs(type(rows[0]["head"]), dict)


class Opening(unittest.TestCase):
    def test_the_version_is_the_package_version(self):
        from importlib.metadata import PackageNotFoundError, version

        try:
            installed = version("jazmin")
        except PackageNotFoundError:
            self.skipTest("the package is not installed: the tests run from the source folder")
        self.assertEqual(jazmin.__version__, installed)

    def test_a_path_as_text_a_path_object_and_bytes_give_the_same_rows(self):
        with jazmin.open(PLAIN) as reader:
            expected = list(reader)
        data = PLAIN.read_bytes()
        for file in (str(PLAIN), data, bytearray(data)):
            with jazmin.open(file) as reader:
                self.assertEqual(list(reader), expected)

    def test_a_key_and_a_password(self):
        with jazmin.open(PLAIN) as reader:
            expected = list(reader)
        with jazmin.open(FIXTURES / "js-key.jzm", key=SECRETS["key"]) as reader:
            self.assertTrue(reader.encrypted)
            self.assertEqual(list(reader), expected)
            self.assertEqual(reader.verify()["checked_by"], "encryption")
        with jazmin.open(FIXTURES / "dotnet-password.jzm", password=SECRETS["password"]) as reader:
            self.assertEqual(list(reader), expected)

    def test_what_does_not_open_a_file(self):
        with self.assertRaises(jazmin.JazminKeyError):
            jazmin.open(FIXTURES / "js-key.jzm")
        with self.assertRaises(jazmin.JazminKeyError):
            jazmin.open(FIXTURES / "js-password.jzm", password="not the password")
        with self.assertRaises(jazmin.JazminKeyError):
            jazmin.open(PLAIN, key=SECRETS["key"])  # the caller believes the file is protected
        with self.assertRaises(jazmin.JazminFormatError):
            jazmin.open(b"not a JAZMIN file")
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.open(PLAIN, table="nobody")
        with self.assertRaises(FileNotFoundError):
            jazmin.open(FIXTURES / "no-such-file.jzm")
        with self.assertRaises(TypeError):
            jazmin.open(42)

    def test_every_error_of_the_library_is_a_jazmin_error(self):
        for kind in (jazmin.JazminFormatError, jazmin.JazminKeyError, jazmin.JazminValidationError, jazmin.JazminUnsupportedError):
            self.assertTrue(issubclass(kind, jazmin.JazminError))
        # A key that needs an unlock token, and a key that has expired, are key errors of their own kind.
        for kind in (jazmin.JazminUnlockRequiredError, jazmin.JazminAccessExpiredError):
            self.assertTrue(issubclass(kind, jazmin.JazminKeyError))

    def test_embedded_files_are_listed_and_read(self):
        # Spec 6.8: docs/za.bin is 600,000 bytes in three blocks; in the shared file it is for the keys with ZA rows.
        pattern = bytes((i * 31 + 7) & 255 for i in range(600_000))
        with jazmin.open(FIXTURES / "js-files-key.jzm", key=SECRETS["key"]) as reader:
            self.assertEqual([f["path"] for f in reader.files], ["docs/shared.bin", "docs/za.bin", "empty.txt", "img/logo.svg", "index.html"])
            html = next(f for f in reader.files if f["path"] == "index.html")
            self.assertEqual((html["type"], html["size"]), ("text/html", 23))
            self.assertEqual(reader.read_file("index.html"), b"<h1>JAZMIN interop</h1>")
            self.assertEqual(reader.read_file("empty.txt"), b"")
            self.assertEqual(reader.read_file("docs/za.bin"), pattern)
            self.assertEqual(reader.read_file_range("docs/za.bin", 262_140, 262_150), pattern[262_140:262_150])
            self.assertEqual(reader.read_file_range("docs/za.bin", 599_990), pattern[599_990:])
            self.assertEqual(reader.read_file_range("index.html"), b"<h1>JAZMIN interop</h1>")
            with self.assertRaises(jazmin.JazminValidationError):
                reader.read_file("docs/none.bin")
            with self.assertRaises(jazmin.JazminValidationError):
                reader.read_file_range("index.html", 24)
            with self.assertRaises(OverflowError):
                reader.read_file_range("index.html", -1)
        with jazmin.open(FIXTURES / "dotnet-files-access.jzm", key=SECRETS["sally"]) as sally:
            self.assertEqual([f["path"] for f in sally.files], ["docs/shared.bin", "empty.txt", "index.html"])
            self.assertEqual(sally.read_file("docs/shared.bin"), pattern)
            with self.assertRaises(jazmin.JazminValidationError):  # a file of another key's group: not there
                sally.read_file("docs/za.bin")
        with jazmin.open(FIXTURES / "js-plain.jzm") as plain:
            self.assertEqual(plain.files, [])

    def test_open_file_streams_an_embedded_file_block_by_block(self):
        # docs/za.bin is 600,000 bytes in three 256 KiB blocks: open_file yields it a block at a time.
        pattern = bytes((i * 31 + 7) & 255 for i in range(600_000))
        with jazmin.open(FIXTURES / "js-files-key.jzm", key=SECRETS["key"]) as reader:
            chunks = list(reader.open_file("docs/za.bin"))
            self.assertTrue(all(isinstance(c, bytes) for c in chunks))
            self.assertGreater(len(chunks), 1)  # more than one block
            self.assertTrue(all(len(c) <= 256 * 1024 for c in chunks))  # no block larger than one block
            self.assertEqual(b"".join(chunks), reader.read_file("docs/za.bin"))
            self.assertEqual(b"".join(chunks), pattern)
            # A short and an empty file are one block and no block.
            self.assertEqual(b"".join(reader.open_file("index.html")), b"<h1>JAZMIN interop</h1>")
            self.assertEqual(list(reader.open_file("empty.txt")), [])
            # A path this key does not see raises up front, before any block, as read_file does.
            with self.assertRaises(jazmin.JazminValidationError):
                reader.open_file("docs/none.bin")

    def test_a_shared_file_gives_each_key_what_it_was_granted(self):
        # Spec 7.6: Bob's key has the rows of country ZA, without the columns balance and blob; Sally's has BW and NA,
        # with every column; the owner key has everything; Carol's is an online key.
        shared = FIXTURES / "js-access.jzm"
        with jazmin.open(shared, key=SECRETS["key"]) as owner:
            self.assertEqual((owner.row_count, len(owner.columns)), (500, 9))
            self.assertEqual(owner.verify()["checked_by"], "signature")
            everything = list(owner)
        with jazmin.open(shared, key=SECRETS["bob"]) as bob:
            self.assertEqual(bob.row_count, 80)
            self.assertEqual([c["name"] for c in bob.columns], ["id", "name", "country", "score", "joined", "active", "extra"])
            rows = list(bob)
            self.assertEqual(rows, [{k: v for k, v in r.items() if k not in ("balance", "blob")} for r in everything if r["country"] == "ZA"])
            self.assertEqual(bob.count({"score": {"gte": 50}}), sum(1 for r in rows if r["score"] is not None and r["score"] >= 50))
            # A column the key cannot see is an unknown column, and only the owner checks the whole file.
            with self.assertRaises(jazmin.JazminValidationError):
                bob.count({"balance": {"gt": 1}})
            with self.assertRaises(jazmin.JazminValidationError):
                bob.verify()
        with jazmin.open(shared, key=SECRETS["sally"]) as sally:
            self.assertEqual(list(sally), [r for r in everything if r["country"] in ("BW", "NA")])
        with self.assertRaises(jazmin.JazminUnlockRequiredError):
            jazmin.open(shared, key=SECRETS["carol"])
        with self.assertRaises(jazmin.JazminKeyError):
            jazmin.open(shared)
        self.assertTrue(issubclass(jazmin.JazminError, Exception))

    def test_an_online_key_opens_with_its_unlock_token_and_a_key_expires(self):
        # Spec 7.7: Carol's key is an online key, and opens the file only with the unlock token the owner's key
        # service gives for that file. Hers and Erin's expire at the start of 2099.
        shared = FIXTURES / "js-access.jzm"
        tokens = json.loads((FIXTURES.parent / "conformance" / "unlock-tokens.json").read_text(encoding="utf-8"))
        token = tokens["js-access.jzm"]["carol"]
        with self.assertRaises(jazmin.JazminUnlockRequiredError):
            jazmin.open(shared, key=SECRETS["carol"])
        # access_state=False: these opens keep no record of the key's last use (the next test is about the record).
        quiet = {"access_state": False}
        with jazmin.open(shared, key=SECRETS["carol"], unlock_token=token, **quiet) as carol, jazmin.open(shared, key=SECRETS["erin"], **quiet) as erin:
            self.assertEqual(carol.row_count, 500)
            self.assertEqual(list(carol), list(erin))
        for wrong in (tokens["js-regrouped-access.jzm"]["carol"], token[:-1], "jzu1-AAAA", ""):
            with self.assertRaises(jazmin.JazminKeyError) as raised:
                jazmin.open(shared, key=SECRETS["carol"], unlock_token=wrong)
            self.assertNotIsInstance(raised.exception, jazmin.JazminUnlockRequiredError)
        # The clock: a key opens the file up to the moment it expires, and the time must say where it is.
        last = datetime(2099, 1, 1, tzinfo=timezone.utc)
        for who, more in (("erin", quiet), ("carol", {"unlock_token": token, **quiet})):
            with jazmin.open(shared, key=SECRETS[who], now=last, **more) as reader:
                self.assertEqual(reader.row_count, 500)
            with self.assertRaises(jazmin.JazminAccessExpiredError):
                jazmin.open(shared, key=SECRETS[who], now=last + timedelta(milliseconds=1), **more)
            with self.assertRaises(jazmin.JazminAccessExpiredError):
                jazmin.open(shared, key=SECRETS[who], now=datetime(2000, 1, 1, tzinfo=timezone.utc), **more)
        with jazmin.open(shared, key=SECRETS["bob"], now=datetime(2150, 1, 1, tzinfo=timezone(timedelta(hours=2)))) as bob:
            self.assertEqual(bob.row_count, 80)
        for not_a_time in (datetime(2099, 1, 1), "2099-01-01T00:00:00Z", 0):
            with self.assertRaises(TypeError):
                jazmin.open(shared, key=SECRETS["erin"], now=not_a_time)

    def test_a_key_that_expires_records_its_last_use(self):
        # Spec 7.7, check 3: the record is one small file for the file and the key, in the folder given. A clock
        # set back by more than five minutes since the last use is refused, and so is a record that was changed.
        shared = FIXTURES / "js-access.jzm"
        start = datetime(2098, 1, 1, tzinfo=timezone.utc)
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary) / "records"

            def use(who, now, state=folder):
                jazmin.open(shared, key=SECRETS[who], now=now, access_state=state).close()

            use("bob", start)  # a key that does not expire keeps no record
            self.assertFalse(folder.exists())
            use("erin", start)
            (record,) = folder.iterdir()
            self.assertEqual(record.name, "8d9ab708ab9967451502eb2f08054285.e0703e848ad7379b.json")
            self.assertEqual(json.loads(record.read_text())["lastSeen"], 4039372800000)
            use("erin", start + timedelta(minutes=10), str(folder))  # a folder as text
            use("erin", start + timedelta(minutes=5))
            with self.assertRaises(jazmin.JazminAccessExpiredError) as raised:
                use("erin", start + timedelta(minutes=4))
            self.assertIn("Clock rollback", str(raised.exception))
            use("erin", start + timedelta(minutes=4), False)  # no record: not noticed
            # The record the JavaScript library writes for this key at the moment it expires.
            use("erin", datetime(2099, 1, 1, tzinfo=timezone.utc))
            written = '{"lastSeen":4070908800000,"mac":"e24b6b78a387922e528bccaad366e8aefb6d1721fe93b9246a840d5a953f46c2"}'
            self.assertEqual(record.read_text(), written)
            record.write_text(written.replace("4070908800000", "1000"))
            with self.assertRaises(jazmin.JazminAccessExpiredError) as raised:
                use("erin", start)
            self.assertIn("was modified", str(raised.exception))
            for not_a_folder in (True, 1, b"records"):
                with self.assertRaises(TypeError):
                    use("erin", start, not_a_folder)

    def test_package_settings_and_what_viewers_may_do_with_a_file(self):
        # Spec 6.8: the settings are in the header, so every key reads them; actions steer viewers, not the library.
        with jazmin.open(FIXTURES / "js-document-key.jzm", key=SECRETS["key"]) as reader:
            self.assertEqual(reader.package, {"entry": "index.html", "title": "Document", "pdf": {"format": "Letter", "landscape": True, "scale": 0.9}})
            actions = {f["path"]: f["actions"] for f in reader.files}
            self.assertEqual(actions["data.csv"], {"open": False, "save": False})
            self.assertEqual(actions["index.html"], {"print": False, "pdf": {"format": "A5", "margin": {"top": "12mm"}}})
            self.assertEqual(actions["logo.svg"], {})
            self.assertEqual(len(reader.read_file("data.csv")), 8)  # read whatever its actions say
            reader.package["title"] = "changed"  # a copy: the reader's own is not changed
            self.assertEqual(reader.package["title"], "Document")
        with jazmin.open(FIXTURES / "js-files-access.jzm", key=SECRETS["bob"]) as bob:
            self.assertEqual(bob.package, {"entry": "index.html", "title": "Interop"})
        with jazmin.open(PLAIN) as reader:
            self.assertIsNone(reader.package)
            self.assertEqual(reader.files, [])
        # A file whose grants limit what keys send back keeps its edit settings per key: given as edit.
        with jazmin.open(FIXTURES / "edit-limits" / "js-edit-limits.jzm", key=SECRETS["sally"]) as sally:
            self.assertEqual(sally.package["edit"]["key"], ["ack"])
            self.assertNotIn("editByKey", sally.package)

    def test_saved_shapes_a_key_can_use_are_listed(self):
        # Spec 6.8. Bob does not see the balance column, so not the shape that uses it; Sally is not in the file
        # group of "South". "Countries" reads the second table, and "People with country" links to it.
        with jazmin.open(FIXTURES / "js-shapes-access.jzm", key=SECRETS["key"], access_state=False) as owner:
            self.assertEqual([s["name"] for s in owner.shapes], ["Balances", "Countries", "People by country", "People with country", "South"])
            by_name = {s["name"]: s for s in owner.shapes}
            self.assertEqual(by_name["Countries"]["table"], "countries")
            self.assertIsNone(by_name["South"]["table"])
            self.assertIsNone(by_name["South"]["description"])
            self.assertEqual([s["name"] for s in owner.shapes if s["default"]], ["People by country"])
            self.assertEqual(by_name["South"]["shape"], {"$rows": "id", "$limit": 3})
            self.assertTrue(by_name["Balances"]["description"].startswith("The first balances"))
        with jazmin.open(FIXTURES / "dotnet-shapes-access.jzm", key=SECRETS["bob"], access_state=False) as bob:
            self.assertEqual([s["name"] for s in bob.shapes], ["Countries", "People by country", "People with country", "South"])
        with jazmin.open(FIXTURES / "js-shapes-access.jzm", key=SECRETS["sally"], access_state=False) as sally:
            self.assertEqual([s["name"] for s in sally.shapes], ["Balances", "Countries", "People by country", "People with country"])
        with jazmin.open(PLAIN) as reader:
            self.assertEqual(reader.shapes, [])

    def test_an_export_shape_gives_json(self):
        # Spec 10.4. The text is what the JavaScript library gives for the same shape and file.
        shape = {"$groupBy": "country", "$sort": ["-country"], "$limit": 2, "$rows": {"country": "country", "people": {"$count": True}, "total": {"$sum": "balance"}, "ids": {"$rows": "id", "$limit": 2}}}
        with jazmin.open(PLAIN) as reader:
            text = reader.to_json(shape)
            self.assertEqual(text, '[{"country":"ZW","people":100,"total":23173.26,"ids":[3,8]},{"country":"ZA","people":80,"total":18541.05,"ids":[5,10]}]')
            # Numbers are exact in the text; a caller chooses how to read them.
            self.assertEqual(json.loads(text, parse_float=Decimal)[0]["total"], Decimal("23173.26"))
            self.assertEqual(reader.to_json({"$rows": "id", "$limit": 2}, pretty=True), "[\n  0,\n  1\n]\n")
            self.assertEqual(reader.to_json({"n": {"$count": True}}, filter={"country": "ZA", "score": {"gt": 0}}), '{"n":48}')
            self.assertEqual(reader.to_json({"big": {"$max": "id"}}), '{"big":9007199254740993}')
            with self.assertRaisesRegex(jazmin.JazminValidationError, r"Shape at people\[\]\.town: unknown or hidden column 'town'"):
                reader.to_json({"people": {"$rows": {"town": "town"}}})
            with self.assertRaisesRegex(jazmin.JazminValidationError, "No saved shape 'Nothing'"):
                reader.to_json("Nothing")
            with self.assertRaises(TypeError):
                reader.to_json(["id"])
            with self.assertRaises(ValueError):
                reader.to_json({"x": float("nan")})
        # A saved shape by name reads the table it was saved for.
        with jazmin.open(FIXTURES / "js-shapes-key.jzm", key=SECRETS["key"]) as reader:
            self.assertEqual(json.loads(reader.to_json("Countries"))[0], {"code": "BW", "people": 100})
            self.assertEqual(json.loads(reader.to_json("People by country", filter={"country": "ZA"})), [{"country": "ZA", "people": 80}])
            # A link to another table ($from): the country of each person, and the people of each country.
            self.assertEqual(json.loads(reader.to_json("People with country"))[:2], [{"id": 0, "country": None}, {"id": 1, "country": {"people": 100}}])
            people = {"$from": "people", "$on": {"country": "country"}}
            shape = {"$rows": {"country": "country", "last": {**people, "$rows": "id", "$sort": ["-id"], "$limit": 2}, "all": {**people, "$one": {"$count": True}}}, "$limit": 1}
            self.assertEqual(reader.table("countries").to_json(shape), '[{"country":"BW","last":[497,492],"all":100}]')
            with self.assertRaisesRegex(jazmin.JazminValidationError, r"Shape at shape\[\]\.c\.\$from: unknown table 'towns'"):
                reader.to_json({"$rows": {"c": {"$from": "towns", "$on": {"country": "country"}, "$one": "people"}}})
        # The linked table is read with the same key: Bob links only the people he was granted.
        with jazmin.open(FIXTURES / "js-shapes-access.jzm", key=SECRETS["bob"], access_state=False) as bob:
            seen = {"$rows": {"country": "country", "seen": {"$from": "people", "$on": {"country": "country"}, "$one": {"$count": True}}}}
            self.assertEqual(bob.table("countries").to_json(seen), '[{"country":"ZA","seen":80}]')
        with jazmin.open(FIXTURES / "js-shapes-access.jzm", key=SECRETS["bob"], access_state=False) as bob:
            with self.assertRaisesRegex(jazmin.JazminValidationError, "No saved shape 'Balances' is visible with this key"):
                bob.to_json("Balances")

    def test_a_shape_describes_its_json_schema(self):
        # Spec 5.4, 10.4. The schema is the one the JavaScript library gives (js/test/shape.test.js).
        columns = [
            {"name": "client", "type": "string"},
            {"name": "clientName", "type": "string"},
            {"name": "date", "type": "datetime"},
            {"name": "amount", "type": "float"},
            {"name": "fee", "type": "decimal"},
            {"name": "units", "type": "int"},
        ]
        rows = [{"client": "C1", "clientName": "ABC Corp", "date": datetime(2025, 3, 4, tzinfo=timezone.utc), "amount": 250.5, "fee": Decimal("1.25"), "units": 9}]
        statement = {
            "statement": {"$meta": "title"},
            "clients": {
                "$rows": {
                    "id": "client", "name": "clientName", "balance": {"$sum": "amount"}, "fees": {"$sum": "fee"},
                    "transactions": {"$rows": {"date": "date", "amount": "amount"}, "$sort": ["date"]},
                },
                "$groupBy": "client",
            },
            "total": {"$sum": "amount"}, "count": {"$count": True}, "units": {"$sum": "units"},
            "latest": {"$max": "date"}, "firstName": "clientName", "label": {"$value": "v1"}, "version": 2,
        }
        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, "statements.jzm")
            jazmin.write(path, columns, rows, metadata={"title": "March statements"})
            with jazmin.open(path) as reader:
                schema = reader.shape_schema(statement)
                self.assertEqual(schema["$schema"], "https://json-schema.org/draft/2020-12/schema")
                self.assertEqual(schema["additionalProperties"], False)
                self.assertEqual(list(schema["required"]), list(statement.keys()))  # every member, in order
                client = schema["properties"]["clients"]["items"]
                self.assertEqual(client["properties"]["id"], {"type": ["string", "null"]})
                self.assertEqual(client["properties"]["balance"], {"type": ["number", "null"]})
                self.assertEqual(client["properties"]["transactions"]["items"]["properties"]["date"], {"type": ["string", "null"], "format": "date-time"})
                self.assertEqual(schema["properties"]["count"], {"type": "integer", "minimum": 0})
                self.assertEqual(schema["properties"]["units"], {"type": ["integer", "null"]})
                self.assertEqual(schema["properties"]["latest"], {"type": ["string", "null"], "format": "date-time"})
                self.assertEqual(schema["properties"]["firstName"], {"type": ["string", "null"]})
                self.assertEqual(schema["properties"]["label"], {"const": "v1"})
                self.assertEqual(schema["properties"]["version"], {"const": 2})
                self.assertEqual(schema["properties"]["statement"], {})  # $meta allows any JSON
                # The keys keep their order, so the dict serializes exactly as the reference does.
                self.assertEqual(json.dumps(schema["properties"]["count"]), '{"type": "integer", "minimum": 0}')
        # A column that is not nullable keeps its type inside a list; the root set may be empty, so there it is null.
        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, "ids.jzm")
            jazmin.write(path, [{"name": "id", "type": "int", "nullable": False}], [{"id": 1}])
            with jazmin.open(path) as reader:
                self.assertEqual(
                    reader.shape_schema({"ids": {"$rows": "id"}, "first": "id"})["properties"],
                    {"ids": {"type": "array", "items": {"type": "integer"}}, "first": {"type": ["integer", "null"]}},
                )
        # A saved shape by name, and a link, are described as to_json runs them.
        with jazmin.open(FIXTURES / "js-shapes-key.jzm", key=SECRETS["key"]) as reader:
            self.assertEqual(reader.shape_schema("Countries")["$schema"], "https://json-schema.org/draft/2020-12/schema")
            linked = {"$rows": {"id": "id", "country": {"$from": "countries", "$on": {"country": "country"}, "$one": {"people": "people"}}}}
            schema = reader.shape_schema(linked)
            self.assertEqual(schema["type"], "array")
            self.assertEqual(schema["items"]["properties"]["country"]["type"], ["object", "null"])  # a $one link
            with self.assertRaisesRegex(jazmin.JazminValidationError, "No saved shape 'Nothing'"):
                reader.shape_schema("Nothing")
            with self.assertRaises(TypeError):
                reader.shape_schema(["id"])

    def test_an_export_shape_gives_xml(self):
        # Spec 10.3, 10.4. The text is what the JavaScript library gives for the same shape and file.
        shape = {"people": {"$rows": {"id": "id", "name": "name", "score": "score"}, "$filter": {"id": {"in": [0, 1]}}, "$xmlItem": "person"}, "first name": "name", "n": {"$count": True}}
        expected = (
            '<?xml version="1.0" encoding="UTF-8"?>\n<export>\n  <people>\n    <person>\n      <id>0</id>\n    </person>\n'
            "    <person>\n      <id>1</id>\n      <name>Person 1 Smith</name>\n      <score>-39.75</score>\n    </person>\n  </people>\n"
            "  <n>500</n>\n</export>\n"
        )
        with jazmin.open(PLAIN) as reader:
            self.assertEqual(reader.to_xml(shape), expected)
            self.assertEqual(reader.to_xml({"$rows": "id", "$limit": 2}, root="ids"), '<?xml version="1.0" encoding="UTF-8"?>\n<ids>\n  <item>0</item>\n  <item>1</item>\n</ids>\n')
            self.assertEqual(reader.to_xml({"n": {"$count": True}}, filter={"country": "ZA", "score": {"gt": 0}}).splitlines()[2], "  <n>48</n>")
            with self.assertRaisesRegex(jazmin.JazminValidationError, "'two words' is not a valid XML element name"):
                reader.to_xml(shape, root="two words")
            with self.assertRaisesRegex(jazmin.JazminValidationError, "characters that XML 1.0 cannot represent"):
                reader.to_xml({"bell": {"$value": "a\x07b"}})
            with self.assertRaisesRegex(jazmin.JazminValidationError, r"Shape at people\[\]\.town: unknown or hidden column 'town'"):
                reader.to_xml({"people": {"$rows": {"town": "town"}}})
            with self.assertRaises(TypeError):
                reader.to_xml(["id"])
        with jazmin.open(FIXTURES / "js-shapes-key.jzm", key=SECRETS["key"]) as reader:
            self.assertIn("<people>100</people>", reader.to_xml("People with country", root="people"))

    def test_rows_as_an_arrow_stream(self):
        # The stream needs no other package: any Arrow library reads it.
        end = b"\xff\xff\xff\xff\x00\x00\x00\x00"
        with jazmin.open(FIXTURES / "js-plain.jzm") as reader:
            stream = reader.to_arrow_ipc()
            self.assertIsInstance(stream, bytes)
            self.assertEqual((stream[:4], stream[-8:], len(stream) % 8), (b"\xff" * 4, end, 0))
            few = reader.to_arrow_ipc({"country": "ZA"}, select=["score", "id"], limit=7)
            none = reader.to_arrow_ipc({"id": -1})
            self.assertTrue(len(few) < len(stream) // 10 and len(none) < 1500)
            self.assertTrue(none.endswith(end))
            with self.assertRaises(jazmin.JazminValidationError):
                reader.to_arrow_ipc(select=["nobody"])
            with self.assertRaises(TypeError):
                reader.to_arrow_ipc("country")

    def test_rows_as_a_pyarrow_table(self):
        try:
            import pyarrow
        except ImportError:
            # Without pyarrow the package still works, and says what to install.
            with jazmin.open(FIXTURES / "js-plain.jzm") as reader:
                with self.assertRaisesRegex(ImportError, r"pip install jazmin\[arrow\]"):
                    reader.to_arrow()
            self.skipTest("pyarrow is not installed")

        def plain(value):
            if isinstance(value, Decimal):
                return str(value)
            if isinstance(value, list):
                return [plain(v) for v in value]
            if isinstance(value, dict):
                return {name: plain(v) for name, v in value.items()}
            return value

        def as_rows_give(value, column):
            # What Arrow holds as text, the rows give as values: JSON, wherever it is.
            if value is None:
                return None
            if column["type"] == "json":
                return json.loads(value)
            if column["type"] == "list":
                return [as_rows_give(v, column["item"]) for v in value]
            if column["type"] == "object":
                return {f["name"]: as_rows_give(value[f["name"]], f) for f in column["fields"]}
            return value

        for name in ("js-plain.jzm", "dotnet-plain.jzm", "js-nested.jzm", "dotnet-nested.jzm", "js-decimals.jzm"):
            with jazmin.open(FIXTURES / name) as reader:
                table = reader.to_arrow()
                table.validate(full=True)
                rows = list(reader.rows())
                self.assertEqual((table.num_rows, table.column_names), (len(rows), [c["name"] for c in reader.columns]), name)
                for column in reader.columns:
                    got = [as_rows_give(v, column) for v in table.column(column["name"]).to_pylist()]
                    self.assertEqual(got, [plain(row[column["name"]]) for row in rows], f"{name} {column['name']}")
        with jazmin.open(FIXTURES / "js-plain.jzm") as reader:
            table = reader.to_arrow()
            types = {field.name: str(field.type) for field in table.schema}
            self.assertEqual((types["id"], types["score"], types["active"], types["blob"]), ("int64", "double", "bool", "binary"))
            self.assertEqual((types["name"], types["balance"], types["joined"]), ("string", "string", "timestamp[ms, tz=UTC]"))
            self.assertFalse(table.schema.field("id").nullable)
            self.assertTrue(table.schema.field("name").nullable)
            # A decimal is its text, and says so; a JSON value is its text.
            self.assertEqual(table.schema.field("balance").metadata, {b"jazmin:type": b"decimal"})
            self.assertEqual(table.column("balance")[5].as_py(), "5.05")
            self.assertEqual(json.loads(table.column("extra")[50].as_py()), {"i": 50, "tags": ["x", True]})
            few = reader.to_arrow({"country": "ZA"}, select=["score", "id"], limit=7, reverse=True)
            self.assertEqual(few.column_names, ["score", "id"])
            self.assertEqual(few.column("id").to_pylist(), [r["id"] for r in reader.find({"country": "ZA"}, limit=7, reverse=True)])
            none = reader.to_arrow({"id": -1})
            self.assertEqual((none.num_rows, none.column_names), (0, table.column_names))
        # The table's columns are the core's own buffer, given to pyarrow: it lives as long as the table, after the
        # reader is closed and gone, and as long as a column or slice of it.
        reader = jazmin.open(FIXTURES / "js-plain.jzm")
        expected = [(row["id"], row["name"]) for row in reader.rows()]
        names = reader.to_arrow(select=["id", "name"]).column("name").slice(100)
        table = reader.to_arrow(select=["id", "name"])
        reader.close()
        del reader
        gc.collect()
        table.validate(full=True)
        self.assertEqual(list(zip(table.column("id").to_pylist(), table.column("name").to_pylist())), expected)
        self.assertEqual(names.to_pylist(), [name for _, name in expected[100:]])
        with jazmin.open(FIXTURES / "js-nested.jzm") as reader:
            types = {field.name: str(field.type) for field in reader.to_arrow().schema}
            self.assertEqual(types["head"], "struct<city: string, at: struct<lat: double, lng: double>>")
            self.assertEqual(types["grid"], "list<item: list<item: int64>>")

    def test_a_masked_column_is_a_column_once_its_lock_is_opened(self):
        # Spec 7.6.8: a key granted a masked column is told it is there, and reads it once its lock is opened.
        tokens = json.loads((FIXTURES.parent / "conformance" / "unlock-tokens.json").read_text(encoding="utf-8"))["js-masks-access.jzm"]
        file = FIXTURES / "js-masks-access.jzm"
        names = lambda reader: [c["name"] for c in reader.columns]
        with jazmin.open(file, key=SECRETS["key"], access_state=False) as owner:
            self.assertEqual([(m["column"], m["type"], m["lock"]["id"], m["lock"]["unlocked"], m["at"]) for m in owner.masked], [("name", "string", "names", True, 1), ("score", "float", "scores", True, 3), ("joined", "datetime", "dates", True, 5)])
            self.assertEqual(len(owner.columns), 11)
        with jazmin.open(file, key=SECRETS["bob"], access_state=False) as bob:
            closed = ["id", "country", "active", "extra", "name_shown", "name_unmasked"]
            self.assertEqual(names(bob), closed)
            self.assertEqual(
                bob.masked,
                [
                    {"column": "name", "type": "string", "group": "mask.name", "lock": {"id": "names", "kind": "online", "unlocked": False, "key_service": None}, "shown": "name_shown", "unmasked": "name_unmasked", "at": 1},
                    {"column": "score", "type": "float", "group": "mask.score", "lock": {"id": "scores", "kind": "password", "unlocked": False, "key_service": None}, "shown": None, "unmasked": None, "at": 2},
                ],
            )
            self.assertEqual([lock["id"] for lock in bob.locks], ["names", "scores"])
            with self.assertRaises(jazmin.JazminValidationError):
                list(bob.find({"score": {"gt": 0}}))
            self.assertTrue(next(bob.find({"id": 155}))["name_shown"].startswith("P••••"))
            self.assertEqual(next(bob.find({"id": 5}))["name_unmasked"], "Person 5 Smith")
            with self.assertRaisesRegex(jazmin.JazminKeyError, "Wrong password for lock 'scores'"):
                bob.unlock("scores", password="see-score")
            with self.assertRaisesRegex(jazmin.JazminValidationError, "No lock 'dates' is visible with this key"):
                bob.unlock("dates", password="see-dates")
            rows = bob.rows(limit=2)
            bob.unlock("scores", password="see-scores")
            self.assertEqual(names(bob), ["id", "country", "score", "active", "extra", "name_shown", "name_unmasked"])
            self.assertEqual(next(bob.find({"id": 155}))["score"], -1.25)
            self.assertEqual([r["id"] for r in bob.find({"score": {"gt": 80}})], [485, 490])
            self.assertEqual([m["lock"]["unlocked"] for m in bob.masked], [False, True])
            # Rows that were being read keep the columns they started with.
            self.assertEqual(rows.columns, closed)
            self.assertEqual([list(r) for r in rows], [closed, closed])
            bob.unlock("names", unlock_token=tokens["lock-names"])
            self.assertEqual(names(bob)[:2], ["id", "name"])
            self.assertTrue(next(bob.find({"id": 155}))["name"].startswith("Person 155 "))
            self.assertIsNone(next(bob.find({"id": 5}))["name"])
        with jazmin.open(file, key=SECRETS["sally"], access_state=False) as sally:
            with self.assertRaisesRegex(jazmin.JazminKeyError, "Wrong password or unlock token for lock 'dates'"):
                sally.unlock("dates", password="see-dates", unlock_token=tokens["lock-names"])
            sally.unlock("dates", password="see-dates", unlock_token=tokens["lock-dates"])
            self.assertEqual(next(sally.find({"id": 152}))["joined"].isoformat(), "2015-02-14T08:00:00+00:00")
        with jazmin.open(file, key=SECRETS["erin"], access_state=False) as erin:
            self.assertEqual((erin.masked, erin.locks), ([], []))
        with jazmin.open(FIXTURES / "js-plain.jzm") as plain:
            self.assertEqual(plain.masked, [])

    def test_a_locked_file_is_read_once_its_lock_is_opened(self):
        # Spec 6.8.1: a password, an unlock token, or both; the owner key opens every lock.
        tokens = json.loads((FIXTURES.parent / "conformance" / "unlock-tokens.json").read_text(encoding="utf-8"))["js-locks-access.jzm"]
        file = FIXTURES / "js-locks-access.jzm"
        with jazmin.open(file, key=SECRETS["key"]) as owner:
            self.assertEqual([(lock["id"], lock["kind"], lock["unlocked"]) for lock in owner.locks], [("board", "both", True), ("contracts", "password", True), ("payroll", "online", True)])
            self.assertEqual([lock["key_service"] for lock in owner.locks], ["https://keys.example/jazmin", None, "https://pay.example/unlock"])
            self.assertEqual(owner.read_file("contracts/za.txt"), b"Contract for ZA")
        with jazmin.open(file, key=SECRETS["bob"]) as bob:
            self.assertEqual({f["path"]: f["lock"] for f in bob.files}["contracts/za.txt"], "contracts")
            self.assertIsNone({f["path"]: f["lock"] for f in bob.files}["index.html"])
            with self.assertRaisesRegex(jazmin.JazminFileLockedError, r"File 'contracts/za.txt' is locked \(lock 'contracts'\): unlock it with its password"):
                bob.read_file("contracts/za.txt")
            self.assertTrue(issubclass(jazmin.JazminFileLockedError, jazmin.JazminKeyError))
            with self.assertRaisesRegex(jazmin.JazminKeyError, "Wrong password for lock 'contracts'"):
                bob.unlock("contracts", password="open-contract")
            with self.assertRaisesRegex(jazmin.JazminValidationError, "Lock 'contracts' needs its password"):
                bob.unlock("contracts")
            with self.assertRaisesRegex(jazmin.JazminValidationError, "No lock 'payroll' is visible with this key"):
                bob.unlock("payroll", password="x")
            bob.unlock("contracts", password="open-contracts")
            self.assertEqual(bob.read_file("contracts/za.txt"), b"Contract for ZA")
            self.assertEqual(bob.read_file_range("contracts/terms.txt", 6, 9), b"for")
            self.assertEqual([lock["unlocked"] for lock in bob.locks], [False, True])
            bob.unlock("board", password="board-password", unlock_token=tokens["lock-board"])
            self.assertEqual(bob.read_file("board/minutes.txt"), b"Minutes of the board")
        with jazmin.open(file, key=SECRETS["sally"]) as sally:
            with self.assertRaisesRegex(jazmin.JazminKeyError, "Wrong unlock token for lock 'payroll'"):
                sally.unlock("payroll", unlock_token=tokens["lock-board"])
            sally.unlock("payroll", unlock_token=tokens["lock-payroll"])
            self.assertEqual(len(sally.read_file("pay/slips.bin")), 600_000)
        with jazmin.open(PLAIN) as reader:
            self.assertEqual(reader.locks, [])

    def test_package_settings_that_are_not_an_object_are_damage(self):
        # Spec 6.8: the settings are a JSON object. The fixture's are an array: the rows read, the settings do not.
        with jazmin.open(FIXTURES / "damaged" / "package-not-an-object.jzm") as reader:
            self.assertEqual(reader.row_count, 10)
            with self.assertRaisesRegex(jazmin.JazminFormatError, "not a JSON object"):
                reader.package
            with self.assertRaisesRegex(jazmin.JazminFormatError, "not a JSON object"):
                reader.verify()

    def test_a_quick_check_matches_the_full_check(self):
        # A plain file: the quick check gives the same result as the full one. It is a keyword-only argument.
        for name in ("js-plain.jzm", "dotnet-plain.jzm", "rust-plain.jzm"):
            with jazmin.open(FIXTURES / name) as reader:
                full = reader.verify()
                self.assertEqual(reader.verify(quick=True), full, name)
                self.assertEqual(full["checked_by"], "checksum", name)
                with self.assertRaises(TypeError):
                    reader.verify(True)
        # A file with a key is checked the same either way: the tag covers the envelope, so the quick check decrypts too.
        with jazmin.open(FIXTURES / "js-key.jzm", key=SECRETS["key"]) as reader:
            self.assertEqual(reader.verify(quick=True), reader.verify())
        # Damage in a section's payload: the quick check catches it (its CRC-32) as the full check does, and it checks
        # a subset of what the full check does, so it never fails on a file the full check passes.
        whole = PLAIN.read_bytes()
        caught = 0
        with tempfile.TemporaryDirectory() as tmp:
            bad = Path(tmp) / "damaged.jzm"
            for at in range(64, len(whole) - 44, 499):
                data = bytearray(whole)
                data[at] ^= 0x55
                bad.write_bytes(bytes(data))
                try:
                    reader = jazmin.open(bad)
                except jazmin.JazminError:
                    continue
                with reader:
                    full_bad = self._format_error(lambda: reader.verify())
                    quick_bad = self._format_error(lambda: reader.verify(quick=True))
                if quick_bad:
                    self.assertTrue(full_bad, f"the quick check failed where the full check passed at {at}")
                if full_bad and quick_bad:
                    caught += 1
        self.assertGreater(caught, 3)

    @staticmethod
    def _format_error(check):
        try:
            check()
            return False
        except jazmin.JazminFormatError:
            return True

    def test_a_secret_is_not_in_an_error_or_a_repr(self):
        wrong = "jzk1-" + "A" * 47
        with self.assertRaises(jazmin.JazminKeyError) as raised:
            jazmin.open(FIXTURES / "js-key.jzm", key=wrong)
        self.assertNotIn("AAAA", str(raised.exception))
        with jazmin.open(FIXTURES / "js-key.jzm", key=SECRETS["key"]) as reader:
            self.assertNotIn(SECRETS["key"][5:], repr(reader))


class Closing(unittest.TestCase):
    def test_a_with_block_closes_and_a_closed_reader_says_so(self):
        with jazmin.open(PLAIN) as reader:
            self.assertFalse(reader.closed)
            rows = reader.rows()
            next(rows)
        self.assertTrue(reader.closed)
        self.assertEqual(repr(reader), "<jazmin.Reader closed>")
        for use in (lambda: reader.row_count, lambda: reader.get(1), lambda: reader.count(), lambda: reader.rows(), lambda: reader.verify()):
            with self.assertRaisesRegex(ValueError, "closed"):
                use()
        with self.assertRaisesRegex(ValueError, "closed"):
            for _ in rows:  # the rows already read may still come; the next chunk is not read
                pass
        reader.close()  # closing twice is not an error

    def test_closing_one_reader_of_a_file_closes_them_all(self):
        reader = jazmin.open(FIXTURES / "js-tables.jzm")
        other = reader.table(reader.tables[-1])
        self.assertNotEqual(other.name, reader.name)
        other.close()
        self.assertTrue(reader.closed)

    def test_the_file_can_be_removed_after_close(self):
        # On Windows an open file cannot be removed: this fails there if anything still holds it.
        folder = tempfile.mkdtemp()
        try:
            copy = Path(folder) / "copy.jzm"
            shutil.copyfile(PLAIN, copy)
            reader = jazmin.open(copy)
            rows = reader.rows()
            next(rows)
            reader.close()
            os.remove(copy)
            self.assertFalse(copy.exists())
        finally:
            shutil.rmtree(folder, ignore_errors=True)


class Imports(unittest.TestCase):
    def test_decimal_and_datetime_are_imported_when_a_value_needs_them(self):
        # In a fresh process: these tests import both themselves.
        script = (
            "import sys, jazmin\n"
            "r = jazmin.open(sys.argv[1])\n"
            "def seen(): return [m for m in ('decimal', 'datetime') if m in sys.modules]\n"
            "list(r.find({'id': {'lt': 5}}, select=['id', 'name', 'score']))\n"
            "print(seen())\n"
            "list(r.find({'id': {'lt': 5}}, select=['balance']))\n"
            "print(seen())\n"
            "list(r.find({'id': {'lt': 5}}, select=['joined']))\n"
            "print(seen())\n"
        )
        out = subprocess.run([sys.executable, "-c", script, str(PLAIN)], capture_output=True, text=True, check=True).stdout
        self.assertEqual(out.split("\n")[:3], ["[]", "['decimal']", "['decimal', 'datetime']"])

    def test_a_writer_of_neither_imports_neither(self):
        script = (
            "import sys, jazmin\n"
            "def seen(): return [m for m in ('decimal', 'datetime') if m in sys.modules]\n"
            "jazmin.write(sys.argv[1], [{'name': 'id', 'type': 'int'}, {'name': 'n', 'type': 'string'}], [(1, 'a')])\n"
            "print(seen())\n"
            "jazmin.write(sys.argv[1], [{'name': 'd', 'type': 'decimal'}], [('1.50',), (2,)])\n"
            "print(seen())\n"
            "jazmin.write(sys.argv[1], [{'name': 't', 'type': 'datetime'}], [(None,)])\n"
            "print(seen())\n"
        )
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "w.jzm")
            out = subprocess.run([sys.executable, "-c", script, path], capture_output=True, text=True, check=True).stdout
        # Text and ints in a decimal column, and nulls in a time column, need neither module.
        self.assertEqual(out.split("\n")[:3], ["[]", "[]", "[]"])


class Queries(unittest.TestCase):
    def setUp(self):
        self.reader = jazmin.open(PLAIN)
        self.addCleanup(self.reader.close)
        self.all = list(self.reader)

    def test_len_iteration_count_and_get_agree(self):
        self.assertEqual(len(self.reader), 500)
        self.assertEqual(len(self.all), 500)
        self.assertEqual(self.reader.count(), 500)
        self.assertEqual(self.reader.get(250), self.all[250])
        with self.assertRaises(jazmin.JazminValidationError):
            self.reader.get(500)
        with self.assertRaises(OverflowError):
            self.reader.get(-1)

    def test_select_offset_limit_and_reverse(self):
        rows = self.reader.rows(select=["name", "id"], offset=10, limit=5, reverse=True)
        self.assertEqual(rows.columns, ["name", "id"])
        self.assertEqual(list(rows), [{"name": r["name"], "id": r["id"]} for r in self.all[::-1][10:15]])
        self.assertEqual(list(self.reader.rows(limit=0)), [])

    def test_a_filter_takes_python_values(self):
        def ids(filter):
            return [row["id"] for row in self.reader.find(filter, select=["id"])]

        def expect(test):
            return [row["id"] for row in self.all if test(row)]

        some = next(row for row in self.all if row["balance"] is not None and row["joined"] is not None)
        self.assertEqual(ids({"balance": some["balance"]}), expect(lambda r: r["balance"] == some["balance"]))
        self.assertEqual(ids({"balance": {"gt": Decimal("1E+2")}}), expect(lambda r: r["balance"] is not None and r["balance"] > 100))
        self.assertEqual(ids({"joined": {"gte": some["joined"]}}), expect(lambda r: r["joined"] is not None and r["joined"] >= some["joined"]))
        # A moment is the same moment in any time zone.
        elsewhere = some["joined"].astimezone(timezone(timedelta(hours=2)))
        self.assertEqual(ids({"joined": elsewhere}), ids({"joined": some["joined"]}))
        day = some["joined"].date()
        midnight = datetime(day.year, day.month, day.day, tzinfo=timezone.utc)
        self.assertEqual(ids({"joined": {"lt": day}}), expect(lambda r: r["joined"] is not None and r["joined"] < midnight))
        self.assertIs(type(day), date)
        self.assertEqual(ids({"id": {"in": (3, 5, 8)}}), [3, 5, 8])
        self.assertEqual(ids({"id": {"in": [3, 5, 8]}, "active": True}), expect(lambda r: r["id"] in (3, 5, 8) and r["active"] is True))
        self.assertEqual(ids(None), expect(lambda r: True))
        self.assertEqual(self.reader.count({"id": {"lt": 10}}), 10)

    def test_a_filter_that_cannot_be_used_is_refused(self):
        naive = datetime(2024, 1, 1)
        with self.assertRaisesRegex(jazmin.JazminValidationError, "time zone"):
            self.reader.count({"joined": {"gt": naive}})
        with self.assertRaises(jazmin.JazminValidationError):
            self.reader.count({"score": float("nan")})
        with self.assertRaises(jazmin.JazminValidationError):
            self.reader.count({"nobody": 1})
        with self.assertRaises(jazmin.JazminValidationError):
            self.reader.count({1: 1})
        with self.assertRaises(TypeError):
            self.reader.count("country = 'ZA'")
        with self.assertRaises(TypeError):
            self.reader.count({"id": object()})
        itself = {}
        itself["and"] = [itself]
        with self.assertRaisesRegex(jazmin.JazminValidationError, "deeply"):
            self.reader.count(itself)

    def test_several_threads_read_one_file_at_once(self):
        results, errors = [], []

        def read():
            try:
                results.append(list(self.reader.find({"id": {"gte": 0}})))
            except Exception as error:  # noqa: BLE001 - reported below
                errors.append(error)

        threads = [threading.Thread(target=read) for _ in range(8)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(errors, [])
        self.assertTrue(all(rows == self.all for rows in results))
        self.assertEqual(len(results), 8)

    def test_columns_as_lists(self):
        lists = self.reader.to_columns({"id": {"lt": 20}}, select=["id", "balance"])
        self.assertEqual(list(lists), ["id", "balance"])
        self.assertEqual(lists["id"], list(range(20)))
        self.assertEqual(lists["balance"], [row["balance"] for row in self.all[:20]])


class Pandas(unittest.TestCase):
    def test_a_frame_holds_the_rows(self):
        try:
            import pandas  # noqa: F401
        except ImportError:
            # Without pandas the package still works, and says what to install.
            with jazmin.open(PLAIN) as reader:
                with self.assertRaisesRegex(ImportError, r"pip install jazmin\[pandas\]"):
                    reader.to_pandas()
            self.skipTest("pandas is not installed")
        with jazmin.open(PLAIN) as reader:
            rows = list(reader)
            frame = reader.to_pandas()
            few = reader.to_pandas({"country": "ZA"}, select=["id", "score"], limit=7)
        self.assertEqual(list(frame.columns), list(rows[0]))
        self.assertEqual(len(frame), 500)
        self.assertEqual(frame["id"].tolist(), [row["id"] for row in rows])
        self.assertEqual(str(frame["joined"].dtype.tz), "UTC")
        self.assertEqual([None if v != v else v for v in frame["name"].tolist()], [row["name"] for row in rows])
        self.assertEqual(few["id"].tolist(), [row["id"] for row in rows if row["country"] == "ZA"][:7])
        self.assertEqual(list(few.columns), ["id", "score"])


if __name__ == "__main__":
    unittest.main()
