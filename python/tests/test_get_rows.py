"""`get_rows` is a convenience over `to_arrow_ipc(offset=start, limit=count)`: a positioned window of live rows as
one Arrow IPC stream, matching the other bindings (core `arrow_rows`, C `jazmin_get_rows`, .NET `GetRows`, Java
`getRows`). It adds no new read behaviour, so it must give exactly the bytes of the query it stands for, and the
window is logical (live rows), so deleted rows are not counted and not given.

    python -m unittest discover -s tests        (in python/, with the package installed)
"""

import io
import tempfile
import unittest
from pathlib import Path

import jazmin

COLUMNS = [{"name": "id", "type": "int", "nullable": False}, {"name": "name", "type": "string"}]
ROWS = [{"id": i, "name": f"name {i}"} for i in range(1, 11)]


def arrow_ids(stream):
    """The `id` column of an Arrow IPC stream, as a list; skips the test when pyarrow is not installed."""
    try:
        import pyarrow.ipc
    except ImportError:
        raise unittest.SkipTest("reading the Arrow stream back needs pyarrow")
    table = pyarrow.ipc.open_stream(io.BytesIO(stream)).read_all()
    return table.column("id").to_pylist()


class GetRows(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.file = Path(self.folder.name) / "rows.jzm"
        jazmin.write(self.file, COLUMNS, ROWS)

    def test_byte_equals_to_arrow_ipc_across_windows_and_edges(self):
        with jazmin.open(self.file) as reader:
            windows = [
                (0, 10),  # the whole table
                (0, 3),  # the first page
                (3, 4),  # a middle window
                (8, 2),  # up to the end
                (0, 0),  # count 0: an empty stream
                (5, 0),  # count 0 away from the start
                (10, 5),  # start at the end
                (99, 5),  # start past the end
                (7, 100),  # overrun clamped to the live rows from start on
            ]
            for start, count in windows:
                with self.subTest(start=start, count=count):
                    self.assertEqual(
                        reader.get_rows(start=start, count=count),
                        reader.to_arrow_ipc(offset=start, limit=count),
                    )

    def test_start_and_count_are_keyword_only(self):
        with jazmin.open(self.file) as reader:
            with self.assertRaises(TypeError):
                reader.get_rows(0, 3)

    def test_a_negative_start_or_count_is_refused(self):
        with jazmin.open(self.file) as reader:
            with self.assertRaises(jazmin.JazminValidationError) as refused:
                reader.get_rows(start=-1, count=3)
            self.assertEqual(str(refused.exception), "offset must be a whole number that is not negative")
            with self.assertRaises(jazmin.JazminValidationError) as refused:
                reader.get_rows(start=0, count=-1)
            self.assertEqual(str(refused.exception), "limit must be a whole number that is not negative")

    def test_the_window_is_live_rows_and_skips_deletions(self):
        # Delete the odd ids: the five live rows are 2, 4, 6, 8, 10, in that order.
        jazmin.update(self.file, delete={"id": {"in": [1, 3, 5, 7, 9]}})
        with jazmin.open(self.file) as reader:
            self.assertEqual(reader.count(), 5)
            # get_rows counts live rows, as the query offset/limit do: the window is the live rows, not the stored.
            self.assertEqual(
                reader.get_rows(start=0, count=5),
                reader.to_arrow_ipc(offset=0, limit=5),
            )
            # The window is the live rows, in live-row order, with the deleted (odd) ids skipped - exactly as a
            # query's offset/limit skip them. `get_rows` is this logical read, unlike `get`, which is stored-index.
            self.assertEqual(arrow_ids(reader.get_rows(start=0, count=10)), [2, 4, 6, 8, 10])
            self.assertEqual(arrow_ids(reader.get_rows(start=1, count=2)), [4, 6])
            self.assertEqual(arrow_ids(reader.get_rows(start=4, count=10)), [10])


if __name__ == "__main__":
    unittest.main()
