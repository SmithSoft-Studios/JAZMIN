// The XML of a table (spec 10.3) names its root element and each row's as the caller asks (`root`, `row`). The names
// are written as they stand, so each has to be a name, of the kind that is read: text that is none would make a
// document that is not XML, or one with other elements than the caller meant. Such a name is refused before anything
// is read or written, by the library and by the browser reader in the same words.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { JazminValidationError, exportFile, fromXML, open, toCSV, toJSON, toXML, write } from '../src/index.js';
import { xmlPieces } from '../src/formats/xml.js';
import '../browser/jazmin-browser.js';

const { JazminBrowser } = globalThis;
const ROWS = [{ id: 1, a: 'x' }, { id: 2, a: 'y & z' }];
const bytes = write(null, ROWS);
const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-xml-names-'));
test.after(() => fs.rmSync(folder, { recursive: true, force: true }));

// Text that is no name: it begins with a digit, has a space, markup, a quote or a line end in it, or nothing at all;
// and what is no text. A name with a prefix, or with a character outside ASCII, is not read (spec 10.3), so it is
// not written either.
const NOT_NAMES = ['1bad', 'a b', '<x>', 'a>b', 'a/', 'row/><x', 'a"b', "a'b", 'a&b', '', ' ', 'data\n', '\tdata', 'a:b', 'caf\u00e9', '-a', '.a', 'a\u0000',
  5, 0, true, false, {}, [], ['data'], Symbol('data')];
const NAMES = ['data', 'item', 'a.b-c_d', '_x', 'X1', 'xmlData', 'jazmin', 'row'];
const words = (name) => `'${String(name)}' is not a valid XML element name`;
const refused = (name) => (error) => error instanceof JazminValidationError && error.message === words(name);
const refusedInBrowser = (name) => (error) => error?.name === 'JazminValidationError' && error.message === words(name);
const show = (name) => (typeof name === 'symbol' ? String(name) : JSON.stringify(name));

test('XML: a root or row name that is not a name is refused, and nothing is read or written', () => {
  for (const option of ['root', 'row']) {
    for (const name of NOT_NAMES) {
      const reader = open(bytes);
      let chunks = 0;
      assert.throws(() => toXML(reader, { [option]: name, onProgress: () => chunks++ }), refused(name), `${option} ${show(name)}`);
      assert.equal(chunks, 0, `${option} ${show(name)}: rows were read`);
      // Not a piece of the text is given before the name is refused: the declaration is not, either.
      const rows = { [Symbol.iterator]: () => assert.fail('the rows were asked for') };
      assert.throws(() => xmlPieces(reader.columns, rows, { [option]: name }).next(), refused(name), `the first piece, ${option} ${show(name)}`);
      // To a file: none is made, and one that was there is as it was.
      const file = path.join(folder, 'out.xml');
      fs.rmSync(file, { force: true });
      assert.throws(() => exportFile(reader, 'xml', file, { [option]: name }), refused(name), `a file, ${option} ${show(name)}`);
      assert.equal(fs.existsSync(file), false, `${option} ${show(name)}: a file was made`);
      fs.writeFileSync(file, 'what was there');
      assert.throws(() => exportFile(reader, 'xml', file, { [option]: name }), refused(name), `over a file, ${option} ${show(name)}`);
      assert.equal(fs.readFileSync(file, 'utf8'), 'what was there', `${option} ${show(name)}: the file that was there`);
      assert.deepEqual(fs.readdirSync(folder), ['out.xml'], `${option} ${show(name)}: a file is left beside it`);
      reader.close();
    }
  }
});

test('XML: a root and a row name that are names are written, and the text is read again to the same rows', () => {
  const reader = open(bytes);
  for (const root of NAMES) {
    for (const row of NAMES) {
      const xml = toXML(reader, { root, row });
      assert.equal(xml, `<?xml version="1.0" encoding="UTF-8"?>\n<${root}>\n  <${row}><id>1</id><a>x</a></${row}>\n  <${row}><id>2</id><a>y &amp; z</a></${row}>\n</${root}>\n`);
      assert.deepEqual([...open(fromXML(xml)).rows()], ROWS, `${root} > ${row}`);
    }
  }
  // Not given, and given as null or undefined: the usual names.
  const usual = toXML(reader);
  assert.match(usual, /<jazmin>\n {2}<row><id>1<\/id>/);
  for (const options of [{}, { root: null }, { row: null }, { root: undefined, row: undefined }, { root: null, row: null }]) assert.equal(toXML(reader, options), usual, JSON.stringify(options));
  const file = path.join(folder, 'named.xml');
  exportFile(reader, 'xml', file, { root: 'people', row: 'person' });
  assert.equal(fs.readFileSync(file, 'utf8'), toXML(reader, { root: 'people', row: 'person' }));
  fs.rmSync(file);
  reader.close();
});

test('XML in the browser reader: the same names are refused in the same words, and the same text is written', async () => {
  const browser = await JazminBrowser.open(bytes);
  const reader = open(bytes);
  for (const option of ['root', 'row']) {
    for (const name of NOT_NAMES) {
      let chunks = 0;
      await assert.rejects(() => JazminBrowser.toXML(browser, { [option]: name, onProgress: () => chunks++ }), refusedInBrowser(name), `${option} ${show(name)}`);
      assert.equal(chunks, 0, `${option} ${show(name)}: rows were read`);
      await assert.rejects(() => JazminBrowser.exportBlob(browser, 'xml', { [option]: name }), refusedInBrowser(name), `a Blob, ${option} ${show(name)}`);
    }
  }
  for (const root of NAMES) for (const row of NAMES) assert.equal(await JazminBrowser.toXML(browser, { root, row }), toXML(reader, { root, row }), `${root} > ${row}`);
  for (const options of [{}, { root: null }, { row: null }, { root: undefined, row: undefined }]) assert.equal(await JazminBrowser.toXML(browser, options), toXML(reader), JSON.stringify(options));
  assert.equal(await (await JazminBrowser.exportBlob(browser, 'xml', { root: 'people', row: 'person' })).text(), toXML(reader, { root: 'people', row: 'person' }));
  reader.close();
});

// The names of a JSON or CSV export are not asked for: `root` and `row` mean nothing there, and are not looked at.
test('root and row are options of XML only', async () => {
  const reader = open(bytes);
  const browser = await JazminBrowser.open(bytes);
  const not = { root: '<x>', row: 5 };
  for (const format of ['json', 'csv']) {
    const file = path.join(folder, `out.${format}`);
    exportFile(reader, format, file, not);
    assert.ok(fs.statSync(file).size > 0);
    fs.rmSync(file);
  }
  assert.equal(toJSON(reader, not), toJSON(reader));
  assert.equal(toCSV(reader, not), toCSV(reader));
  assert.equal(await JazminBrowser.toJSON(browser, not), toJSON(reader));
  assert.equal(await JazminBrowser.toCSV(browser, not), toCSV(reader));
  assert.equal(await (await JazminBrowser.exportBlob(browser, 'csv', not)).text(), toCSV(reader));
  reader.close();
});

// The root of an export shape had this rule for text already: it is refused in the same words, by both libraries.
test('XML with a shape: a root that is text and no name is refused', async () => {
  const reader = open(bytes);
  const browser = await JazminBrowser.open(bytes);
  const shape = { n: { $count: true } };
  for (const name of NOT_NAMES.filter((value) => typeof value === 'string')) {
    assert.throws(() => toXML(reader, { shape, root: name }), refused(name), `root ${show(name)}`);
    await assert.rejects(() => JazminBrowser.toXML(browser, { shape, root: name }), refusedInBrowser(name), `the browser library, root ${show(name)}`);
  }
  const text = toXML(reader, { shape, root: 'totals' });
  assert.equal(text, '<?xml version="1.0" encoding="UTF-8"?>\n<totals>\n  <n>2</n>\n</totals>\n');
  assert.equal(await JazminBrowser.toXML(browser, { shape, root: 'totals' }), text);
  reader.close();
});
