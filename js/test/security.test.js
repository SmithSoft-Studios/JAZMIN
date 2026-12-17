// Fixes from the internal security review (TASKS S-4, docs/SECURITY-REVIEW.md section 7).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { JazminFormatError, JazminKey, JazminValidationError, open, update, write } from '../src/index.js';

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
