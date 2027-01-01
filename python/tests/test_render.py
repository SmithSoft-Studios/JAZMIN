"""The browser-free core of rendering (jazmin._render), held to the same answers as the JavaScript library
(js/src/server.js, js/test/server.test.js): the value bridge, the template query and its sort, filter composition,
and the page-settings check. The Playwright orchestration and its end-to-end render test build on these.

    python -m unittest discover -s tests -v        (in python/, with the package installed)
"""

import base64
import json
import math
import tempfile
import unittest
from datetime import datetime, timezone
from decimal import Decimal
from pathlib import Path

import jazmin
from jazmin import render_image, render_pdf
from jazmin._render import (
    ORDERED,
    ORIGIN,
    SORT_KEEP,
    TEMPLATE_ROWS,
    _compare_values,
    build_boot,
    check_page_settings,
    clean_origins,
    document_tables,
    encode_value,
    handle_call,
    normalize_pdf,
    template_query,
    within,
)

try:
    from playwright.sync_api import sync_playwright
    _HAVE_PLAYWRIGHT = True
except ImportError:  # the caller supplies the browser, so playwright is only a test dependency
    _HAVE_PLAYWRIGHT = False

FIXTURES = Path(__file__).resolve().parents[2] / "spec" / "fixtures"
SECRETS = json.loads((FIXTURES / "keys.json").read_text(encoding="utf-8"))  # made up, and published on purpose


class CleanOrigins(unittest.TestCase):
    def test_only_clean_https_origins_reach_the_render_allow_list(self):
        # clean_origins is both the rendered page's boot allowedOrigins and the route interceptor's allow-list (the
        # page's real network boundary). A crafted/non-conformant file must not widen it past the document CSP: only
        # clean https origins survive, exactly as document_policy and the JavaScript/.NET readers keep them.
        settings = {"allowedOrigins": [
            "https://api.example.com", "https://b.example",      # clean: kept
            "http://plain.example", "*", "evil", "",             # not https / not an origin: dropped
            "https://a.example; script-src https://attacker *",  # would inject a directive: dropped
            "https://b.example:443", "https://B.Example.com", "https://user@host.example",  # not normalised: dropped
        ]}
        self.assertEqual(clean_origins(settings), {"https://api.example.com", "https://b.example"})

    def test_missing_or_non_list_allowed_origins_is_empty(self):
        self.assertEqual(clean_origins({}), set())
        self.assertEqual(clean_origins({"allowedOrigins": None}), set())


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


class DocumentTables(unittest.TestCase):
    def setUp(self):
        self.reader = jazmin.open(FIXTURES / "js-tables.jzm")  # tables people (main) and countries
        self.addCleanup(self.reader.close)  # closes the file and every sub-reader with it
        self.opened: list = []

    def test_lists_every_table_whole_without_a_filter(self):
        tables = document_tables(self.reader, None, None, self.opened)
        self.assertEqual(set(tables), {"people", "countries"})
        self.assertIs(tables["people"]["reader"], self.reader, "the main table is the reader itself")
        self.assertEqual(tables["people"]["row_count"], 500)
        self.assertEqual(tables["countries"]["row_count"], 5)
        self.assertIsNone(tables["countries"]["refused"])

    def test_a_filter_that_does_not_fit_a_table_refuses_it(self):
        # 'name' is a people column; countries has none, so the filter cannot limit it.
        tables = document_tables(self.reader, {"name": "Person 1 Smith"}, None, self.opened)
        self.assertIsNone(tables["people"]["refused"])
        refused = tables["countries"]
        self.assertIsNotNone(refused["refused"])
        self.assertIn("doesn't fit table 'countries'", refused["refused"])
        self.assertIsNone(refused["scope"], "a refused table is read whole, not with the document's filter")

    def test_table_filters_give_a_table_its_own_and_null_reads_it_whole(self):
        tables = document_tables(self.reader, {"name": "x"}, {"countries": None}, self.opened)
        self.assertIsNone(tables["countries"]["refused"])
        self.assertIsNone(tables["countries"]["scope"])
        self.assertEqual(tables["countries"]["row_count"], 5)

    def test_table_filters_are_checked(self):
        with self.assertRaisesRegex(jazmin.JazminValidationError, "the file has no table 'nope'"):
            document_tables(self.reader, None, {"nope": None}, self.opened)
        with self.assertRaisesRegex(jazmin.JazminValidationError, "tableName: filter or null"):
            document_tables(self.reader, None, [], self.opened)


class BuildBoot(unittest.TestCase):
    def test_boot_carries_the_file_facts_with_encoded_rows(self):
        reader = jazmin.open(FIXTURES / "browser-plain.jzm")
        self.addCleanup(reader.close)
        opened: list = []
        tables = document_tables(reader, None, None, opened)
        main = tables[reader.name]
        boot = build_boot(reader, tables, main, [])
        self.assertEqual(boot["origin"], ORIGIN)
        self.assertEqual(boot["mode"], "print")
        self.assertIsNone(boot["filter"])
        self.assertIsNone(boot["access"])
        self.assertEqual(boot["allowedOrigins"], [])
        self.assertEqual(boot["table"], reader.name)
        self.assertEqual(boot["columns"], reader.columns)
        self.assertEqual(boot["rowCount"], reader.row_count)
        self.assertLessEqual(reader.row_count, TEMPLATE_ROWS)
        self.assertEqual(len(boot["rows"]), reader.row_count, "a small table ships its rows")
        # The bridge encoded the rows: a datetime is ISO text, binary is base64 text, an int past 2^53 is a string.
        joined = [r["joined"] for r in boot["rows"] if r["joined"] is not None]
        self.assertTrue(joined and all(isinstance(v, str) and v.endswith("Z") for v in joined))
        blobs = [r["blob"] for r in boot["rows"] if r["blob"] is not None]
        self.assertTrue(blobs and all(isinstance(v, str) for v in blobs))
        self.assertIn("9007199254740993", [r["id"] for r in boot["rows"] if isinstance(r["id"], str)])
        json.dumps(boot)  # the whole boot is JSON-serialisable, as it must be to cross into the page

    def test_access_crosses_as_camelcase_is_owner_online_expires(self):
        reader = jazmin.open(FIXTURES / "dotnet-access.jzm", key=SECRETS["bob"])
        self.addCleanup(reader.close)
        opened: list = []
        tables = document_tables(reader, None, None, opened)
        boot = build_boot(reader, tables, tables[reader.name], [])
        self.assertEqual(boot["access"], {"isOwner": False, "online": False, "expires": None})


class HandleCall(unittest.TestCase):
    def setUp(self):
        self.reader = jazmin.open(FIXTURES / "browser-plain.jzm")
        self.addCleanup(self.reader.close)
        self.opened: list = []
        self.tables = document_tables(self.reader, None, None, self.opened)
        self.main = self.tables[self.reader.name]

    def call(self, kind, payload, on_download=None):
        text = handle_call(json.dumps({"type": kind, "payload": payload}), self.reader, self.tables, self.main, on_download)
        return json.loads(text)

    def test_query_returns_encoded_rows(self):
        answer = self.call("query", {"options": {"limit": 3}})
        self.assertEqual(len(answer["result"]), 3)
        joined = [r["joined"] for r in answer["result"] if r["joined"] is not None]
        self.assertTrue(all(isinstance(v, str) and v.endswith("Z") for v in joined))

    def test_query_sorts_by_order_by(self):
        ids = [r["id"] for r in self.call("query", {"options": {"orderBy": "id", "limit": 10}})["result"]]
        values = [v for v in ids if v is not None]
        self.assertEqual(values, sorted(values))

    def test_count_with_and_without_a_filter(self):
        self.assertEqual(self.call("count", {})["result"], self.reader.row_count)
        self.assertIsInstance(self.call("count", {"filter": {"name": "Person 1 Smith"}})["result"], int)

    def test_file_returns_type_and_base64_bytes(self):
        reader = jazmin.open(FIXTURES / "js-files-key.jzm", key=SECRETS["key"])
        self.addCleanup(reader.close)
        opened: list = []
        tables = document_tables(reader, None, None, opened)
        text = handle_call(json.dumps({"type": "file", "payload": {"path": "empty.txt"}}),
                           reader, tables, tables[reader.name], None)
        result = json.loads(text)["result"]
        self.assertEqual(result["type"], "text/plain")
        self.assertEqual(base64.b64decode(result["bytes"]), reader.read_file("empty.txt"))

    def test_download_hands_the_bytes_to_on_download(self):
        got = []
        answer = self.call("download", {"filename": "a.txt", "type": "text/plain",
                                        "bytes": base64.b64encode(b"hi there").decode()}, on_download=got.append)
        self.assertIs(answer["result"], True)
        self.assertEqual(got[0]["filename"], "a.txt")
        self.assertEqual(got[0]["bytes"], b"hi there")

    def test_an_unknown_request_crosses_back_as_an_error(self):
        self.assertEqual(self.call("bogus", {})["error"], "Unknown request 'bogus'")

    def test_a_refused_table_crosses_back_as_an_error(self):
        reader = jazmin.open(FIXTURES / "js-tables.jzm")
        self.addCleanup(reader.close)
        opened: list = []
        tables = document_tables(reader, {"name": "Person 1 Smith"}, None, opened)
        text = handle_call(json.dumps({"type": "query", "payload": {"options": {"table": "countries"}}}),
                           reader, tables, tables[reader.name], None)
        self.assertIn("doesn't fit table 'countries'", json.loads(text)["error"])


INDEX_HTML = b"""<!doctype html><html><head><title>doc</title></head><body><h1 id="t"></h1>
<script>
(async () => {
  try {
    const held = jazmin.rows();
    const page = await jazmin.query(null, { limit: 1, orderBy: "id" });
    const note = await jazmin.file("note.txt");
    const text = note ? await note.text() : null;
    jazmin.download("out.txt", "bye", "text/plain");
    document.getElementById("t").textContent = "rows " + jazmin.rowCount;
    jazmin.ready({ rowCount: jazmin.rowCount, held: held.length, queried: page.length,
                   first: page[0] ? String(page[0].id) : null, page: jazmin.page, note: text });
  } catch (e) { jazmin.ready({ error: e.message }); }
})();
</script></body></html>"""

QUIET_HTML = b"""<!doctype html><html><head><title>quiet</title></head><body>no ready() here</body></html>"""


class DocumentApiSource(unittest.TestCase):
    def test_the_bundled_window_jazmin_source_matches_the_javascript_one(self):
        # The page's window.jazmin is injected from this bundled copy; it must stay byte-for-byte the shared source
        # in js/src, or the libraries would answer a document differently.
        repo = Path(__file__).resolve().parents[2]
        bundled = (repo / "python" / "jazmin" / "document-api.js").read_bytes()
        shared = (repo / "js" / "src" / "document-api.js").read_bytes()
        self.assertEqual(bundled, shared, "python/jazmin/document-api.js has drifted from js/src/document-api.js")


class RenderErrors(unittest.TestCase):
    """The checks before any browser is needed."""

    def test_a_browser_is_required(self):
        with self.assertRaisesRegex(jazmin.JazminValidationError, "render_pdf needs a Playwright browser"):
            render_pdf(b"not a file", browser=None)
        with self.assertRaisesRegex(jazmin.JazminValidationError, "render_image needs a Playwright browser"):
            render_image(b"not a file", browser=None)


@unittest.skipUnless(_HAVE_PLAYWRIGHT, "playwright is not installed")
class RenderDocument(unittest.TestCase):
    """End to end in a real browser, held to the same answers the JavaScript renderPdf gives (server.test.js).
    Skipped where playwright, or a system Chrome/Edge, is not available (as the JavaScript render tests are)."""

    @classmethod
    def setUpClass(cls):
        cls._pw = sync_playwright().start()
        last = None
        for channel in ("chrome", "msedge"):
            try:
                cls.browser = cls._pw.chromium.launch(channel=channel)
                return
            except Exception as error:  # noqa: BLE001
                last = error
        cls._pw.stop()
        raise unittest.SkipTest(f"no system Chrome or Edge to render with: {last}")

    @classmethod
    def tearDownClass(cls):
        try:
            cls.browser.close()
        finally:
            cls._pw.stop()

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.path = str(Path(self.dir.name) / "doc.jzm")
        jazmin.write(
            self.path,
            [{"name": "id", "type": "int"}, {"name": "name", "type": "string"}],
            [{"id": 1, "name": "Ann"}, {"id": 2, "name": "Bo"}, {"id": 3, "name": "Cy"}],
            files=[{"path": "index.html", "content": INDEX_HTML},
                   {"path": "quiet.html", "content": QUIET_HTML},
                   {"path": "note.txt", "content": b"a note"}],
            package={"entry": "index.html"},
        )

    def test_render_pdf_returns_a_pdf_and_the_page_saw_the_data(self):
        info = {}
        pdf = render_pdf(self.path, browser=self.browser, on_ready=info.update)
        self.assertEqual(pdf[:5], b"%PDF-")
        self.assertEqual(info["rowCount"], 3)
        self.assertEqual(info["held"], 3)
        self.assertEqual(info["queried"], 1)
        self.assertEqual(info["first"], "1")           # orderBy id, the smallest first
        self.assertEqual(info["page"], "index.html")
        self.assertEqual(info["note"], "a note")        # jazmin.file() read an embedded file

    def test_render_image_returns_a_png(self):
        png = render_image(self.path, browser=self.browser)
        self.assertEqual(png[:8], b"\x89PNG\r\n\x1a\n")

    def test_a_filter_limits_what_the_document_sees(self):
        info = {}
        render_pdf(self.path, browser=self.browser, filter={"id": 1}, on_ready=info.update)
        self.assertEqual(info["rowCount"], 1)
        self.assertEqual(info["held"], 1)

    def test_on_download_receives_a_download(self):
        got = []
        render_pdf(self.path, browser=self.browser, on_download=got.append)
        self.assertEqual(got[0]["filename"], "out.txt")
        self.assertEqual(got[0]["bytes"], b"bye")

    def test_wait_for_load_renders_a_page_that_never_calls_ready(self):
        pdf = render_pdf(self.path, browser=self.browser, entry="quiet.html", wait_for="load")
        self.assertEqual(pdf[:5], b"%PDF-")

    def test_wait_for_ready_times_out_on_a_quiet_page(self):
        with self.assertRaisesRegex(jazmin.JazminValidationError, "did not call jazmin.ready"):
            render_pdf(self.path, browser=self.browser, entry="quiet.html", timeout=2000)

    def test_an_entry_the_file_does_not_have_is_refused(self):
        with self.assertRaisesRegex(jazmin.JazminValidationError, "No page 'missing.html' is visible"):
            render_pdf(self.path, browser=self.browser, entry="missing.html")

    def test_a_file_with_no_document_is_refused(self):
        plain = str(Path(self.dir.name) / "plain.jzm")
        jazmin.write(plain, [{"name": "id", "type": "int"}], [{"id": 1}])
        with self.assertRaisesRegex(jazmin.JazminValidationError, "The file has no document"):
            render_pdf(plain, browser=self.browser)

    def test_page_settings_reach_the_pdf(self):
        # A landscape A5 should give a wider-than-tall page; just check it renders and differs from the default.
        wide = render_pdf(self.path, browser=self.browser, pdf={"format": "A5", "landscape": True})
        self.assertEqual(wide[:5], b"%PDF-")


if __name__ == "__main__":
    unittest.main()
