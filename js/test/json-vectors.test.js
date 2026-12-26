// The shared vectors for JSON that is read from a file (spec 10.1): spec/conformance/json.json, which the .NET library
// runs too. The file holds this library's answers (scripts/make-json-vectors.mjs writes it); this test fails when the
// library no longer gives them.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../scripts/make-json-vectors.mjs');

test('JSON vectors: the library gives what spec/conformance/json.json records', () => {
  const said = execFileSync(process.execPath, [script, '--check'], { encoding: 'utf8' });
  assert.match(said, /json\.json: \d+ texts and \d+ files of bytes read, as recorded/);
});
