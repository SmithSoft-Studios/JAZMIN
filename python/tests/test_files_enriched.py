"""A stored file's per-group actions and page (spec 6.8), surfaced through the Python binding: parity with the
JavaScript and .NET libraries, which already write these format-1.7 fields. No format change.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import json
import os
import shutil
import tempfile
import unittest
from pathlib import Path

import jazmin

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
SECRETS = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))  # made up, and published on purpose

COLUMNS = [{"name": "id", "type": "int"}, {"name": "country", "type": "string"}]
ROWS = [{"id": i, "country": ["ZA", "BW", "NA"][i % 3]} for i in range(30)]


def file_by_path(reader, path):
    return next(f for f in reader.files if f["path"] == path)


class AuthorAndRead(unittest.TestCase):
    """A shared file with a file's per-group actions and a page, written and read back from Python."""

    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="jazmin-enriched-")
        self.addCleanup(shutil.rmtree, self.dir, True)
        self.path = os.path.join(self.dir, "enriched.jzm")
        self.owner = jazmin.generate_key()
        self.multi = jazmin.generate_access_key(self.owner)  # sees report.html through ZA (its partition) and template
        self.lonely = jazmin.generate_access_key(self.owner)  # sees neither ZA nor template
        jazmin.write(
            self.path, COLUMNS, ROWS, key=self.owner,
            access={
                "partition_by": "country",
                "grants": [
                    {"key": self.multi, "rows": ["ZA"], "columns": ["*"], "files": ["template"]},
                    {"key": self.lonely, "rows": ["BW", "NA"], "columns": ["*"]},
                ],
            },
            files=[
                {"path": "index.html", "content": b"<h1>Enriched</h1>"},
                {
                    "path": "report.html",
                    "content": b"<h1>Report</h1>",
                    "groups": ["ZA", "template"],
                    "group_actions": {"ZA": {"print": False, "pdf": False}, "template": {"print": True}},
                    "page": {"title": "Report", "order": 2},
                },
            ],
            package={"entry": "index.html", "title": "Enriched"},
        )

    def test_the_owner_reads_groups_group_actions_and_page(self):
        with jazmin.open(self.path, key=self.owner, access_state=False) as owner:
            report = file_by_path(owner, "report.html")
            self.assertEqual(report["groups"], ["ZA", "template"])
            self.assertEqual(report["group_actions"], {"ZA": {"print": False, "pdf": False}, "template": {"print": True}})
            self.assertEqual(report["page"], {"title": "Report", "order": 2})
            # Seen through both groups, the owner may do what either allows: print (template) and pdf (left out by one).
            self.assertEqual(report["actions"], {"print": True})
            # A plain file carries no groups-only enrichment.
            index = file_by_path(owner, "index.html")
            self.assertEqual(index["groups"], ["*"])
            self.assertNotIn("group_actions", index)
            self.assertNotIn("page", index)

    def test_a_multi_group_access_key_gets_the_union_and_the_page_but_not_the_owners_view(self):
        with jazmin.open(self.path, key=self.multi, access_state=False) as multi:
            report = file_by_path(multi, "report.html")
            self.assertEqual(report["actions"], {"print": True})
            self.assertEqual(report["page"], {"title": "Report", "order": 2})
            self.assertNotIn("group_actions", report)  # only the owner sees each group's actions
            self.assertNotIn("groups", report)  # an access key is not told the groups
        # A key that sees neither ZA nor template does not see the file at all.
        with jazmin.open(self.path, key=self.lonely, access_state=False) as lonely:
            self.assertTrue(all(f["path"] != "report.html" for f in lonely.files))

    def test_group_actions_or_a_page_on_a_file_that_is_not_shared_is_refused(self):
        plain = os.path.join(self.dir, "plain.jzm")
        with self.assertRaises(jazmin.JazminValidationError) as raised:
            jazmin.write(
                plain, COLUMNS, ROWS,
                files=[{"path": "a.html", "content": b"x", "group_actions": {"*": {"print": False}}}],
            )
        self.assertIn("access-controlled", str(raised.exception))
        with self.assertRaises(jazmin.JazminValidationError):
            jazmin.write(
                plain, COLUMNS, ROWS,
                files=[{"path": "a.html", "content": b"x", "page": {"title": "Nope"}}],
            )


class Interop(unittest.TestCase):
    """The cross-library fixtures the Rust core and JavaScript wrote (spec 6.8): Python reads both the same way."""

    def _assert_enriched(self, fixture):
        path = FIXTURES / fixture
        with jazmin.open(path, key=SECRETS["key"], access_state=False) as owner:
            report = file_by_path(owner, "report.html")
            self.assertEqual(report["groups"], ["ZA", "template"])
            self.assertEqual(report["group_actions"], {"ZA": {"print": False, "pdf": False}, "template": {"print": True}})
            self.assertEqual(report["page"], {"title": "Report", "order": 2})
            self.assertEqual(report["actions"], {"print": True})  # through both groups: what either allows
        with jazmin.open(path, key=SECRETS["bob"], access_state=False) as bob:
            report = file_by_path(bob, "report.html")
            self.assertEqual(report["actions"], {"print": True})
            self.assertEqual(report["page"], {"title": "Report", "order": 2})
            self.assertNotIn("group_actions", report)  # only the owner sees each group's actions
            self.assertNotIn("groups", report)  # an access key is not told the groups

    def test_the_core_written_fixture(self):
        self._assert_enriched("rust-files-enriched.jzm")

    def test_the_reference_written_fixture(self):
        self._assert_enriched("js-files-enriched.jzm")


if __name__ == "__main__":
    unittest.main()
