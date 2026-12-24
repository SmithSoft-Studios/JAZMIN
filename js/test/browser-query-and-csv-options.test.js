// The browser reader refuses the options the library refuses (TASKS H-102; spec 9.6 and 10.2): a CSV delimiter that is
// not one character or is a quote or a line end, a line end that is not CRLF, LF or CR, and a limit or an offset that
// is not a whole number from 0 up. What it takes, it writes as the library does.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { exportString, open, write } from '../src/index.js';
import '../browser/jazmin-browser.js';

const { JazminBrowser } = globalThis;
const ROWS = [{ id: 1, name: 'Ann' }, { id: 2, name: 'Bo,b' }, { id: 3, name: 'Cy \u{1F600}' }, { id: 4, name: 'Di' }, { id: 5, name: 'Ed' }];
const bytes = write(null, ROWS);
const refused = (words) => (error) => error?.name === 'JazminValidationError' && words.test(error.message);
const ONE = /The CSV delimiter is one character/;
const MEANING = /The CSV delimiter can't be a quote or a line end/;
const END = /The line end of CSV is "\\r\\n", "\\n" or "\\r"/;
const BOUND = (name) => new RegExp(`^${name} must be a whole number that is not negative$`);
const show = (value) => (typeof value === 'bigint' ? `${value}n` : typeof value === 'number' ? String(value) : JSON.stringify(value));

test('browser CSV: the delimiter and the line end follow the library', async () => {
  const browser = await JazminBrowser.open(bytes);
  const library = open(bytes);
  for (const [delimiter, words] of [['', ONE], [';;', ONE], ['\uD83D', ONE], ['a\u0301', ONE], [5, ONE], [0, ONE], [true, ONE], ['"', MEANING], ['\n', MEANING], ['\r', MEANING]]) {
    await assert.rejects(() => JazminBrowser.toCSV(browser, { delimiter }), refused(words), `delimiter ${show(delimiter)}`);
    await assert.rejects(() => JazminBrowser.exportBlob(browser, 'csv', { delimiter }), refused(words), `a Blob, delimiter ${show(delimiter)}`);
    assert.throws(() => exportString(library, 'csv', { delimiter }), refused(words), `the library, delimiter ${show(delimiter)}`);
  }
  for (const newline of ['x', '', '\n\r', '\r\n\r\n', '\u2028', 5, 0]) {
    await assert.rejects(() => JazminBrowser.toCSV(browser, { newline }), refused(END), `newline ${show(newline)}`);
    assert.throws(() => exportString(library, 'csv', { newline }), refused(END), `the library, newline ${show(newline)}`);
  }
  for (const options of [{}, { delimiter: null, newline: null }, { delimiter: undefined, newline: undefined }, { delimiter: ';' }, { delimiter: '\t', newline: '\n' }, { delimiter: '\u20ac', newline: '\r' }, { delimiter: '\u{1F600}' }]) {
    assert.equal(await JazminBrowser.toCSV(browser, options), exportString(library, 'csv', options), JSON.stringify(options));
  }
  assert.equal(await JazminBrowser.toCSV(browser, { delimiter: null, newline: null, limit: 1 }), 'id,name\r\n1,Ann\r\n');
  library.close();
});

test('browser queries: a limit or an offset that is not a whole number from 0 up is refused', async () => {
  const browser = await JazminBrowser.open(bytes);
  const drain = async (rows) => { for await (const _ of rows); }; // eslint-disable-line no-unused-vars
  const limits = [-1, -0.5, 1.5, NaN, -Infinity, '2', 2n, true, {}, [2]];
  for (const [name, values] of [['limit', limits], ['offset', [...limits, Infinity]]]) {
    for (const value of values) {
      const what = `${name} ${show(value)}`;
      const words = refused(BOUND(name));
      for (const more of [{}, { reverse: true }, { select: ['id'] }]) {
        const options = { [name]: value, ...more };
        await assert.rejects(() => browser.query(null, options), words, `query, ${what}, ${Object.keys(more)}`);
        await assert.rejects(() => browser.query({ id: -1 }, options), words, `query, where no row matches, ${what}`);
        await assert.rejects(() => drain(browser.find(null, options)), words, `find, ${what}, ${Object.keys(more)}`);
      }
      await assert.rejects(() => browser.columnArrays(null, { [name]: value }), words, `columnArrays, ${what}`);
      await assert.rejects(() => browser.explain(null, { analyze: true, [name]: value }), words, `explain, ${what}`);
      for (const format of ['toCSV', 'toJSON', 'toXML']) await assert.rejects(() => JazminBrowser[format](browser, { [name]: value }), words, `${format}, ${what}`);
      if (name === 'offset') await assert.rejects(() => browser.estimate(null, { offset: value }), words, `estimate, ${what}`);
    }
  }
});

test('browser queries: whole numbers from 0 up bound the rows, and one not given bounds nothing', async () => {
  const browser = await JazminBrowser.open(bytes);
  const ids = async (options) => (await browser.query(null, { total: false, ...options })).rows.map((row) => row.id);
  const all = [1, 2, 3, 4, 5];
  assert.deepEqual(await ids({ limit: 0 }), []);
  assert.deepEqual(await ids({ limit: 2 }), [1, 2]);
  assert.deepEqual(await ids({ limit: Number.MAX_SAFE_INTEGER }), all);
  assert.deepEqual(await ids({ limit: Infinity }), all);
  assert.deepEqual(await ids({ offset: 3 }), [4, 5]);
  assert.deepEqual(await ids({ offset: 99 }), []);
  assert.deepEqual(await ids({ offset: 1, limit: 2, reverse: true }), [4, 3]);
  for (const none of [undefined, null]) {
    assert.deepEqual(await ids({ limit: none, offset: none }), all, `query, ${none}`);
    const found = [];
    for await (const row of browser.find(null, { limit: none, offset: none })) found.push(row.id);
    assert.deepEqual(found, all, `find, ${none}`);
    assert.equal((await browser.columnArrays(null, { limit: none, offset: none })).rowCount, 5, `columnArrays, ${none}`);
    assert.equal((await browser.estimate(null, { offset: none })).rows, 5, `estimate, ${none}`);
    assert.equal((await JazminBrowser.toCSV(browser, { limit: none, offset: none })).split('\r\n').length, 7, `an export, ${none}`);
  }
  // A query's limit that is not given is its own default of 100 rows, as null too; find has none.
  const many = await JazminBrowser.open(write(null, Array.from({ length: 150 }, (_, id) => ({ id }))));
  for (const none of [undefined, null]) {
    assert.equal((await many.query(null, { limit: none })).rows.length, 100, `the default of query, ${none}`);
    let found = 0;
    for await (const row of many.find(null, { limit: none })) found += row.id >= 0 ? 1 : 0;
    assert.equal(found, 150, `find has no default, ${none}`);
  }
});
