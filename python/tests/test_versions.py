"""Versions from Python (spec 11.3): a file's history enumerated newest first, each version's note and live row
count, and opening the file as of an earlier version. The same results as the Rust core and the JavaScript and .NET
libraries, proven against the cross-language fixtures.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import json
import shutil
import tempfile
import unittest
from datetime import datetime
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"

COLUMNS = [
    {"name": "id", "type": "int", "nullable": False},
    {"name": "country", "type": "string"},
]


def ids(path, **options):
    with jazmin.open(path, **options) as reader:
        return sorted(row["id"] for row in reader)


class Versions(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-versions-"))
        self.addCleanup(shutil.rmtree, self.folder, True)

    def written(self):
        """A file with three versions: the full write and two appends, each with a note."""
        path = self.folder / "people.jzm"
        jazmin.write(path, columns=COLUMNS, rows=[{"id": 1, "country": "ZA"}, {"id": 2, "country": "NG"}, {"id": 3, "country": "ZA"}], note="first write")
        jazmin.append(path, insert=[{"id": 4, "country": "KE"}, {"id": 5, "country": "ZA"}], note="added east africa")
        jazmin.append(path, insert=[{"id": 6, "country": "NA"}], delete={"id": {"eq": 1}}, note="added NA, dropped 1")
        return path

    def test_a_new_file_is_one_version_with_no_note(self):
        path = self.folder / "one.jzm"
        jazmin.write(path, columns=COLUMNS, rows=[{"id": 1, "country": "ZA"}])
        with jazmin.open(path) as reader:
            versions = reader.versions()
        self.assertEqual(len(versions), 1)
        self.assertEqual(versions[0]["version"], 0)
        self.assertIsNone(versions[0]["note"])
        self.assertIsInstance(versions[0]["written_at"], datetime)
        self.assertEqual([t["rows"] for t in versions[0]["rows"]], [1])

    def test_versions_are_newest_first_with_notes_and_live_rows(self):
        with jazmin.open(self.written()) as reader:
            versions = reader.versions()
        self.assertEqual([v["version"] for v in versions], [2, 1, 0])
        self.assertEqual([v["note"] for v in versions], ["added NA, dropped 1", "added east africa", "first write"])
        self.assertEqual([sum(t["rows"] for t in v["rows"]) for v in versions], [5, 5, 3])
        for v in versions:
            # written_at is a timezone-aware datetime (spec 11.3 records the moment each version was written).
            self.assertIsNotNone(v["written_at"].tzinfo)

    def test_open_as_of_an_earlier_version(self):
        path = self.written()
        self.assertEqual(ids(path), [2, 3, 4, 5, 6])
        self.assertEqual(ids(path, as_of=2), [2, 3, 4, 5, 6])
        self.assertEqual(ids(path, as_of=1), [1, 2, 3, 4, 5])
        self.assertEqual(ids(path, as_of=0), [1, 2, 3])

    def test_a_version_past_the_newest_is_refused(self):
        path = self.written()
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.open(path, as_of=3)

    def test_compaction_collapses_the_history(self):
        path = self.written()
        jazmin.compact(path)
        with jazmin.open(path) as reader:
            versions = reader.versions()
        self.assertEqual(len(versions), 1)
        self.assertEqual(versions[0]["version"], 0)
        self.assertEqual(sorted(row["id"] for row in jazmin.open(path)), [2, 3, 4, 5, 6])

    def test_reads_the_cross_language_fixtures(self):
        expected = json.loads((FIXTURES / "versioned-expected.json").read_text(encoding="utf-8"))
        for name in ("js-versioned.jzm", "dotnet-versioned.jzm"):
            path = FIXTURES / name
            with jazmin.open(path) as reader:
                versions = reader.versions()
            self.assertEqual([v["version"] for v in versions], [e["version"] for e in expected["versions"]], name)
            self.assertEqual([v["note"] for v in versions], [e["note"] for e in expected["versions"]], name)
            self.assertEqual([sum(t["rows"] for t in v["rows"]) for v in versions], [e["rows"] for e in expected["versions"]], name)
            for k, want in expected["asOf"].items():
                self.assertEqual(ids(path, as_of=int(k)), want, f"{name} as_of {k}")

    def test_an_old_appended_fixture_enumerates_by_scanning(self):
        # Files written before versions (format 1.0-1.7.x) carry no version chain, so versions() falls back to the
        # backward trailer scan (spec 11.2). js-appended.jzm is two versions, 400 then 490 live rows, no notes.
        with jazmin.open(FIXTURES / "js-appended.jzm") as reader:
            versions = reader.versions()
        self.assertEqual([v["version"] for v in versions], [1, 0])
        self.assertEqual([v["note"] for v in versions], [None, None])
        self.assertEqual([sum(t["rows"] for t in v["rows"]) for v in versions], [490, 400])


if __name__ == "__main__":
    unittest.main()
