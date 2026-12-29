"""One row of a table as a JSON Schema (draft 2020-12), from reader.json_schema() (J-8), against the shared golden
spec/conformance/json-schema.json: every fixture present must give its named schema byte-for-byte, the same text the
JavaScript library (the reference), .NET and the core give. Derived from the columns; no row is read."""

import json
import unittest
from pathlib import Path

import jazmin

SPEC = Path(__file__).resolve().parents[2] / "spec"
FIXTURES = SPEC / "fixtures"
GOLDEN = json.loads((SPEC / "conformance" / "json-schema.json").read_text(encoding="utf-8"))


class JsonSchemaTest(unittest.TestCase):
    def test_json_schema_matches_the_golden_for_every_fixture(self):
        checked = 0
        for entry in GOLDEN["fixtures"]:
            path = FIXTURES / entry["file"]
            if not path.exists():
                continue  # cross-writer fixtures are written when the fixtures are regenerated
            table = entry.get("table")
            with jazmin.open(path) as reader:
                target = reader.table(table) if table else reader
                expected = json.dumps(GOLDEN["schemas"][entry["schema"]])
                where = f"{entry['file']}{f' (table {table})' if table else ''}"
                self.assertEqual(json.dumps(target.json_schema()), expected, where)
                checked += 1
        self.assertGreater(checked, 0, "no schema fixtures were found in spec/fixtures")


if __name__ == "__main__":
    unittest.main()
