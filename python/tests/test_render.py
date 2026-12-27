"""The browser-free core of rendering (jazmin._render), held to the same answers as the JavaScript library
(js/src/server.js, js/test/server.test.js): the value bridge, the template query and its sort, filter composition,
and the page-settings check. The Playwright orchestration and its end-to-end render test build on these.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import base64
import math
import unittest
from datetime import datetime, timezone
from decimal import Decimal
from pathlib import Path

import jazmin
from jazmin._render import (
    ORDERED,
    SORT_KEEP,
    _compare_values,
    check_page_settings,
    encode_value,
    normalize_pdf,
    template_query,
    within,
)

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"


class EncodeValue(unittest.TestCase):
    def test_passes_simple_values_and_none_through(self):
        self.assertIsNone(encode_value("int", None))
        self.assertIsNone(encode_value("string", None))
        self.assertIs(encode_value("bool", True), True)
        self.assertEqual(encode_value("string", "x"), "x")
        self.assertEqual(encode_value("json", {"a": [1, False]}), {"a": [1, False]})

    def test_int_crosses_as_a_number_within_the_js_safe_range_else_a_string(self):
        self.assertEqual(encode_value("int", 5), 5)
        self.assertEqual(encode_value("int", 9007199254740991), 9007199254740991)  # 2^53 - 1, the last safe value
        self.assertEqual(encode_value("int", -9007199254740991), -9007199254740991)
        self.assertEqual(encode_value("int", 9007199254740993), "9007199254740993")  # past 2^53: a string -> BigInt
        self.assertEqual(encode_value("int", -9007199254740992), "-9007199254740992")

    def test_float_crosses_finite_as_a_number_and_non_finite_as_the_js_text(self):
        self.assertEqual(encode_value("float", -39.75), -39.75)
        self.assertEqual(encode_value("float", math.inf), "Infinity")
        self.assertEqual(encode_value("float", -math.inf), "-Infinity")
        self.assertEqual(encode_value("float", math.nan), "NaN")

    def test_datetime_crosses_as_an_iso_utc_string_with_milliseconds_and_z(self):
        self.assertEqual(encode_value("datetime", datetime(2015, 1, 1, 7, 0, tzinfo=timezone.utc)), "2015-01-01T07:00:00.000Z")
        # A non-UTC moment is given in UTC, as Date.toISOString() gives it.
        from datetime import timedelta
        plus_two = timezone(timedelta(hours=2))
        self.assertEqual(encode_value("datetime", datetime(2015, 1, 1, 9, 0, 0, 123000, tzinfo=plus_two)), "2015-01-01T07:00:00.123Z")

    def test_decimal_crosses_as_its_canonical_text_and_binary_as_base64(self):
        self.assertEqual(encode_value("decimal", Decimal("1.01")), "1.01")
        self.assertEqual(encode_value("binary", b"\x01\x00\x07"), base64.b64encode(b"\x01\x00\x07").decode())


class CompareValues(unittest.TestCase):
    def test_nulls_sort_first(self):
        self.assertEqual(_compare_values("int", None, 5), -1)
        self.assertEqual(_compare_values("int", 5, None), 1)
        self.assertEqual(_compare_values("int", None, None), 0)

    def test_numbers_dates_and_decimals_sort_by_value(self):
        self.assertEqual(_compare_values("int", 2, 10), -1)
        self.assertEqual(_compare_values("decimal", Decimal("2"), Decimal("10")), -1)  # by value, not as text
        self.assertEqual(_compare_values("decimal", Decimal("2"), Decimal("1.5")), 1)
        self.assertEqual(_compare_values("datetime", datetime(2015, 1, 1, tzinfo=timezone.utc), datetime(2016, 1, 1, tzinfo=timezone.utc)), -1)

    def test_nan_sorts_after_numbers(self):
        self.assertEqual(_compare_values("float", math.nan, 1.0), 1)
        self.assertEqual(_compare_values("float", 1.0, math.nan), -1)
        self.assertEqual(_compare_values("float", math.nan, math.nan), 0)

    def test_strings_sort_by_utf16_code_unit_as_javascript_does(self):
        # U+FFFF is one code unit 0xFFFF; U+10000 is the surrogate pair 0xD800 0xDC00, so JavaScript sorts it BEFORE
        # U+FFFF (0xD800 < 0xFFFF) even though its code point is larger. A naive code-point compare would disagree.
        self.assertEqual(_compare_values("string", "\uffff", "\U00010000"), 1)
        self.assertEqual(_compare_values("string", "apple", "banana"), -1)


class Within(unittest.TestCase):
    def test_composes_a_scope_and_a_filter(self):
        self.assertIsNone(within(None, None))
        self.assertEqual(within(None, {"a": 1}), {"a": 1})
        self.assertEqual(within({"b": 2}, None), {"b": 2})
        self.assertEqual(within({"b": 2}, {"a": 1}), {"and": [{"b": 2}, {"a": 1}]})


class TemplateQuery(unittest.TestCase):
    def setUp(self):
        self.reader = jazmin.open(FIXTURES / "browser-plain.jzm")
        self.addCleanup(self.reader.close)

    def test_a_page_comes_back_at_the_default_limit(self):
        rows = template_query(self.reader, None)
        self.assertEqual(len(rows), 100)

    def test_select_narrows_the_columns(self):
        rows = template_query(self.reader, None, select=["id", "name"], limit=3)
        self.assertEqual([sorted(r) for r in rows], [["id", "name"]] * 3)

    def test_order_by_sorts_ascending_with_nulls_first(self):
        rows = template_query(self.reader, None, order_by="id", limit=50)
        ids = [r["id"] for r in rows]
        nulls = [i for i, v in enumerate(ids) if v is None]
        self.assertEqual(nulls, list(range(len(nulls))), "nulls lead")
        values = [v for v in ids if v is not None]
        self.assertEqual(values, sorted(values))

    def test_order_by_descending(self):
        asc = [r["id"] for r in template_query(self.reader, None, order_by="id", limit=10)]
        desc = [r["id"] for r in template_query(self.reader, None, order_by="-id", limit=10)]
        values = [v for v in desc if v is not None]
        self.assertEqual(values, sorted(values, reverse=True))
        self.assertNotEqual(asc, desc)

    def test_offset_and_limit_window_the_sorted_rows(self):
        full = [r["id"] for r in template_query(self.reader, None, order_by="id", limit=20)]
        window = [r["id"] for r in template_query(self.reader, None, order_by="id", offset=5, limit=5)]
        self.assertEqual(window, full[5:10])

    def test_reverse_without_order_by_reads_the_file_last_first(self):
        forward = [r["id"] for r in template_query(self.reader, None, limit=5)]
        backward = [r["id"] for r in template_query(self.reader, None, reverse=True, limit=5)]
        last_five = [r["id"] for r in self.reader.find(reverse=True, limit=5)]
        self.assertEqual(backward, last_five)
        self.assertNotEqual(forward, backward)

    def test_order_by_and_reverse_together_are_refused(self):
        with self.assertRaisesRegex(jazmin.JazminValidationError, "orderBy and reverse go separately"):
            template_query(self.reader, None, order_by="id", reverse=True)

    def test_order_by_an_unknown_or_unordered_column_is_refused(self):
        with self.assertRaisesRegex(jazmin.JazminValidationError, "unknown column 'nope'"):
            template_query(self.reader, None, order_by="nope")
        with self.assertRaisesRegex(jazmin.JazminValidationError, r"'blob' \(binary\) has no order"):
            template_query(self.reader, None, order_by="blob")
        self.assertNotIn("binary", ORDERED)
        self.assertNotIn("json", ORDERED)

    def test_a_sorted_query_past_the_cap_is_refused(self):
        with self.assertRaisesRegex(jazmin.JazminValidationError, f"reads the first {SORT_KEEP} rows"):
            template_query(self.reader, None, order_by="id", offset=SORT_KEEP, limit=1)


class NormalizePdf(unittest.TestCase):
    def test_a_full_valid_settings_object_comes_back_clean(self):
        settings = {
            "format": "A4",
            "landscape": True,
            "printBackground": False,
            "preferCSSPageSize": True,
            "scale": 1.5,
            "margin": {"top": "1cm", "right": "10mm", "bottom": "0.5in", "left": "0"},
        }
        self.assertEqual(normalize_pdf(settings), settings)

    def test_each_bad_setting_is_refused_in_its_own_words(self):
        bad = [
            (None, "must be an object"),
            ([], "must be an object"),
            ({"format": "A9"}, "format: 'A9' is not one of"),
            ({"landscape": "yes"}, "landscape must be true or false"),
            ({"scale": 0}, "scale must be a number from 0.1 to 2"),
            ({"scale": True}, "scale must be a number from 0.1 to 2"),  # a bool is not a number
            ({"margin": "x"}, "margin must be an object"),
            ({"margin": {"middle": "1cm"}}, "unknown side 'middle'"),
            ({"margin": {"top": "5"}}, "must be a length such as"),
            ({"nope": 1}, "unknown setting 'nope'"),
        ]
        for settings, message in bad:
            with self.subTest(settings=settings):
                with self.assertRaisesRegex(jazmin.JazminValidationError, message):
                    normalize_pdf(settings)

    def test_check_page_settings_uses_the_untrusted_label(self):
        with self.assertRaisesRegex(jazmin.JazminValidationError, "Page settings.format"):
            check_page_settings({"format": "A9"})
        self.assertEqual(check_page_settings({"format": "Letter"}), {"format": "Letter"})


if __name__ == "__main__":
    unittest.main()
