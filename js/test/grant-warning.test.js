// A grant that does not say its rows, or its columns, opens them all (spec 7.6). It still does, and warns once in a
// process: the next major version refuses such a grant (TASKS H-74), as the Java library does today. Each case is a
// program of its own, so that "once" and the flags of Node are tested as a program meets them.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { test } from 'node:test';

const index = new URL('../src/index.js', import.meta.url).href;
const PRELUDE = `
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { JazminKey, append, grantAccess, open, rotateOwnerKey, update, write } from ${JSON.stringify(index)};
const owner = JazminKey.generate();
const [bob, sally, carol] = [owner.createAccessKey(), owner.createAccessKey(), owner.createAccessKey()];
const columns = [{ name: 'id', type: 'int' }, { name: 'country', type: 'string' }, { name: 'pay', type: 'float' }];
const rows = [{ id: 1, country: 'ZA', pay: 1.5 }, { id: 2, country: 'NA', pay: 2.5 }];
const file = join(mkdtempSync(join(tmpdir(), 'jazmin-grant-')), 'shared.jzm');
const shared = (grants) => write(file, rows, { columns, key: owner, access: { partitionBy: 'country', columnGroups: { money: ['pay'] }, grants } });
const seen = (key) => { const r = open(file, { key }); const all = [...r.rows()]; r.close(); return all.length + ' rows, ' + Object.keys(all[0] ?? {}).length + ' columns'; };
`;

/** Runs a program: its exit code, what it printed, and the warnings Node printed for it. */
function run(body, flags = []) {
  const done = spawnSync(process.execPath, [...flags, '--input-type=module', '-e', PRELUDE + body], { encoding: 'utf8' });
  const warnings = done.stderr.split('\n').filter((line) => line.includes('JAZMIN_GRANT_ALL'));
  return { status: done.status, out: done.stdout.trim(), warnings, stderr: done.stderr };
}

const ONCE = /^\(node:\d+\) \[JAZMIN_GRANT_ALL\] DeprecationWarning: A grant did not say its rows, or its columns, and so opens all of them\. Say rows: '\*' and columns: '\*' when that is meant, or list them\. The next major version of JAZMIN refuses a grant that leaves either out\.$/;

test('a grant that says its rows and its columns warns of nothing, however it says them', () => {
  const done = run(`
    shared([{ key: bob, rows: ['ZA'], columns: ['*'] }, { key: sally, rows: '*', columns: '*' }, { key: carol, rows: [], columns: ['*', 'money'] }]);
    console.log(seen(bob), '|', seen(sally));
  `);
  assert.equal(done.status, 0, done.stderr);
  assert.equal(done.out, '1 rows, 2 columns | 2 rows, 3 columns');
  assert.deepEqual(done.warnings, []);
});

test('a grant with only its key still opens everything, and warns once', () => {
  const done = run(`
    shared([{ key: bob }, { key: sally }]);
    shared([{ key: carol }]);
    console.log(seen(carol));
  `);
  assert.equal(done.status, 0, done.stderr);
  assert.equal(done.out, '2 rows, 3 columns');
  assert.equal(done.warnings.length, 1, done.stderr);
  assert.match(done.warnings[0], ONCE);
});

test('rows without columns warns, and so does columns without rows', () => {
  for (const grant of ["{ key: bob, rows: ['ZA'] }", "{ key: bob, columns: ['*'] }", '{ key: bob, rows: undefined, columns: undefined }']) {
    const done = run(`shared([${grant}]); console.log(seen(bob));`);
    assert.equal(done.status, 0, done.stderr);
    assert.equal(done.warnings.length, 1, `${grant}: ${done.stderr}`);
  }
  assert.equal(run("shared([{ key: bob, rows: ['ZA'] }]); console.log(seen(bob));").out, '1 rows, 3 columns');
  assert.equal(run("shared([{ key: bob, columns: ['*'] }]); console.log(seen(bob));").out, '2 rows, 2 columns');
});

test('update, append and grantAccess warn for a grant they are given, and not for the grants a file has', () => {
  // The file's own grants are carried over as they are: nothing is left out of them.
  const carried = run(`
    shared([{ key: bob, rows: '*', columns: '*' }, { key: sally, rows: ['ZA'], columns: ['*'] }]);
    update(file, { key: owner, set: { pay: 9 }, where: { id: 1 } });
    append(file, { key: owner, rows: [{ id: 3, country: 'ZA', pay: 3.5 }] });
    update(file, { key: owner, revoke: [sally] });
    grantAccess(file, owner, bob, { label: 'Bob' });            // a key that has a grant keeps its rows and columns
    grantAccess(file, owner, carol, { rows: ['NA'], columns: '*' });
    update(file, { key: owner, grant: [{ key: sally, rows: '*', columns: ['money'] }] });
    const next = JazminKey.generate();
    rotateOwnerKey(file, { key: owner, newKey: next });
    const r = open(file, { key: next }); console.log(r.access.grants.length, 'grants'); r.close();
  `);
  assert.equal(carried.status, 0, carried.stderr);
  assert.equal(carried.out, '3 grants');
  assert.deepEqual(carried.warnings, []);

  for (const call of [
    "update(file, { key: owner, grant: [{ key: carol }] });",
    "update(file, { key: owner, grant: [{ key: carol, rows: ['ZA'] }] });",
    "append(file, { key: owner, grant: [{ key: carol, columns: ['*'] }] });",
    'grantAccess(file, owner, carol);',                          // a key with no grant gets everything
    "grantAccess(file, owner, carol, { rows: ['ZA'] });",
    "grantAccess(file, owner, carol, { columns: ['*'] });",
  ]) {
    const done = run(`shared([{ key: bob, rows: '*', columns: '*' }]); ${call} console.log(seen(carol));`);
    assert.equal(done.status, 0, `${call}: ${done.stderr}`);
    assert.equal(done.warnings.length, 1, `${call}: ${done.stderr}`);
    assert.match(done.warnings[0], ONCE);
  }
});

test("Node's own flags for deprecations apply: silence, a trace, and an error to find the call", () => {
  const body = 'shared([{ key: bob }]); console.log(seen(bob));';
  const quiet = run(body, ['--no-deprecation']);
  assert.equal(quiet.status, 0);
  assert.deepEqual(quiet.warnings, []);
  assert.equal(quiet.out, '2 rows, 3 columns');
  const traced = run(body, ['--trace-deprecation']);
  assert.equal(traced.status, 0);
  assert.match(traced.stderr, /\[JAZMIN_GRANT_ALL\] DeprecationWarning: A grant did not say its rows[^\n]*\n\s+at /);
  const thrown = run(body, ['--throw-deprecation']);
  assert.notEqual(thrown.status, 0);
  assert.match(thrown.stderr, /DeprecationWarning: A grant did not say its rows, or its columns/);
});
