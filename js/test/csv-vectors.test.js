// The shared vectors for CSV (spec 10.2): spec/conformance/csv.json, which the .NET library, the Rust core and the
// Python package run too. The file holds this library's answers (scripts/make-csv-vectors.mjs writes it); this test
// fails when the library no longer gives them.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../scripts/make-csv-vectors.mjs');

test('CSV vectors: the library gives what spec/conformance/csv.json records', () => {
  const said = execFileSync(process.execPath, [script, '--check'], { encoding: 'utf8' });
  assert.match(said, /csv\.json: \d+ texts read, \d+ files of bytes read, \d+ files written, as recorded/);
});
