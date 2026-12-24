import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { ByteWriter } from '../src/binary.js';
import { POSTINGS_ENCODING } from '../src/constants.js';
import { SortedIndexBuilder, writePostings } from '../src/indexes.js';
import { encodeBound } from '../src/stats.js';
import { compareKeys, encodeValue, keyId, normalizeValue, toKey } from '../src/types.js';

// The sorted index builder (TASKS P-5) must write exactly the pages it always has: the same keys in the same order,
// with the same postings, whatever order rows arrive in. Compared with the 1.0 builder, kept here as the reference.
// Mirrors IndexBuilderTests in the .NET tests.

class ReferenceBuilder {
  constructor(type) {
    this.type = type;
    this.entries = new Map();
  }

  add(rowId, value) {
    if (value === null) return;
    const key = toKey(this.type, value);
    if (Number.isNaN(key)) return;
    const id = keyId(key);
    let entry = this.entries.get(id);
    if (!entry) this.entries.set(id, (entry = { key, ids: [] }));
    entry.ids.push(rowId);
  }

  pages(pageBytes) {
    const sorted = [...this.entries.values()].sort((a, b) => compareKeys(a.key, b.key));
    const pages = [];
    const body = new ByteWriter(1024);
    let first;
    let count = 0;
    const flush = () => {
      const raw = new ByteWriter(body.length + 11);
      raw.byte(POSTINGS_ENCODING);
      raw.varUint(count);
      raw.bytes(body.buf.subarray(0, body.length));
      pages.push({ first: encodeBound(this.type, first), count, raw: raw.toBuffer() });
      body.length = 0;
      count = 0;
    };
    for (const { key, ids } of sorted) {
      if (count === 0) first = key;
      encodeValue(body, this.type, key);
      writePostings(body, ids);
      count++;
      if (body.length >= pageBytes) flush();
    }
    if (count > 0) flush();
    return pages;
  }
}

function seeded(seed) {
  let a = seed;
  return () => ((a = (a * 1103515245 + 12345) % 2147483648) / 2147483648);
}

const N = 20_000;
const random = seeded(7);
const int = (lo, hi) => lo + Math.floor(random() * (hi - lo));
const CASES = {
  'int': ['int', () => Array.from({ length: N }, () => int(-50_000, 50_000))],
  'int sorted': ['int', () => Array.from({ length: N }, (_, i) => i)],
  'int repeated': ['int', () => Array.from({ length: N }, (_, i) => (i % 9 === 0 ? null : i % 7))],
  'int big': ['int', () => Array.from({ length: N }, () => BigInt(int(0, 1000)) * 10n ** 15n + BigInt(int(0, 9)))],
  'float': ['float', () => Array.from({ length: N }, (_, i) => (i % 50 === 0 ? NaN : i % 51 === 0 ? -0 : i % 52 === 0 ? 0 : Math.round(random() * 100_000 - 50_000) / 100))],
  'string': ['string', () => Array.from({ length: N }, () => Array.from({ length: int(0, 6) }, () => ['a', 'B', 'z', 'é', '中', '😀'][int(0, 6)]).join(''))],
  'string sorted': ['string', () => Array.from({ length: N }, (_, i) => `ACC-${String(i).padStart(6, '0')}`)],
  'datetime': ['datetime', () => Array.from({ length: N }, () => new Date(Date.UTC(2025, 0, 1) + int(0, 500_000) * 60_000))],
  'bool': ['bool', () => Array.from({ length: N }, (_, i) => (i % 5 === 0 ? null : random() < 0.5))],
  'decimal': ['decimal', () => Array.from({ length: N }, () => (int(0, 2000) / 100).toFixed(random() < 0.5 ? 2 : 3))],
  // Almost in order (sorted runs, merged when the pages are written): rows appended after the rest, partitions
  // regrouped, the same keys in several runs, and the run count around the limit where the builder uses a table.
  'string, appended rows': ['string', () => [...Array.from({ length: N }, (_, i) => `r${String(i).padStart(6, '0')}`), 'r000005', 'r000010', 'a', 'zz']],
  'string, regrouped': ['string', () => Array.from({ length: 30 }, (_, b) => Array.from({ length: 500 }, (_, i) => `r${String(((b * 7) % 30) * 500 + i).padStart(6, '0')}`)).flat()],
  'int, keys repeated across runs': ['int', () => Array.from({ length: 20 }, () => Array.from({ length: 300 }, (_, i) => Math.floor(i / 3))).flat()],
  ...Object.fromEntries([31, 32, 33, 40].map((runs) => [`int, ${runs} runs`, ['int', () => Array.from({ length: runs }, (_, r) => Array.from({ length: 100 }, (_, i) => (i * runs + r) % 2500)).flat()]])),
  'decimal forms, almost in order': ['decimal', () => Array.from({ length: N }, (_, i) => (Math.floor(i / 2) / 100).toFixed(i % 3 === 0 ? 2 : 3)).concat(['1.5', '1.50', '1.500', '0.10', '0.1'])],
  'decimal forms in runs': ['decimal', () => Array.from({ length: 5 }, (_, r) => Array.from({ length: 400 }, (_, i) => (i / 100).toFixed(2 + ((i + r) % 3)))).flat()],
};

for (const [name, [type, make]] of Object.entries(CASES)) {
  test(`index builder: pages equal the reference builder's (${name})`, () => {
    const values = make().map((v) => (v === null ? null : normalizeValue(type, v, 'x')));
    const builder = new SortedIndexBuilder(type);
    const reference = new ReferenceBuilder(type);
    const nulls = [];
    values.forEach((v, row) => {
      builder.add(row, v);
      reference.add(row, v);
      if (v === null) nulls.push(row);
    });
    for (const pageBytes of [64, 4096, 1 << 20]) {
      const expected = reference.pages(pageBytes);
      const actual = [...builder.pages(pageBytes)];
      assert.equal(actual.length, expected.length, `${pageBytes}`);
      actual.forEach((page, i) => {
        assert.deepEqual(Buffer.from(page.first), Buffer.from(expected[i].first), `page ${i} first`);
        assert.equal(page.count, expected[i].count, `page ${i} count`);
        assert.ok(Buffer.from(page.raw).equals(Buffer.from(expected[i].raw)), `page ${i} bytes (${pageBytes})`);
      });
    }
    assert.deepEqual(builder.nulls, nulls);
  });
}

// V8 refuses a Map more than 2²³ entries (Node 24: "Map maximum size exceeded"). Keys in no particular order use the
// builder's lookup table, which held one entry per distinct key, so a sorted index on a column with more distinct values
// than that failed (25,000,000 rows sorted by id, an index on name). Its tables now go on in further Maps.
test('index builder: more distinct keys in no particular order than one Map holds', () => {
  const n = 9_000_000;
  const builder = new SortedIndexBuilder('int');
  for (let row = 0; row < n; row++) builder.add(row, (row * 7_919) % n); // 7,919 is prime: every key once, out of order
  let count = 0;
  for (const page of builder.pages(1 << 20)) count += page.count;
  assert.equal(count, n);
});

// The same path with a small limit, compared byte for byte with the reference builder.
for (const [name, [type, make]] of Object.entries({
  'int, table mode': ['int', () => Array.from({ length: N }, () => int(-50_000, 50_000))],
  'string, table mode': ['string', () => Array.from({ length: N }, (_, i) => `k${(i * 7919) % N}`)],
  'int, repeated keys in one run': ['int', () => Array.from({ length: N }, (_, i) => Math.floor(i / 2))],
  'int, repeated keys across runs': ['int', () => Array.from({ length: 40 }, () => Array.from({ length: 500 }, (_, i) => Math.floor(i / 2))).flat()],
})) {
  test(`index builder: tables past their limit give the reference builder's pages (${name})`, () => {
    const values = make();
    const builder = new SortedIndexBuilder(type, 1000);
    const reference = new ReferenceBuilder(type);
    values.forEach((v, row) => {
      builder.add(row, v);
      reference.add(row, v);
    });
    for (const pageBytes of [64, 1 << 20]) {
      const expected = reference.pages(pageBytes);
      const actual = [...builder.pages(pageBytes)];
      assert.equal(actual.length, expected.length);
      actual.forEach((page, i) => assert.ok(Buffer.from(page.raw).equals(Buffer.from(expected[i].raw)), `page ${i} (${pageBytes})`));
    }
  });
}

// Bounded memory (issue #186): past `spillEntries` entries the builder writes its sorted entries to a temporary file
// (encrypted with a key made for it and never kept) and starts again; pages() merges the files. The pages must be the
// ones the reference builder writes, byte for byte, and no file may be left or readable.
const spillDirs = () => fs.readdirSync(os.tmpdir()).filter((n) => n.startsWith('jazmin-index-')).length;

for (const [name, [type, make]] of Object.entries(CASES)) {
  test(`index builder: spilled to temporary files, pages equal the reference builder's (${name})`, () => {
    const before = spillDirs();
    const values = make().map((v) => (v === null ? null : normalizeValue(type, v, 'x')));
    const builder = new SortedIndexBuilder(type, Infinity, { spillEntries: 997 });
    const reference = new ReferenceBuilder(type);
    values.forEach((v, row) => {
      builder.add(row, v);
      reference.add(row, v);
    });
    for (const pageBytes of [64, 4096]) {
      const expected = reference.pages(pageBytes);
      const actual = [...builder.pages(pageBytes)];
      assert.equal(actual.length, expected.length, `${pageBytes}`);
      actual.forEach((page, i) => {
        assert.deepEqual(Buffer.from(page.first), Buffer.from(expected[i].first), `page ${i} first`);
        assert.ok(Buffer.from(page.raw).equals(Buffer.from(expected[i].raw)), `page ${i} bytes (${pageBytes})`);
      });
    }
    builder.close();
    assert.equal(spillDirs(), before, 'the temporary files are deleted');
  });
}

test('index builder: spilled text keeps lone surrogates, which UTF-8 would turn into U+FFFD', () => {
  // Single UTF-16 code units of an emoji: as UTF-8 both halves read back as U+FFFD, and the runs would not merge.
  const units = ['a', '\u00e9', '\ud83d', '\ude00', '\ud83d\ude00', '\u4e2d'];
  const values = Array.from({ length: 5000 }, (_, i) => Array.from({ length: 1 + (i % 4) }, (_, k) => units[(i * 7 + k * 3) % units.length]).join(''));
  const builder = new SortedIndexBuilder('string', Infinity, { spillEntries: 300 });
  const reference = new ReferenceBuilder('string');
  values.forEach((v, row) => {
    builder.add(row, v);
    reference.add(row, v);
  });
  try {
    const expected = reference.pages(64);
    const actual = [...builder.pages(64)];
    assert.equal(actual.length, expected.length);
    actual.forEach((page, i) => assert.ok(Buffer.from(page.raw).equals(Buffer.from(expected[i].raw)), `page ${i}`));
  } finally {
    builder.close();
  }
});

test('index builder: spilled entries are not readable on disk, and close() deletes them unread', () => {
  const ours = new Set(fs.readdirSync(os.tmpdir()).filter((n) => n.startsWith('jazmin-index-')));
  const builder = new SortedIndexBuilder('string', Infinity, { spillEntries: 100 });
  for (let row = 0; row < 1000; row++) builder.add(row, `secret-${String((row * 7919) % 1000).padStart(4, '0')}`);
  const dirs = fs.readdirSync(os.tmpdir()).filter((n) => n.startsWith('jazmin-index-') && !ours.has(n));
  assert.equal(dirs.length, 1);
  const files = dirs.flatMap((d) => fs.readdirSync(path.join(os.tmpdir(), d)).map((f) => path.join(os.tmpdir(), d, f)));
  assert.ok(files.length >= 9, `${files.length} runs`);
  for (const file of files) {
    const bytes = fs.readFileSync(file);
    assert.equal(bytes.includes(Buffer.from('secret-')) || bytes.includes(Buffer.from('secret-', 'utf16le')), false, 'no key is written readable');
  }
  builder.close();
  assert.ok(files.every((file) => !fs.existsSync(file)));
});

// The system may take only a part of the bytes it is given to write, and says so by the count it gives back, with no
// error (issue #546). A run written so was short, or had bytes in the wrong place, and was read back as other entries.
test('index builder: a run is written until every byte is written', (t) => {
  const writeSync = fs.writeSync;
  const values = Array.from({ length: 5000 }, (_, i) => `key ${String((i * 7919) % 1700).padStart(5, '0')}`);
  const reference = new ReferenceBuilder('string');
  values.forEach((v, row) => reference.add(row, v));
  const expected = reference.pages(4096);
  for (const part of [1, 7, 1000, 262_144]) {
    const builder = new SortedIndexBuilder('string', Infinity, { spillEntries: 300 });
    // Every write takes at most `part` bytes of what it is given.
    const writes = t.mock.method(fs, 'writeSync', (fd, buffer, offset, length, position) => {
      const count = length ?? buffer.length - (offset ?? 0);
      return writeSync(fd, buffer, offset ?? 0, Math.min(part, count), position ?? null);
    });
    try {
      values.forEach((v, row) => builder.add(row, v));
      assert.ok(writes.mock.callCount() > 5, `${part}: runs were written (${writes.mock.callCount()} writes)`);
      writes.mock.restore();
      const actual = [...builder.pages(4096)];
      assert.equal(actual.length, expected.length, `${part} bytes at a time`);
      actual.forEach((page, i) => assert.ok(Buffer.from(page.raw).equals(Buffer.from(expected[i].raw)), `${part} bytes at a time: page ${i}`));
    } finally {
      writes.mock.restore();
      builder.close();
    }
  }
  // A part is taken and then the disk is full: the error of the system, and not a run that is short.
  const full = Object.assign(new Error('ENOSPC: no space left on device, write'), { code: 'ENOSPC' });
  const builder = new SortedIndexBuilder('string', Infinity, { spillEntries: 300 });
  let seen = 0;
  const writes = t.mock.method(fs, 'writeSync', (fd, buffer, offset, length, position) => {
    if (seen++ > 0) throw full;
    return writeSync(fd, buffer, offset ?? 0, 10, position ?? null);
  });
  try {
    assert.throws(() => values.forEach((v, row) => builder.add(row, v)), (error) => error === full);
  } finally {
    writes.mock.restore();
    builder.close();
  }
});
