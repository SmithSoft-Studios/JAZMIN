// The write level of the conformance suite (spec/conformance/cases/write): this library writes each case and reads it
// back. With JAZMIN_WRITTEN set to a folder, it also keeps what it wrote there (in js/), and reads what the other
// implementations wrote there (one folder each: rust/, dotnet/, ...), case by case: what a writer in any language must
// write is read by this library.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { expected, loadSuite, run, writeCase, writtenName } from './conformance-helpers.js';

// The sequences level is written the same way, and then changed step by step (README, "Sequences").
const groups = loadSuite().filter((g) => g.level === 'write' || g.level === 'sequences');
const written = process.env.JAZMIN_WRITTEN;

/** The checks of a case on a file one implementation wrote. */
function checkFile(testCase, file, who) {
  for (const { table, open, do: action, expect } of testCase.checks) {
    const want = expected({ expect });
    const got = run({ file, table, open, do: action });
    // A description is compared member by member: a case leaves out what depends on the writer.
    if (want.describe && got.describe) got.describe = Object.fromEntries(Object.entries(got.describe).filter(([name]) => name in want.describe));
    assert.deepEqual(got, want, `${testCase.id}, written by ${who}: ${JSON.stringify(action)}`);
  }
}

test('conformance write: the level has cases, each written or refused', () => {
  const cases = groups.flatMap((g) => g.cases);
  assert.ok(cases.length >= 125, `${cases.length} cases`);
  for (const c of cases) assert.ok(Array.isArray(c.checks) !== ('expect' in c), c.id);
});

for (const group of groups) {
  test(`conformance write: ${group.path}, written by this library`, () => {
    const dir = written ? path.join(written, 'js') : fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-conformance-write-'));
    fs.mkdirSync(dir, { recursive: true });
    try {
      for (const testCase of group.cases) {
        const file = path.join(dir, writtenName(testCase.id));
        const got = writeCase(testCase, file);
        if (testCase.expect) {
          assert.deepEqual(got, testCase.expect, testCase.id);
          assert.ok(!fs.existsSync(file), `${testCase.id}: a refused file is not left`);
        } else {
          assert.deepEqual(got, {}, testCase.id);
          checkFile(testCase, file, 'this library');
        }
      }
    } finally {
      if (!written) fs.rmSync(dir, { recursive: true, force: true });
    }
  });
}

const others = written && fs.existsSync(written) ? fs.readdirSync(written).filter((name) => name !== 'js' && fs.statSync(path.join(written, name)).isDirectory()) : [];
// An implementation that claims a level wrote every case of it. One that wrote none of a level does not claim it (the
// C interface and `sequences`, for now): that level is not read from its folder.
const claims = (who, level) => groups.some((g) => g.level === level && g.cases.some((c) => fs.existsSync(path.join(written, who, writtenName(c.id)))));
for (const who of others) {
  for (const group of groups.filter((g) => claims(who, g.level))) {
    test(`conformance write: ${group.path}, written by ${who}`, () => {
      for (const testCase of group.cases.filter((c) => c.checks)) {
        const file = path.join(written, who, writtenName(testCase.id));
        assert.ok(fs.existsSync(file), `${testCase.id}: ${who} wrote no ${writtenName(testCase.id)}`);
        checkFile(testCase, file, who);
      }
    });
  }
}
