// A select names a column once (spec 9.5). Named twice it is refused, by the library and by the browser reader, in
// every way rows are asked for. Before, a row held the column once and an export wrote it twice: CSV with a header
// that no library reads again, and JSON with a member twice.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { JazminValidationError, exportFile, exportString, open, toCSV, toJSON, toXML, write } from '../src/index.js';
import '../browser/jazmin-browser.js';

const { JazminBrowser } = globalThis;
const fixtures = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../spec/fixtures');
const keys = JSON.parse(fs.readFileSync(path.join(fixtures, 'keys.json'), 'utf8'));
const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-select-twice-'));
test.after(() => fs.rmSync(folder, { recursive: true, force: true }));

const words = (name) => `Column '${name}' is in select more than once`;
const refused = (name) => (error) => error instanceof JazminValidationError && error.message === words(name);
const TWICE = [[['id', 'id'], 'id'], [['id', 'name', 'id'], 'id'], [['name', 'id', 'name', 'id'], 'name'], [['id', 'name', 'name', 'name'], 'name']];

test('the library refuses a select that names a column twice, however rows are asked for', () => {
  const reader = open(path.join(fixtures, 'js-plain.jzm'));
  for (const [select, name] of TWICE) {
    const ways = {
      find: () => [...reader.find({ id: 7 }, { select })],
      'find, last rows first': () => [...reader.find(null, { select, reverse: true, limit: 2 })],
      'find, no row matches': () => [...reader.find({ id: -1 }, { select })],
      'find, no row matches, last rows first': () => [...reader.find({ id: -1 }, { select, reverse: true })],
      rows: () => [...reader.rows({ select, limit: 2 })],
      columnArrays: () => reader.columnArrays(null, { select }),
      toCSV: () => toCSV(reader, { select }),
      toJSON: () => toJSON(reader, { select }),
      toXML: () => toXML(reader, { select }),
      'export, masked columns as stored': () => exportString(reader, 'csv', { select, masked: 'raw' }),
    };
    for (const [way, run] of Object.entries(ways)) assert.throws(run, refused(name), `${way}, ${select}`);
    // To a file: refused. (The file is made before the select is looked at, and is left empty: TASKS H-97.)
    assert.throws(() => exportFile(reader, 'csv', path.join(folder, 'out.csv'), { select }), refused(name));
  }
  // A column that is not there is said first; each column once is read, in the order asked.
  const unknown = (error) => error instanceof JazminValidationError && error.message.startsWith("Unknown column 'nope'");
  assert.throws(() => [...reader.rows({ select: ['id', 'nope', 'id'] })], unknown);
  for (const masked of ['merge', 'raw']) assert.throws(() => toCSV(reader, { select: ['id', 'nope', 'id'], masked }), unknown, masked);
  assert.deepEqual([...reader.rows({ select: ['name', 'id'], limit: 1 })].map((row) => Object.keys(row)), [['name', 'id']]);
  assert.equal(toCSV(reader, { select: ['name', 'id'], limit: 1 }).split('\r\n')[0], 'name,id');
  reader.close();
});

test('masked columns as one column: a column named twice is refused, masked or not', () => {
  const reader = open(path.join(fixtures, 'js-masks-access.jzm'), { key: keys.bob });
  for (const select of [['id', 'name', 'id'], ['name', 'id', 'name'], ['score', 'score']]) {
    const name = select.find((n, i) => select.indexOf(n) !== i);
    for (const format of ['csv', 'json', 'xml']) assert.throws(() => exportString(reader, format, { select }), refused(name), `${format} ${select}`);
  }
  assert.equal(toCSV(reader, { select: ['name', 'id'], limit: 1 }).split('\r\n')[0], 'name,id');
  assert.throws(() => toCSV(reader, { select: ['id', 'nope', 'id'] }), (error) => error.message.startsWith("Unknown column 'nope'"));
  reader.close();
});

test('the browser reader refuses the same select, in the same words', async () => {
  const browser = await JazminBrowser.open(fs.readFileSync(path.join(fixtures, 'js-plain.jzm')));
  const all = async (rows) => { const out = []; for await (const row of rows) out.push(row); return out; };
  const said = (name) => (error) => error.name === 'JazminValidationError' && error.message === words(name);
  for (const [select, name] of TWICE) {
    const ways = {
      find: () => all(browser.find({ id: 7 }, { select })),
      'find, last rows first': () => all(browser.find(null, { select, reverse: true, limit: 2 })),
      'find, no row matches': () => all(browser.find({ id: -1 }, { select })),
      'find, no row matches, last rows first': () => all(browser.find({ id: -1 }, { select, reverse: true })),
      query: () => browser.query({ id: 7 }, { select }),
      columnArrays: () => browser.columnArrays(null, { select }),
      'columnArrays, no row matches': () => browser.columnArrays({ id: -1 }, { select }),
      toCSV: () => JazminBrowser.toCSV(browser, { select }),
      toJSON: () => JazminBrowser.toJSON(browser, { select }),
      toXML: () => JazminBrowser.toXML(browser, { select }),
    };
    for (const [way, run] of Object.entries(ways)) await assert.rejects(run, said(name), `${way}, ${select}`);
  }
  assert.deepEqual((await all(browser.find(null, { select: ['name', 'id'], limit: 1 }))).map((row) => Object.keys(row)), [['name', 'id']]);
  assert.equal((await JazminBrowser.toCSV(browser, { select: ['name', 'id'], limit: 1 })).split('\r\n')[0], 'name,id');
  await assert.rejects(JazminBrowser.toCSV(browser, { select: ['id', 'nope', 'id'] }), (error) => error.message.startsWith("Unknown column 'nope'"));

  // With masked columns as one column each, which is how its exports give them.
  const masked = await JazminBrowser.open(fs.readFileSync(path.join(fixtures, 'js-masks-access.jzm')), { key: keys.bob });
  for (const select of [['id', 'name', 'id'], ['name', 'id', 'name'], ['score', 'score']]) {
    const name = select.find((n, i) => select.indexOf(n) !== i);
    for (const format of ['toCSV', 'toJSON', 'toXML']) await assert.rejects(JazminBrowser[format](masked, { select }), said(name), `${format} ${select}`);
  }
  await assert.rejects(JazminBrowser.toCSV(masked, { select: ['id', 'id'], masked: 'raw' }), said('id'), 'as stored');
  assert.equal((await JazminBrowser.toCSV(masked, { select: ['name', 'id'], limit: 1 })).split('\r\n')[0], 'name,id');
  await assert.rejects(JazminBrowser.toCSV(masked, { select: ['id', 'nope', 'id'] }), (error) => error.message.startsWith("Unknown column 'nope'"));
});

// A link is not a select: a side may name a column twice (one column of this table against two of the other), and
// the link is checked as before, the side it points from and the side it points to, with the target's keys held and
// with both tables read side by side (a table may be sorted by a column named twice).
test('a link whose side names a column twice is still checked', () => {
  const clients = [{ clientId: 'C1', altId: 'C1' }, { clientId: 'C2', altId: 'X' }, { clientId: 'C4', altId: 'C4' }, { clientId: 'C4', altId: 'C4' }];
  const transactions = [{ clientId: null }, { clientId: 'C1' }, { clientId: 'C2' }, { clientId: 'C4' }, { clientId: 'C9' }];
  const twice = { table: 'transactions', columns: ['clientId', 'clientId'] };
  const pair = { table: 'clients', columns: ['clientId', 'altId'] };
  for (const sorted of [false, true]) {
    const target = path.join(folder, `links-${sorted}.jzm`);
    write(target, { clients, transactions }, {
      tables: [
        { name: 'clients', columns: [{ name: 'clientId', type: 'string' }, { name: 'altId', type: 'string' }], ...(sorted ? { sortedBy: pair.columns } : {}) },
        { name: 'transactions', columns: [{ name: 'clientId', type: 'string' }], ...(sorted ? { sortedBy: twice.columns } : {}) },
      ],
      links: [{ name: 'both', from: twice, to: pair }, { name: 'back', from: pair, to: twice }],
    });
    const reader = open(target);
    const seen = reader.checkLinks().map((c) => [c.name, c.method, c.rows, c.empty, c.missing, c.duplicateTargets, c.examples, c.duplicateExamples]);
    reader.close();
    const method = sorted ? 'merge' : 'hash';
    assert.deepEqual(seen, [
      ['both', method, 5, 1, 2, 1, [['C2', 'C2'], ['C9', 'C9']], [['C4', 'C4']]],
      ['back', method, 4, 0, 1, 0, [['C2', 'X']], []],
    ], `sorted ${sorted}`);
  }
});

// Names are compared as they are: two columns whose names differ by case only are two columns.
test('columns whose names differ by case only are both selected', async () => {
  const target = path.join(folder, 'case.jzm');
  write(target, [{ a: 1, A: 2 }], { columns: [{ name: 'a', type: 'int' }, { name: 'A', type: 'int' }] });
  const reader = open(target);
  assert.deepEqual([...reader.rows({ select: ['A', 'a'] })], [{ A: 2, a: 1 }]);
  assert.equal(toCSV(reader, { select: ['A', 'a'] }), 'A,a\r\n2,1\r\n');
  assert.throws(() => [...reader.rows({ select: ['A', 'a', 'A'] })], refused('A'));
  reader.close();
  const browser = await JazminBrowser.open(fs.readFileSync(target));
  assert.equal(await JazminBrowser.toCSV(browser, { select: ['A', 'a'] }), 'A,a\r\n2,1\r\n');
});
