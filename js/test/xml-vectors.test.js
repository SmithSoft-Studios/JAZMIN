// The shared vectors for XML (spec 10.3): spec/conformance/xml.json, which the .NET library runs too. The file holds
// this library's answers (scripts/make-xml-vectors.mjs writes it); this test fails when the library no longer gives
// them.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../scripts/make-xml-vectors.mjs');

test('XML vectors: the library gives what spec/conformance/xml.json records', () => {
  const said = execFileSync(process.execPath, [script, '--check'], { encoding: 'utf8' });
  assert.match(said, /xml\.json: \d+ texts read, \d+ files of bytes read, \d+ tables written, as recorded/);
});
