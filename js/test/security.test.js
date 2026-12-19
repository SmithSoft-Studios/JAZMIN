// Fixes from the internal security review (TASKS S-4, docs/SECURITY-REVIEW.md section 7).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { JazminFormatError, JazminKey, JazminKeyError, JazminValidationError, open, openAsync, update, write } from '../src/index.js';

const columns = [{ name: 'id', type: 'int' }, { name: 'branch', type: 'string' }];
const rows = Array.from({ length: 10 }, (_, i) => ({ id: i, branch: i < 5 ? 'A' : 'B' }));

test('a password file asking for too few or too many iterations is refused before deriving the key', () => {
  const buf = write(null, rows, { columns, password: 'pw', kdfIterations: 1000 });
  for (const iterations of [0, 999, 10_000_001, 0xffffffff]) {
    const changed = Buffer.from(buf);
    changed.writeUInt32LE(iterations, 56); // preamble: kdf_iterations
    assert.throws(() => open(changed, { password: 'pw' }), (e) => e instanceof JazminFormatError && /password iterations/.test(e.message));
  }
  assert.throws(() => write(null, rows, { columns, password: 'pw', kdfIterations: 10_000_001 }), JazminValidationError);
});

test('an empty password, or one that is not text, is refused: the file would be written with no key', () => {
  for (const password of ['', 0, false, 5, {}]) {
    assert.throws(() => write(null, rows, { columns, password }), (error) => error instanceof JazminValidationError
      && error.message === 'password must be a non-empty string', JSON.stringify(password));
    assert.throws(() => write(null, rows, { columns, password, kdfIterations: 1000 }), JazminValidationError);
  }
  const file = path.join(os.tmpdir(), `jazmin-empty-password-${process.pid}.jzm`);
  try {
    // To a path too: no file is left, and one that was there is as it was.
    assert.throws(() => write(file, rows, { columns, password: '' }), JazminValidationError);
    assert.equal(fs.existsSync(file), false);
    write(file, rows, { columns, password: 'pw', kdfIterations: 1000 });
    const before = fs.readFileSync(file);
    assert.throws(() => write(file, rows, { columns, password: '' }), JazminValidationError);
    assert.deepEqual(fs.readFileSync(file), before);
  } finally {
    fs.rmSync(file, { force: true });
  }
  // No password is no password, as before: undefined and null.
  for (const password of [undefined, null]) {
    const reader = open(write(null, rows, { columns, password }));
    assert.equal(reader.encrypted, false);
    reader.close();
  }
});

test('an empty key or password given for a file with no key is refused, as one that is not empty is (spec 7.5)', async () => {
  const plain = write(null, rows, { columns });
  const refused = (error) => error instanceof JazminKeyError && error.message === 'A key was supplied but the file is not encrypted';
  for (const options of [{ password: '' }, { key: '' }, { password: 'pw' }, { key: JazminKey.generate() }, { key: '', password: '' }]) {
    assert.throws(() => open(plain, options), refused, JSON.stringify(Object.keys(options)));
    await assert.rejects(() => openAsync(plain, options), refused, JSON.stringify(Object.keys(options)));
  }
  // Nothing given is nothing given: left out, undefined or null.
  for (const options of [undefined, {}, { key: undefined, password: undefined }, { key: null, password: null }]) {
    const reader = open(plain, options);
    assert.equal(reader.rowCount, rows.length);
    reader.close();
  }
  // And for a file with a password, an empty one does not open it.
  const locked = write(null, rows, { columns, password: 'pw', kdfIterations: 1000 });
  assert.throws(() => open(locked, { password: '' }), JazminKeyError);
});

test('the signature and key-slot sections must be stored uncompressed and unencrypted', () => {
  const owner = JazminKey.generate();
  const buf = write(null, rows, { columns, key: owner, access: { partitionBy: 'branch', grants: [] } });
  const trailer = buf.subarray(buf.length - 44);
  const changed = (at) => {
    const copy = Buffer.from(buf);
    copy[at] = 2; // codec: brotli
    return copy;
  };
  assert.throws(() => open(changed(Number(trailer.readBigUInt64LE(24))), { key: owner }), /'signature' must be stored as is/);
  assert.throws(() => open(changed(Number(trailer.readBigUInt64LE(12))), { key: owner }), JazminFormatError); // the key-slot list is signed
});

test('a rewrite keeps the file permissions', { skip: process.platform === 'win32' && 'POSIX permissions' }, () => {
  const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-security-')), 'p.jzm');
  write(file, rows, { columns });
  fs.chmodSync(file, 0o600);
  update(file, { insert: [{ id: 10, branch: 'C' }] });
  assert.equal(fs.statSync(file).mode & 0o777, 0o600);
});

test('a table whose columns repeat a name is refused: one column\'s values would be given as the other\'s (spec 6.2)', () => {
  for (const name of ['column-duplicate-name.jzm', 'column-duplicate-name-shape.jzm']) {
    const file = new URL(`../../spec/fixtures/damaged/${name}`, import.meta.url);
    assert.throws(() => open(fs.readFileSync(file)).rows().next(), (error) => error instanceof JazminFormatError && /two columns are named/.test(error.message), name);
  }
});
