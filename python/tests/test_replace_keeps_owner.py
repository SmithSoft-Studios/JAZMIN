"""A file that takes the place of another keeps its owner and its group, besides its permissions (TASKS H-108).

`update`, `compact`, `rotate_key` and a write over a file put a new version beside the file and move it into the
file's place (spec 11). The new file was given the old one's permissions and nothing more: the file then belonged to
whoever made the change, with that user's group, so its owner could lose a file that root or a member of its group
changed. Now the new file is given the owner and group of the file that was there first, and it is its writer's alone
while it is written. The core's own tests have the cases a test here cannot make (an owner that may not be given, an
extended access list). Mirrors js/test/replace-keeps-owner.test.js.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import os
import shutil
import stat
import tempfile
import unittest
from pathlib import Path

import jazmin

COLUMNS = [{"name": "id", "type": "int"}, {"name": "name", "type": "string"}]
WAS = [{"id": 1, "name": "Ann"}, {"id": 2, "name": "Bob"}]
POSIX = os.name != "nt"
ROOT = POSIX and os.geteuid() == 0  # only root gives a file to another owner


@unittest.skipUnless(POSIX, "owners and groups of this kind are Unix's")
class ReplaceKeepsOwnerTests(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="jazmin-keeps-"))
        self.addCleanup(shutil.rmtree, self.folder, True)
        self.path = self.folder / "people.jzm"

    def calls(self):
        """Each call that puts a new version in the file's place: its name, how the file is opened before and
        after it, the call, and the rows after it."""
        first, second = jazmin.generate_key(), jazmin.generate_key()
        more = WAS + [{"id": 7, "name": "Gus"}]
        return [
            ("write", {}, lambda: jazmin.write(self.path, COLUMNS, more), {}, 3),
            ("update", {}, lambda: jazmin.update(self.path, insert=[(7, "Gus")]), {}, 3),
            ("compact", {}, lambda: jazmin.compact(self.path), {}, 2),
            ("rotate_key", {"key": first}, lambda: jazmin.rotate_key(self.path, key=first, new_key=second), {"key": second}, 2),
        ]

    def each_call(self, owner, group, mode):
        for name, made_with, call, opened_with, rows in self.calls():
            with self.subTest(name):
                for other in os.listdir(self.folder):
                    os.remove(self.folder / other)
                jazmin.write(self.path, COLUMNS, WAS, **made_with)
                os.chown(self.path, owner, group)
                self.path.chmod(mode)
                number = self.path.stat().st_ino
                call()
                now = self.path.stat()
                self.assertEqual((now.st_uid, now.st_gid, stat.S_IMODE(now.st_mode)), (owner, group, mode))
                self.assertNotEqual(now.st_ino, number, "a new file took the place, in one step")
                with jazmin.open(self.path, **opened_with) as reader:
                    self.assertEqual(len(list(reader)), rows)
                self.assertEqual(os.listdir(self.folder), ["people.jzm"])

    @unittest.skipUnless(ROOT, "only root gives a file to another owner")
    def test_a_file_of_another_owner_and_group_keeps_both_when_root_puts_a_new_version_in_its_place(self):
        self.each_call(1234, 2345, 0o640)

    @unittest.skipIf(ROOT, "root is the case above")
    def test_a_file_of_ones_own_in_another_of_ones_groups_keeps_that_group(self):
        others = [group for group in os.getgroups() if group != os.getegid()]
        if not others:
            self.skipTest("this user is in one group only")
        self.each_call(os.geteuid(), others[0], 0o660)

    def test_the_file_beside_is_its_writers_alone_while_it_is_written(self):
        jazmin.write(self.path, COLUMNS, WAS)
        self.path.chmod(0o664)
        seen = []

        def look(*_):
            if not seen:
                # The file beside ends in .tmp; an update also has its lock file there, which holds no rows.
                seen.extend(stat.S_IMODE((self.folder / name).stat().st_mode) for name in os.listdir(self.folder) if name.endswith(".tmp"))

        def looking():
            for id in range(5000):
                yield {"id": id, "name": f"name {id}"}
            look()

        jazmin.write(self.path, COLUMNS, looking(), chunk_rows=1000)
        self.assertEqual(seen, [0o600], "a write: one file beside it, for its writer alone")
        self.assertEqual(stat.S_IMODE(self.path.stat().st_mode), 0o664)
        seen.clear()
        jazmin.update(self.path, insert=[(n, f"more {n}") for n in range(6000, 9000)], progress=look)
        self.assertEqual(seen, [0o600], "an update: one file beside it, for its writer alone")
        self.assertEqual(stat.S_IMODE(self.path.stat().st_mode), 0o664)
        with jazmin.open(self.path) as reader:
            self.assertEqual(len(list(reader)), 8000)
        self.assertEqual(os.listdir(self.folder), ["people.jzm"])


if __name__ == "__main__":
    unittest.main()
