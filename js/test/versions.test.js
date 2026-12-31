// First-class versions (spec 11.3): versions() lists a file's versions newest-first, and ReadOptions.asOf opens an
// earlier one. Mirrors rust/jazmin/tests/versions.rs so the three implementations agree.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';
import { JazminKey, JazminKeyError, JazminValidationError, append, compact, open, write } from '../src/index.js';

const tmp = (name) => path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-versions-')), name);
const fixtures = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../spec/fixtures');
const keys = JSON.parse(fs.readFileSync(path.join(fixtures, 'keys.json'), 'utf8'));
const columns = [{ name: 'id', type: 'int', nullable: false, index: 'sorted' }, { name: 'country', type: 'string' }];
const row = (id, country = 'ZA') => ({ id, country });

/** Writes v0 and two appends, each with its own note. */
const threeVersions = (file, options = {}) => {
  write(file, [row(1), row(2)], { columns, note: 'first', ...options });
  append(file, { insert: [row(3, 'KE')], note: 'added KE', ...(options.key ? { key: options.key } : {}), ...(options.password ? { password: options.password } : {}) });
  append(file, { insert: [row(4)], note: 'added ZA', ...(options.key ? { key: options.key } : {}), ...(options.password ? { password: options.password } : {}) });
};

const liveRows = (versionsRow) => versionsRow.rows.reduce((n, t) => n + t.rows, 0);

test('a new file has one version, numbered 0, with its note', () => {
  const file = tmp('new.jzm');
  write(file, [row(1), row(2)], { columns, note: 'the first write' });
  const r = open(file);
  try {
    const v = r.versions();
    assert.equal(v.length, 1);
    assert.equal(v[0].version, 0);
    assert.equal(v[0].note, 'the first write');
    assert.equal(liveRows(v[0]), 2);
    assert.ok(v[0].writtenAt > 0);
  } finally {
    r.close();
  }
});

test('a write with no note reports a null note', () => {
  const file = tmp('nonote.jzm');
  write(file, [row(1)], { columns });
  const r = open(file);
  try {
    assert.equal(r.versions()[0].note, null);
  } finally {
    r.close();
  }
});

test('appends make versions newest-first, each with its own note and live row count', () => {
  const file = tmp('appends.jzm');
  threeVersions(file);
  const r = open(file);
  try {
    const v = r.versions();
    assert.deepEqual(v.map((x) => [x.version, x.note, liveRows(x)]), [
      [2, 'added ZA', 4],
      [1, 'added KE', 3],
      [0, 'first', 2],
    ]);
    // Newest-first and strictly decreasing version numbers.
    assert.deepEqual(v.map((x) => x.version), [2, 1, 0]);
  } finally {
    r.close();
  }
});

test('open as-of sees only that version', () => {
  const file = tmp('asof.jzm');
  threeVersions(file);
  for (const [k, expected] of [[0, 2], [1, 3], [2, 4]]) {
    const r = open(file, { asOf: k });
    try {
      assert.equal([...r.rows()].length, expected, `version ${k}`);
      // The default open equals as-of the newest.
    } finally {
      r.close();
    }
  }
  const newest = open(file);
  const asOfNewest = open(file, { asOf: 2 });
  try {
    assert.deepEqual([...asOfNewest.rows()], [...newest.rows()]);
  } finally {
    newest.close();
    asOfNewest.close();
  }
});

test('as-of an earlier version shows the rows of that version, not the newest', () => {
  const file = tmp('asof-rows.jzm');
  threeVersions(file);
  const r0 = open(file, { asOf: 0 });
  const r1 = open(file, { asOf: 1 });
  try {
    assert.deepEqual([...r0.rows()].map((x) => x.id).sort((a, b) => a - b), [1, 2]);
    assert.deepEqual([...r1.rows()].map((x) => x.id).sort((a, b) => a - b), [1, 2, 3]);
  } finally {
    r0.close();
    r1.close();
  }
});

test('a version past the newest is a validation error', () => {
  const file = tmp('past.jzm');
  threeVersions(file);
  assert.throws(() => open(file, { asOf: 3 }), JazminValidationError);
  assert.throws(() => open(file, { asOf: -1 }), JazminValidationError);
});

test('compact collapses the history to one version with its note', () => {
  const file = tmp('compact.jzm');
  threeVersions(file);
  compact(file, { note: 'compacted' });
  const r = open(file);
  try {
    const v = r.versions();
    assert.equal(v.length, 1);
    assert.equal(v[0].version, 0);
    assert.equal(v[0].note, 'compacted');
    assert.equal(liveRows(v[0]), 4);
    assert.throws(() => open(file, { asOf: 1 }), JazminValidationError); // the earlier versions are gone
  } finally {
    r.close();
  }
});

test('a password-encrypted file lists and opens its versions', () => {
  const file = tmp('encrypted.jzm');
  const password = 'correct horse battery staple';
  threeVersions(file, { password });
  const r = open(file, { password });
  try {
    assert.deepEqual(r.versions().map((x) => [x.version, x.note]), [[2, 'added ZA'], [1, 'added KE'], [0, 'first']]);
  } finally {
    r.close();
  }
  const r0 = open(file, { password, asOf: 0 });
  try {
    assert.equal([...r0.rows()].length, 2);
  } finally {
    r0.close();
  }
});

test('an access-controlled file lists versions for the owner and refuses a granted key', () => {
  const file = tmp('access.jzm');
  const owner = JazminKey.generate();
  const bob = owner.createAccessKey();
  write(file, [row(1), row(2)], { columns, key: owner, access: { grants: [{ key: bob, columns: '*' }] }, note: 'first' });
  append(file, { key: owner, insert: [row(3, 'KE')], note: 'added KE' });
  const asOwner = open(file, { key: owner });
  try {
    assert.deepEqual(asOwner.versions().map((x) => [x.version, x.note]), [[1, 'added KE'], [0, 'first']]);
  } finally {
    asOwner.close();
  }
  const asBob = open(file, { key: bob });
  try {
    assert.throws(() => asBob.versions(), JazminKeyError); // the owner's header is needed to enumerate
  } finally {
    asBob.close();
  }
});

test('an old appended fixture enumerates by the backward scan (no previous field)', () => {
  // The released fixtures were written before versions existed: their headers carry no `previous`, so versions()
  // must find the earlier version by scanning. Each is one full write plus one append.
  for (const name of ['js-appended.jzm', 'dotnet-appended.jzm', 'rust-appended.jzm']) {
    const r = open(path.join(fixtures, name));
    try {
      const v = r.versions();
      assert.equal(v.length, 2, name);
      assert.deepEqual(v.map((x) => x.version), [1, 0], name);
      assert.deepEqual(v.map((x) => x.note), [null, null], name); // old files have no notes
    } finally {
      r.close();
    }
    // as-of version 0 reads the full write (400 rows); the newest is after the append (490 rows).
    const v0 = open(path.join(fixtures, name), { asOf: 0 });
    const newest = open(path.join(fixtures, name));
    try {
      assert.equal([...v0.rows()].length, 400, name);
      assert.equal([...newest.rows()].length, 490, name);
    } finally {
      v0.close();
      newest.close();
    }
  }
});

test('reads a versioned fixture written by either library, matching versioned-expected.json', () => {
  // js-versioned.jzm (make-versioned-fixtures.mjs) and dotnet-versioned.jzm (the .NET InteropTests) hold the same
  // versions; reading dotnet's proves JS reads the previous/note fields the .NET library writes, and vice versa.
  const expected = JSON.parse(fs.readFileSync(path.join(fixtures, 'versioned-expected.json'), 'utf8'));
  for (const name of ['js-versioned.jzm', 'dotnet-versioned.jzm']) {
    const r = open(path.join(fixtures, name));
    try {
      assert.deepEqual(r.versions().map((v) => ({ version: v.version, note: v.note, rows: liveRows(v) })), expected.versions, name);
    } finally {
      r.close();
    }
    for (const [k, ids] of Object.entries(expected.asOf)) {
      const rk = open(path.join(fixtures, name), { asOf: Number(k) });
      try {
        assert.deepEqual([...rk.rows()].map((x) => x.id).sort((a, b) => a - b), ids, `${name} asOf ${k}`);
      } finally {
        rk.close();
      }
    }
  }
});

// The access fixtures need their key; prove the owner enumerates a released access fixture too.
test('an old access-controlled appended fixture enumerates for the owner', () => {
  const r = open(path.join(fixtures, 'js-appended-access.jzm'), { key: keys.key });
  try {
    const v = r.versions();
    assert.equal(v.length, 2);
    assert.deepEqual(v.map((x) => x.version), [1, 0]);
  } finally {
    r.close();
  }
});
