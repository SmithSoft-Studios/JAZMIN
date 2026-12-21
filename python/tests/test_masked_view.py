"""Each masked column as one column, as viewers show it: `Reader.masked_view`, `find` and `rows` with
`masked="merge"`, and `to_csv`, which writes it so unless asked for the columns as stored.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import os
import tempfile
import unittest
from datetime import datetime, timezone

import jazmin

DOTS = "••••"
LATER = {"id": {"gte": 3}}
COLUMNS = [
    {"name": "id", "type": "int"},
    {"name": "card", "type": "string", "mask": {"lock": "cards", "show": {"last": 2}}},
    {"name": "paid", "type": "float", "mask": {"lock": "pay", "rows": LATER}},
    {"name": "day", "type": "datetime", "mask": {"lock": "pay", "rows": LATER}},
    {"name": "note", "type": "string"},
]


def day(number):
    return datetime(1970, 1, number, tzinfo=timezone.utc)


ROWS = [
    {"id": 1, "card": "4000-1234", "paid": 10.5, "day": day(2), "note": "a"},
    {"id": 2, "card": "5500-0022", "paid": 1.0, "day": day(3), "note": "b"},
    {"id": 3, "card": "6011-0033", "paid": 99.25, "day": day(4), "note": "c"},
    {"id": 4, "card": "3400-0044", "paid": None, "day": None, "note": "d"},
]


class MaskedView(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.path = os.path.join(self.folder.name, "payments.jzm")
        self.owner = jazmin.generate_key()
        self.bob, self.erin = jazmin.generate_access_key(self.owner), jazmin.generate_access_key(self.owner)
        access = {"grants": [{"key": self.bob, "columns": ["*", "mask.card", "mask.paid", "mask.day"]}, {"key": self.erin, "columns": ["*"]}]}
        locks = [{"id": "cards", "password": "open the cards", "iterations": 1000}, {"id": "pay", "password": "open the pay", "iterations": 1000}]
        jazmin.write(self.path, COLUMNS, ROWS, key=self.owner, access=access, locks=locks)

    def open(self, key):
        reader = jazmin.open(self.path, key=key, access_state=False)
        self.addCleanup(reader.close)
        return reader

    def test_rows_with_each_masked_column_as_one(self):
        reader = self.open(self.bob)
        view = reader.masked_view()
        self.assertEqual([(c["name"], c["type"]) for c in view["columns"]], [("id", "int"), ("card", "string"), ("paid", "string"), ("day", "string"), ("note", "string")])
        self.assertEqual(view["select"], ["id", "card_shown", "paid_unmasked", "day_unmasked", "note"])
        rows = reader.rows(masked="merge")
        self.assertEqual(rows.columns, ["id", "card", "paid", "day", "note"])
        self.assertEqual(
            [list(row.values()) for row in rows],
            [
                [1, "••••34", "10.5", "1970-01-02T00:00:00.000Z", "a"],
                [2, "••••22", "1", "1970-01-03T00:00:00.000Z", "b"],
                [3, "••••33", DOTS, DOTS, "c"],
                [4, "••••44", DOTS, DOTS, "d"],
            ],
        )
        # As stored, which is what rows and find give unless asked.
        self.assertEqual(list(reader.rows(limit=1))[0], {"id": 1, "note": "a", "card_shown": "••••34", "paid_unmasked": 10.5, "day_unmasked": day(2)})
        self.assertEqual(list(reader.find({"id": 1}, masked="raw")), list(reader.find({"id": 1})))
        # The columns asked for, in that order, and the rows of the query: a filter names stored columns.
        found = reader.find({"id": {"gte": 2}}, select=["note", "paid", "id"], reverse=True, offset=1, limit=2, masked="merge")
        self.assertEqual([list(row.items()) for row in found], [[("note", "c"), ("paid", DOTS), ("id", 3)], [("note", "b"), ("paid", "1"), ("id", 2)]])
        self.assertEqual(reader.masked_view(["note", "paid", "id"])["select"], ["note", "paid_unmasked", "id"])

        # One lock opened: its columns give their values; the other still shows.
        reader.unlock("pay", password="open the pay")
        self.assertEqual([c["type"] for c in reader.masked_view()["columns"]], ["int", "string", "float", "datetime", "string"])
        rows = list(reader.find(masked="merge"))
        self.assertEqual([(row["card"], row["paid"], row["day"]) for row in rows], [("••••34", 10.5, day(2)), ("••••22", 1.0, day(3)), ("••••33", 99.25, day(4)), ("••••44", None, None)])
        hidden = list(reader.find(masked="merge", reveal_masked=False))
        self.assertEqual([row["paid"] for row in hidden], ["10.5", "1", DOTS, None])
        some = list(reader.rows(masked="merge", reveal_masked=["day", "card"], select=["card", "paid", "day"]))
        self.assertEqual(some[2], {"card": "••••33", "paid": DOTS, "day": day(4)})
        self.assertEqual([c["type"] for c in reader.masked_view(reveal=["day"])["columns"]], ["int", "string", "string", "datetime", "string"])
        self.assertEqual([c["type"] for c in reader.masked_view(None, False)["columns"]], ["int", "string", "string", "string", "string"])

        # The owner reads every column.
        owner = self.open(self.owner)
        self.assertEqual(list(owner.find({"id": 3}, masked="merge")), [ROWS[2]])
        self.assertEqual(list(owner.find({"id": 3}, masked="merge", reveal_masked=False)), [{"id": 3, "card": "••••33", "paid": DOTS, "day": DOTS, "note": "c"}])

    def test_a_table_with_no_masked_column_is_as_it_is(self):
        reader = self.open(self.erin)
        self.assertIsNone(reader.masked_view())
        self.assertIsNone(reader.masked_view(["id"], False))
        self.assertEqual(list(reader.rows(masked="merge")), list(reader.rows()))
        self.assertEqual(list(reader.find({"id": 2}, select=["note", "id"], masked="merge")), [{"note": "b", "id": 2}])
        self.assertEqual(reader.to_csv(newline="\n"), reader.to_csv(newline="\n", masked="raw"))

    def test_csv_has_each_masked_column_as_one(self):
        reader = self.open(self.bob)
        merged = "id,card,paid,day,note\n1,••••34,10.5,1970-01-02T00:00:00.000Z,a\n2,••••22,1,1970-01-03T00:00:00.000Z,b\n3,••••33,••••,••••,c\n4,••••44,••••,••••,d\n"
        self.assertEqual(reader.to_csv(newline="\n"), merged)
        self.assertEqual(reader.to_csv(newline="\n", masked="merge"), merged)
        stored = reader.to_csv(newline="\n", masked="raw")
        self.assertEqual(stored.splitlines()[0], "id,note,card_shown,paid_unmasked,day_unmasked")
        path = os.path.join(self.folder.name, "out.csv")
        self.assertEqual(reader.to_csv(path, newline="\n"), 4)
        with open(path, encoding="utf-8") as written:
            self.assertEqual(written.read(), merged)
        reader.unlock("pay", password="open the pay")
        options = {"select": ["paid", "id"], "filter": {"note": {"in": ["b", "c"]}}, "newline": "\n"}
        self.assertEqual(reader.to_csv(**options), "paid,id\n1,2\n99.25,3\n")
        self.assertEqual(reader.to_csv(**options, reveal_masked=False), "paid,id\n1,2\n••••,3\n")
        self.assertEqual(reader.to_csv(**options, reveal_masked=["card"]), "paid,id\n1,2\n••••,3\n")

    def test_what_is_refused(self):
        reader = self.open(self.bob)
        for call in (
            lambda: reader.rows(masked="merged"),
            lambda: reader.find(masked=""),
            lambda: reader.to_csv(masked="both"),
            lambda: reader.masked_view(["id", "nope"]),
            lambda: reader.masked_view(["card_shown"]),
            lambda: reader.find(select=["paid_unmasked"], masked="merge"),
            lambda: reader.to_csv(select=["card_shown"]),
        ):
            with self.assertRaises(jazmin.JazminValidationError):
                call()
        for call in (
            lambda: reader.rows(masked="merge", reveal_masked="card"),
            lambda: reader.find(masked="merge", reveal_masked=3),
            lambda: reader.masked_view(None, "all"),
            lambda: reader.to_csv(reveal_masked=[1]),
        ):
            with self.assertRaises(TypeError):
                call()
        # As stored, a shown column is a column like any other.
        self.assertEqual(reader.to_csv(select=["card_shown"], limit=1, newline="\n", masked="raw"), "card_shown\n••••34\n")


if __name__ == "__main__":
    unittest.main()
