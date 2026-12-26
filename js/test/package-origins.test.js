// A file's package.allowedOrigins are checked by the writer (files.js), but a file written by another tool may
// hold entries that are not clean https origins. Readers and the server policy must not pass such entries into a
// document's Content-Security-Policy. The writer refuses them; the read side drops them.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';
import { test } from 'node:test';
import { createFileHandler, documentPolicy, open, write } from '../src/index.js';
import { decodeSection, encodeSection } from '../src/section.js';
import { decodeHeader, encodeHeader } from '../src/catalog.js';

const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-origins-'));
process.on('exit', () => fs.rmSync(temp, { recursive: true, force: true }));

/**
 * Writes a plain file with a page and one valid origin, then re-encodes only its header section so that the
 * stored package.allowedOrigins is `origins` (values a conformant writer would refuse). This is exactly what a
 * second, non-conformant writer of the format could produce; a round-trip with no change reads back unchanged.
 */
function fileWithStoredOrigins(origins) {
  const src = path.join(temp, `src-${Math.random()}.jzm`);
  write(src, [{ id: 1 }], {
    columns: [{ name: 'id', type: 'int' }],
    files: [{ path: 'index.html', type: 'text/html', content: Buffer.from('<!doctype html><p>hi') }],
    package: { entry: 'index.html', allowedOrigins: ['https://ok.example'] },
  });
  const buf = fs.readFileSync(src);
  const fileId = Buffer.from(buf.subarray(8, 24));
  const TRAILER = 44;
  const tr = buf.subarray(buf.length - TRAILER);
  const off = Number(tr.readBigUInt64LE(0));
  const len = tr.readUInt32LE(8);
  const header = decodeHeader(decodeSection(buf.subarray(off, off + len), { fileId, sectionId: 'header', plainFile: true }));
  const pkg = JSON.parse(header.files.package);
  pkg.allowedOrigins = origins;
  header.files.package = JSON.stringify(pkg);
  const section = encodeSection(encodeHeader(header), { codec: 'deflate', fileId, sectionId: 'header' });
  const out = Buffer.concat([buf.subarray(0, off), section, Buffer.alloc(TRAILER)]);
  const nt = out.subarray(out.length - TRAILER);
  nt.writeBigUInt64LE(BigInt(off), 0);
  nt.writeUInt32LE(section.length, 8);
  nt.writeUInt32LE(zlib.crc32(nt.subarray(0, 36)) >>> 0, 36);
  Buffer.from('JZM1', 'ascii').copy(nt, 40);
  const dst = path.join(temp, `file-${Math.random()}.jzm`);
  fs.writeFileSync(dst, out);
  return dst;
}

test('the craft helper round-trips a clean origin (so the test is faithful)', () => {
  const file = fileWithStoredOrigins(['https://ok.example']);
  const reader = open(file);
  assert.deepEqual(reader.package.allowedOrigins, ['https://ok.example']);
});

test('documentPolicy keeps only clean https origins', () => {
  const policy = documentPolicy(
    { allowedOrigins: ['https://api.example.com', 'http://plain.example', '*', 'evil', 'https://a.example; script-src *', 'https://b.example'] },
    { self: "'self'" },
  );
  const scriptSrc = policy.split('; ').filter((d) => d.startsWith('script-src'));
  assert.equal(scriptSrc.length, 1, 'no extra script-src directive is injected');
  assert.equal(scriptSrc[0], "script-src 'unsafe-inline' blob: 'self' https://api.example.com https://b.example");
  assert.ok(!policy.includes('http://plain.example'));
  assert.ok(!policy.includes(' *'));
  assert.ok(!policy.includes('evil'));
});

test('a reader drops package.allowedOrigins entries that are not clean https origins', () => {
  const file = fileWithStoredOrigins(['https://ok.example', 'http://plain.example', '*', 'evil', 'https://x.example; script-src https://attacker.example', 'https://two.example']);
  const reader = open(file);
  assert.deepEqual(reader.package.allowedOrigins, ['https://ok.example', 'https://two.example']);
});

test('createFileHandler serves a page whose CSP has no injected origin or directive', () => {
  const file = fileWithStoredOrigins(['https://ok.example; script-src https://attacker.example *']);
  const handle = createFileHandler(open(file), { origin: "'self'" });
  const csp = handle('index.html', { method: 'GET' }).headers['content-security-policy'];
  assert.ok(csp, 'the page has a Content-Security-Policy');
  assert.ok(!csp.includes('https://attacker.example'), 'the attacker origin is not in the policy');
  assert.equal(csp.split('; ').filter((d) => d.startsWith('script-src')).length, 1, 'no extra script-src directive');
});

test('a wildcard stored origin does not widen the served policy', () => {
  const file = fileWithStoredOrigins(['*']);
  const handle = createFileHandler(open(file), { origin: "'self'" });
  const csp = handle('index.html', { method: 'GET' }).headers['content-security-policy'];
  assert.ok(!/script-src[^;]*\*/.test(csp), 'script-src is not opened to every origin');
});
