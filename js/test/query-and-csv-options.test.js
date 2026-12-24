// Options of a query and of CSV that have no meaning are refused (TASKS H-102; spec 9.6 and 10.2). Before, the
// JavaScript library took them: a delimiter of no character, of two, of a quote or of a line end, and any text as the
// line end, made text that no CSV reader takes back; a negative limit gave no rows and a negative offset was read as
// none, with no error.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import {
  JazminValidationError, exportFile, exportString, fromCSV, importCSVFile, open, parseCsv, readCsvRecords, toCSV, toJSON, toXML, write,
} from '../src/index.js';

const ROWS = [{ id: 1, name: 'Ann' }, { id: 2, name: 'Bo,b' }, { id: 3, name: 'Cy' }, { id: 4, name: 'Di' }, { id: 5, name: 'Ed' }];
const ONE = /The CSV delimiter is one character/;
const MEANING = /The CSV delimiter can't be a quote or a line end/;
const END = /The line end of CSV is "\\r\\n", "\\n" or "\\r"/;
// Each: what is given as the delimiter, and what the refusal says.
const NO_DELIMITER = [
  ['', ONE], [';;', ONE], [', ', ONE], ['\uD83D', ONE], ['\uDE00', ONE], ['\u{1F600}\u{1F600}', ONE], ['a\u0301', ONE], [5, ONE], [0, ONE], [[','], ONE], [true, ONE],
  ['"', MEANING], ['\n', MEANING], ['\r', MEANING],
];
const DELIMITERS = [',', ';', '\t', ' ', '|', '\u00a7', '\u20ac', '\u{1F600}'];
const NO_LINE_END = ['x', '', '\n\r', '\r\n\r\n', ' \n', '\u2028', 5, 0, ['\n']];
const refused = (words) => (error) => error instanceof JazminValidationError && words.test(error.message);
const show = (value) => (typeof value === 'bigint' ? `${value}n` : typeof value === 'number' ? String(value) : JSON.stringify(value));

function folderOf(t) {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-options-'));
  t.after(() => fs.rmSync(folder, { recursive: true, force: true }));
  return folder;
}

function readerOf(t, rows = ROWS) {
  const reader = open(write(null, rows));
  t.after(() => reader.close());
  return reader;
}

test('CSV out: a delimiter that is not one character, or is a quote or a line end, is refused', (t) => {
  const reader = readerOf(t);
  const folder = folderOf(t);
  const kept = path.join(folder, 'kept.csv');
  for (const [delimiter, words] of NO_DELIMITER) {
    const what = `delimiter ${show(delimiter)}`;
    assert.throws(() => toCSV(reader, { delimiter }), refused(words), what);
    assert.throws(() => exportString(reader, 'csv', { delimiter, limit: 0 }), refused(words), `${what}, of no rows`);
    assert.throws(() => exportFile(reader, 'csv', path.join(folder, 'none.csv'), { delimiter }), refused(words), what);
    assert.equal(fs.existsSync(path.join(folder, 'none.csv')), false, `${what}: no file is made`);
    fs.writeFileSync(kept, 'kept');
    assert.throws(() => exportFile(reader, 'csv', kept, { delimiter }), refused(words), what);
    assert.equal(fs.readFileSync(kept, 'utf8'), 'kept', `${what}: the file that was there stays`);
  }
});

test('CSV out and in: one character that is not a quote or a line end is a delimiter, and the text reads back', (t) => {
  // A value with each delimiter in it, and one with a character that begins as the last delimiter does.
  const rows = [{ id: 1, name: `a${DELIMITERS.join('')}b` }, { id: 2, name: '\u{1F601}' }, { id: 3, name: null }, { id: 4, name: '' }];
  const reader = readerOf(t, rows);
  const folder = folderOf(t);
  for (const delimiter of DELIMITERS) {
    const what = `delimiter ${show(delimiter)}`;
    const text = toCSV(reader, { delimiter });
    assert.ok(text.startsWith(`id${delimiter}name\r\n1${delimiter}"a`), `${what}: ${JSON.stringify(text.slice(0, 30))}`);
    const back = open(fromCSV(text, null, { delimiter }));
    assert.deepEqual([...back.rows()], rows, `${what}: read back from text`);
    back.close();
    assert.deepEqual(parseCsv(text, { delimiter }).rows, rows, `${what}: parseCsv`);
    const file = path.join(folder, 'in.csv');
    fs.writeFileSync(file, text);
    assert.deepEqual([...readCsvRecords(file, { delimiter })].slice(1), [['1', rows[0].name], ['2', rows[1].name], ['3', null], ['4', '']], `${what}: readCsvRecords`);
    const made = open(importCSVFile(file, null, { delimiter }));
    assert.deepEqual([...made.rows()], rows, `${what}: read back from a file`);
    made.close();
    // In pieces of every size, as a file is read a block at a time.
    for (const blockSize of [1, 2, 3, 5, 7]) {
      assert.deepEqual([...readCsvRecords(file, { delimiter, blockSize })].length, 5, `${what}: blocks of ${blockSize}`);
    }
  }
});

test('CSV out: a line end that is not CRLF, LF or CR is refused', (t) => {
  const reader = readerOf(t);
  const folder = folderOf(t);
  for (const newline of NO_LINE_END) {
    const what = `newline ${show(newline)}`;
    assert.throws(() => toCSV(reader, { newline }), refused(END), what);
    assert.throws(() => exportFile(reader, 'csv', path.join(folder, 'none.csv'), { newline }), refused(END), what);
    assert.equal(fs.existsSync(path.join(folder, 'none.csv')), false, `${what}: no file is made`);
  }
  for (const newline of ['\r\n', '\n', '\r']) {
    assert.equal(toCSV(reader, { newline, limit: 2 }), ['id,name', '1,Ann', '2,"Bo,b"', ''].join(newline));
  }
  // Not given, as undefined or as null: a comma and CRLF.
  for (const none of [undefined, null]) assert.equal(toCSV(reader, { newline: none, delimiter: none, limit: 1 }), 'id,name\r\n1,Ann\r\n', `${none}`);
});

test('CSV in: a delimiter that is not one character, or is a quote or a line end, is refused', (t) => {
  const folder = folderOf(t);
  const input = path.join(folder, 'in.csv');
  fs.writeFileSync(input, 'a,b\n1,2\n');
  const kept = path.join(folder, 'kept.jzm');
  write(kept, ROWS);
  const was = fs.readFileSync(kept);
  for (const [delimiter, words] of NO_DELIMITER) {
    const what = `delimiter ${show(delimiter)}`;
    assert.throws(() => fromCSV('a,b\n1,2\n', null, { delimiter }), refused(words), what);
    assert.throws(() => parseCsv('a,b\n1,2\n', { delimiter }), refused(words), what);
    assert.throws(() => readCsvRecords(input, { delimiter }), refused(words), `${what}: refused when asked, before the file is opened`);
    assert.throws(() => importCSVFile(input, path.join(folder, 'none.jzm'), { delimiter }), refused(words), what);
    assert.equal(fs.existsSync(path.join(folder, 'none.jzm')), false, `${what}: no file is made`);
    assert.throws(() => importCSVFile(input, kept, { delimiter }), refused(words), what);
    assert.throws(() => importCSVFile(input, kept, { delimiter, columns: [{ name: 'a', type: 'int' }, { name: 'b', type: 'int' }] }), refused(words), `${what}, columns given`);
    assert.deepEqual(fs.readFileSync(kept), was, `${what}: the file that was there stays`);
  }
  // Not given, as undefined or as null: a comma.
  for (const none of [undefined, null]) {
    assert.deepEqual(parseCsv('a,b\n1,2\n', { delimiter: none }).rows, [{ a: 1, b: 2 }], `parseCsv, ${none}`);
    assert.deepEqual([...readCsvRecords(input, { delimiter: none })], [['a', 'b'], ['1', '2']], `readCsvRecords, ${none}`);
    const made = open(importCSVFile(input, null, { delimiter: none }));
    assert.deepEqual([...made.rows()], [{ a: 1, b: 2 }], `importCSVFile, ${none}`);
    made.close();
    const read = open(fromCSV('a,b\n1,2\n', null, { delimiter: none }));
    assert.deepEqual([...read.rows()], [{ a: 1, b: 2 }], `fromCSV, ${none}`);
    read.close();
  }
});

const LIMITS = [-1, -0.5, 1.5, NaN, -Infinity, '2', 2n, true, {}, [2]];
const OFFSETS = [...LIMITS, Infinity];
const BOUND = (name) => new RegExp(`^${name} must be a whole number that is not negative$`);

test('a query: a limit or an offset that is not a whole number from 0 up is refused, before a row is given', (t) => {
  const reader = readerOf(t);
  for (const [name, values] of [['limit', LIMITS], ['offset', OFFSETS]]) {
    for (const value of values) {
      const what = `${name} ${show(value)}`;
      const words = refused(BOUND(name));
      for (const more of [{}, { reverse: true }, { select: ['id'] }, { onProgress() {} }]) {
        const options = { [name]: value, ...more };
        const how = `${what}, ${Object.keys(more)}`;
        assert.throws(() => [...reader.rows(options)], words, `rows, ${how}`);
        assert.throws(() => [...reader.find({ id: { gt: 1 } }, options)], words, `find, ${how}`);
        assert.throws(() => [...reader.find({ id: -1 }, options)], words, `find, where no row matches, ${how}`);
        // The async ones refuse when they are asked too, and not at the first row.
        assert.throws(() => reader.findAsync(null, options), words, `findAsync, ${how}`);
        assert.throws(() => reader.findBatchesAsync(null, options), words, `findBatchesAsync, ${how}`);
        assert.throws(() => reader.rowsAsync(options), words, `rowsAsync, ${how}`);
      }
      assert.throws(() => reader.columnArrays(null, { [name]: value }), words, `columnArrays, ${what}`);
      assert.throws(() => reader.explain(null, { analyze: true, [name]: value }), words, `explain, ${what}`);
      for (const format of ['csv', 'json', 'xml']) assert.throws(() => exportString(reader, format, { [name]: value }), words, `${format}, ${what}`);
      assert.throws(() => toCSV(reader, { [name]: value }), words, what);
      assert.throws(() => toJSON(reader, { [name]: value }), words, what);
      assert.throws(() => toXML(reader, { [name]: value }), words, what);
    }
  }
  for (const value of OFFSETS) assert.throws(() => reader.estimate(null, { offset: value }), refused(BOUND('offset')), `estimate, offset ${show(value)}`);
  // Refused when the query is asked for, and not when its first row is.
  assert.throws(() => reader.rows({ limit: -1 }), refused(BOUND('limit')));
  assert.throws(() => reader.find(null, { offset: -1 }), refused(BOUND('offset')));
});

test('a query: a limit and an offset that are whole numbers from 0 up bound the rows, and one not given bounds nothing', async (t) => {
  const reader = readerOf(t);
  const ids = (options) => [...reader.rows(options)].map((row) => row.id);
  const all = [1, 2, 3, 4, 5];
  assert.deepEqual(ids({ limit: 0 }), []);
  assert.deepEqual(ids({ limit: 2 }), [1, 2]);
  assert.deepEqual(ids({ limit: 99 }), all);
  assert.deepEqual(ids({ limit: Number.MAX_SAFE_INTEGER }), all);
  assert.deepEqual(ids({ offset: 0 }), all);
  assert.deepEqual(ids({ offset: 3 }), [4, 5]);
  assert.deepEqual(ids({ offset: 99 }), []);
  assert.deepEqual(ids({ offset: 1, limit: 2 }), [2, 3]);
  assert.deepEqual(ids({ offset: 1, limit: 2, reverse: true }), [4, 3]);
  assert.deepEqual(ids({ limit: -0, offset: -0 }), [], 'zero, however it is written');
  // Not given: undefined, and null as JSON has it. Infinity says "no limit" too, as the library's own plans do.
  for (const none of [undefined, null]) {
    assert.deepEqual(ids({ limit: none }), all, `limit ${none}`);
    assert.deepEqual(ids({ offset: none }), all, `offset ${none}`);
    assert.deepEqual(ids({ limit: none, offset: none, reverse: true }), [5, 4, 3, 2, 1], `both ${none}, last first`);
    assert.equal(toCSV(reader, { limit: none, offset: none }).split('\r\n').length, 7, `an export, ${none}`);
    assert.equal(reader.columnArrays(null, { limit: none, offset: none }).rowCount, 5, `columnArrays, ${none}`);
    assert.equal(reader.estimate(null, { offset: none }).rows, 5, `estimate, ${none}`);
    const found = [];
    for await (const row of reader.findAsync(null, { limit: none, offset: none, onProgress() {} })) found.push(row.id);
    assert.deepEqual(found, all, `findAsync, ${none}`);
  }
  assert.deepEqual(ids({ limit: Infinity }), all);
  assert.deepEqual(ids({ limit: Infinity, offset: 4 }), [5]);
});
