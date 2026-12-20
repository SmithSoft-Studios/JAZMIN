// The conformance suite (spec/conformance): every case, with this library. The cases are data that any implementation
// of the format reads; the .NET tests run the same files (ConformanceTests).
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { expected, loadSuite, run } from './conformance-helpers.js';

const suite = loadSuite();

test('conformance: the suite has cases, each with an id of its own', () => {
  const ids = suite.flatMap((group) => group.cases.map((c) => c.id));
  assert.ok(ids.length >= 200, `${ids.length} cases`);
  assert.equal(new Set(ids).size, ids.length);
  for (const group of suite) for (const c of group.cases) assert.ok(c.id.startsWith(`${group.level}/`), c.id);
});

// The cases of the write level are written first: conformance-write.test.js.
for (const group of suite.filter((g) => g.level !== 'write' && g.level !== 'sequences')) {
  test(`conformance: ${group.path}`, () => {
    for (const testCase of group.cases) {
      const want = expected(testCase);
      for (const file of testCase.files) {
        const got = run({ ...testCase, file });
        if ('errorIfAny' in want) assert.ok(!got.error || got.error === want.errorIfAny, `${testCase.id} (${file}): ${got.error}`);
        else {
          // A description is compared member by member: a case leaves out what depends on the writer.
          if (want.describe && got.describe) got.describe = Object.fromEntries(Object.entries(got.describe).filter(([name]) => name in want.describe));
          assert.deepEqual(got, want, `${testCase.id} (${file})`);
        }
      }
    }
  });
}

test('conformance: the case files are what scripts/make-conformance.mjs writes', () => {
  const script = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../scripts/make-conformance.mjs');
  const result = spawnSync(process.execPath, [script, '--check'], { encoding: 'utf8' });
  assert.equal(result.status, 0, result.stderr || result.stdout);
});
