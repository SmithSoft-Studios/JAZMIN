// The shared vectors for the check of an export shape (spec 10.4): spec/conformance/shape-check.json, which the .NET
// library and the Rust core run too. Every library accepts the same shapes and names the same place for the first
// mistake; the messages recorded there are this library's. The browser reader has its own copy of the check, so it
// runs them as well, through a file with the vectors' tables.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { JazminValidationError, write } from '../src/index.js';
import { compileShape } from '../src/shape.js';
import '../browser/jazmin-browser.js';

const { JazminBrowser } = globalThis;
const here = path.dirname(fileURLToPath(import.meta.url));
const vectors = JSON.parse(fs.readFileSync(path.resolve(here, '../../spec/conformance/shape-check.json'), 'utf8'));

/** The place a message names: "Shape at a.b: ..." gives "a.b", "Shape: ..." gives "". */
function place(message) {
  const found = /^Shape(?: at (.*?))?: /s.exec(message);
  assert.ok(found, message);
  return found[1] ?? '';
}

/** Compares what a library says of every shape (undefined: accepted; else its message) with the vectors. */
function compare(results, messages) {
  const differ = [];
  vectors.shapes.forEach((entry, i) => {
    const message = results[i];
    const expected = entry.ok ? 'ok' : `at '${entry.at}'`;
    const found = message === undefined ? 'ok' : `at '${place(message)}'`;
    if (found !== expected) differ.push(`${entry.shape}: expected ${expected}, found ${found} (${message})`);
    else if (messages && entry.message !== undefined && message !== entry.message) differ.push(`${entry.shape}: message '${message}', expected '${entry.message}'`);
  });
  assert.ok(vectors.shapes.length >= 72, 'the vectors were read');
  assert.deepEqual(differ, []);
}

test('shape check vectors: the library', () => {
  const results = vectors.shapes.map((entry) => {
    try {
      compileShape(vectors.tables[vectors.reads], JSON.parse(entry.shape), vectors.tables);
      return undefined;
    } catch (e) {
      assert.ok(e instanceof JazminValidationError, `${entry.shape}: ${e}`);
      return e.message;
    }
  });
  compare(results, true);
});

test('shape check vectors: the browser reader', async () => {
  const columns = (table) => table.map((c) => (c.type === 'list' ? { ...c, item: { type: 'string' } } : c));
  const names = [vectors.reads, ...Object.keys(vectors.tables).filter((name) => name !== vectors.reads)];
  const bytes = write(null, Object.fromEntries(names.map((name) => [name, []])), { tables: names.map((name) => ({ name, columns: columns(vectors.tables[name]) })) });
  const reader = await JazminBrowser.open(bytes);
  const results = [];
  for (const entry of vectors.shapes) {
    const shape = JSON.parse(entry.shape);
    if (typeof shape === 'string') { // where a shape goes, text is the name of a saved shape: not this check
      results.push(entry.message);
      continue;
    }
    try {
      await JazminBrowser.shapeSchema(reader, shape);
      results.push(undefined);
    } catch (e) {
      assert.equal(e.name, 'JazminValidationError', `${entry.shape}: ${e}`);
      results.push(e.message);
    }
  }
  compare(results, true);
});
