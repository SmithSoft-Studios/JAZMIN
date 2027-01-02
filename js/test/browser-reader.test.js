// The browser reader (js/browser/jazmin-browser.js, used by the viewer) returns exactly what this library returns, for
// the shared fixtures written by both libraries: every key, embedded files, several tables, appended files.
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { JazminAccessKey, JazminKey, append, exportString, issueFileUnlockToken, issueUnlockToken, open, write } from '../src/index.js';
import { crc32 } from '../src/binary.js';
import { JazminFormatError } from '../src/errors.js';
import { fingerprint } from '../src/keys.js';
import '../browser/jazmin-browser.js';

const { JazminBrowser } = globalThis;
const dir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../spec/fixtures');
const keys = JSON.parse(fs.readFileSync(path.join(dir, 'keys.json'), 'utf8'));
const fixture = (name) => fs.readFileSync(path.join(dir, name));

/** Comparable form of a row value (inside lists and objects too: nested columns). */
const plain = (v) => (v instanceof Date ? v.toISOString() : v instanceof Uint8Array ? Buffer.from(v).toString('base64') : typeof v === 'bigint' ? `${v}n`
  : Array.isArray(v) ? v.map(plain)
    : v !== null && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, plain(x)])) : v);
const rowsOf = (rows) => rows.map((r) => Object.fromEntries(Object.entries(r).map(([k, v]) => [k, plain(v)])));

async function browserRows(reader, filter) {
  const rows = [];
  for await (const row of reader.find(filter)) rows.push(row);
  return rowsOf(rows);
}

function nodeOptions(name, keyName) {
  if (keyName) {
    const options = { key: keys[keyName], accessState: false };
    if (keyName === 'carol') options.unlockToken = issueUnlockToken(path.join(dir, name), keys.key, JazminAccessKey.parse(keys.carol));
    return options;
  }
  if (name.endsWith('-key.jzm') || name.endsWith('-changes.jzm')) return { key: keys.key }; // change files: sealed with the file's key
  if (name.endsWith('-password.jzm')) return { password: keys.password };
  return {};
}

// -enriched fixtures are access-controlled but do not use the -access suffix (they carry a file's per-group actions
// and page, spec 6.8); they have dedicated coverage in interop.test.js, so the generic no-key loop skips them.
const files = fs.readdirSync(dir).filter((f) => f.endsWith('.jzm') && !f.includes('brotli') && !f.includes('-enriched'));
for (const name of files) {
  // A master key is refused for shared files in browsers (see below): those are read with access keys.
  const keyNames = !name.endsWith('-access.jzm') ? [null] : name.includes('many-partitions') ? ['bob', 'sally'] : ['bob', 'sally', 'carol', 'erin'];
  for (const keyName of keyNames) {
    test(`browser reader: ${name}${keyName ? ` with ${keyName}'s key` : ''} matches the library`, async () => {
      const options = nodeOptions(name, keyName);
      const expected = open(path.join(dir, name), options);
      // A Blob is read in slices, as a File from a file picker is.
      const reader = await JazminBrowser.open(new Blob([fixture(name)]), { key: options.key, password: options.password, unlockToken: options.unlockToken });
      try {
        assert.deepEqual(reader.tables, expected.tables);
        assert.deepEqual(reader.columns.map((c) => [c.name, c.type]), expected.columns.map((c) => [c.name, c.type]));
        assert.deepEqual(reader.metadata, expected.metadata);
        if (expected.access) assert.deepEqual(reader.access.visibleColumnGroups, expected.access.visibleColumnGroups);
        assert.equal(reader.rowCount, expected.rowCount);
        assert.equal(reader.hiddenRowCount, expected.hiddenRowCount);
        assert.deepEqual(await browserRows(reader), rowsOf([...expected.rows()]));
        assert.deepEqual(reader.package, expected.package);
        const list = await reader.files();
        assert.deepEqual(list.map((f) => [f.path, f.size, f.sha256, f.actions]), expected.files.map((f) => [f.path, f.size, f.sha256, f.actions]).sort());
        for (const f of list) {
          // A file behind a lock (spec 6.8.1) is refused by both until its lock is opened.
          if (f.lock && !f.lock.unlocked) {
            await assert.rejects(reader.readFile(f.path), { name: 'JazminFileLockedError' }, f.path);
            assert.throws(() => expected.readFile(f.path), { name: 'JazminFileLockedError' }, f.path);
          } else assert.ok(Buffer.from(await reader.readFile(f.path)).equals(expected.readFile(f.path)), f.path);
        }
        if (reader.tables.length > 1) {
          const other = await reader.openTable(reader.tables[1]);
          const expectedOther = expected.openTable(reader.tables[1]);
          assert.deepEqual(await browserRows(other), rowsOf([...expectedOther.rows()]));
          expectedOther.close();
        }
      } finally {
        expected.close();
      }
    });
  }
}

test('browser reader: filters give the same rows as the library', async () => {
  const reader = await JazminBrowser.open(fixture('js-plain.jzm'));
  const expected = open(path.join(dir, 'js-plain.jzm'));
  for (const filter of [
    { country: 'BW' }, { name: { icontains: 'johnson' } }, { score: { gt: 50 }, active: true }, { id: { gt: '9007199254740992' } },
    { balance: { gte: '100.5', lt: 200 } }, { joined: { gte: '2015-03-01T00:00:00.000Z', lt: '2015-03-05T00:00:00.000Z' } },
    { or: [{ country: null }, { name: { startsWith: 'Person 1' } }] }, { not: { country: { in: ['ZA', 'NA'] } } }, { country: { ne: 'ZA' } },
  ]) {
    assert.deepEqual(await browserRows(reader, filter), rowsOf([...expected.find(filter)]), JSON.stringify(filter));
  }
  assert.equal((await reader.query({ country: 'ZA' }, { offset: 2, limit: 3 })).rows.length, 3);
  assert.equal((await reader.query({ country: 'ZA' })).total, expected.count({ country: 'ZA' }));
  await assert.rejects(reader.query({ nope: 1 }), /unknown column 'nope'/);
  expected.close();
});

test('browser reader: a master key is refused for every shared file, and one-key files still open with theirs', async () => {
  for (const name of files.filter((f) => f.endsWith('-access.jzm'))) {
    await assert.rejects(JazminBrowser.open(new Blob([fixture(name)]), { key: keys.key }), /A master key can't be used in a browser for a shared file/, name);
  }
  const keyFile = await JazminBrowser.open(new Blob([fixture('js-key.jzm')]), { key: keys.key });
  assert.ok(keyFile.rowCount > 0);
});

test('browser reader: plans queries as the library does, reading the same chunks (issue #10)', async () => {
  // explain({ analyze }) in both readers, each freshly opened: index lookups, statistics, scans and offsets.
  for (const [name, filter, options] of [
    ['js-paged-key.jzm', { id: 7 }, {}],
    ['js-paged-key.jzm', { country: 'NA' }, { select: ['id'] }],
    ['js-paged-key.jzm', { score: { gt: 50 } }, { select: ['id'] }],
    ['js-paged-key.jzm', null, { offset: 100, limit: 10 }],
    ['js-paged-key.jzm', { name: { contains: 'son' } }, {}],
    ['js-paged-key.jzm', { joined: { gte: '2015-03-01T00:00:00.000Z', lt: '2015-03-05T00:00:00.000Z' } }, {}],
    ['js-paged-key.jzm', { id: { gte: 100 }, active: true }, { offset: 70, limit: 20 }],
    ['js-access.jzm', { score: { gt: 50 } }, { select: ['id'] }],
    ['js-access.jzm', null, { offset: 100, limit: 10 }],
  ]) {
    const access = name.endsWith('-access.jzm');
    const libraryOptions = nodeOptions(name, access ? 'bob' : null);
    const library = open(path.join(dir, name), libraryOptions);
    const { ms: libraryMs, ...expected } = library.explain(filter, { analyze: true, ...options });
    library.close();
    const reader = await JazminBrowser.open(new Blob([fixture(name)]), { key: libraryOptions.key });
    const { ms, ...actual } = await reader.explain(filter, { analyze: true, ...options });
    // An access-controlled file's partition directories are read when the browser reader opens it, and when the
    // library first needs them: compare bytes only for the other files.
    if (access) delete expected.bytesRead, delete actual.bytesRead;
    assert.deepEqual(actual, expected, `${name} ${JSON.stringify(filter)} ${JSON.stringify(options)}`);
    assert.ok(ms >= 0 && libraryMs >= 0);
  }
});

test('browser reader: plans text searches as the library does, before and after an append (two index segments)', async () => {
  // 'often' in every other row (spread: scanned), 'seldom' in every 5,000th, 'early' in the first 6,000 (together).
  const row = (i) => ({ id: i, text: `n${i}${i % 2 ? '' : ' often'}${i % 5000 ? '' : ' seldom'}${i < 6000 ? ' early' : ''}` });
  const columns = [{ name: 'id', type: 'int', nullable: false, index: 'sorted' }, { name: 'text', type: 'string', index: 'trigram' }];
  const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-text-')), 'text.jzm');
  write(file, Array.from({ length: 12_000 }, (_, i) => row(i)), { columns, chunkRows: 500 });
  const filters = [
    { text: { contains: 'often' } },
    { text: { contains: 'seldom' } },
    { text: { contains: 'early' } },
    { or: [{ text: { contains: 'often' } }, { text: { contains: 'seldom' } }] },
    { text: { icontains: 'Often' }, id: { in: [2, 4000, 11_001] } },
  ];
  for (const appended of [false, true]) {
    if (appended) append(file, { insert: Array.from({ length: 8000 }, (_, i) => row(12_000 + i)) });
    const library = open(file);
    const reader = await JazminBrowser.open(new Blob([fs.readFileSync(file)]));
    try {
      for (const filter of filters) {
        const { ms: libraryMs, ...expected } = library.explain(filter, { analyze: true });
        const { ms, ...actual } = await reader.explain(filter, { analyze: true });
        assert.deepEqual(actual, expected, `${appended} ${JSON.stringify(filter)}`);
      }
      assert.deepEqual(filters.slice(0, 3).map((f) => library.explain(f).strategy), ['scan', 'index', 'index'], `${appended}`);
    } finally {
      library.close();
    }
  }
});

test('browser reader: query({ total: false }) reads only the page, and count() matches the library', async () => {
  const reader = await JazminBrowser.open(new Blob([fixture('js-paged-key.jzm')]), { key: keys.key });
  const library = open(path.join(dir, 'js-paged-key.jzm'), { key: keys.key });
  const page = await reader.query({ country: 'ZA' }, { offset: 2, limit: 3, total: false });
  assert.deepEqual([Object.keys(page), page.rows.length], [['rows'], 3]);
  for (const filter of [{ country: 'ZA' }, { id: { gte: 100 } }, { score: { gt: 0 } }, { not: { country: 'NA' } }, { country: null }]) {
    assert.equal(await reader.count(filter), library.count(filter), JSON.stringify(filter));
  }
  // eq / ne null mean isNull, as in the library; an unknown selected column is an error.
  assert.deepEqual(await browserRows(reader, { country: { eq: null } }), rowsOf([...library.find({ country: { eq: null } })]));
  assert.deepEqual(await browserRows(reader, { country: { ne: null } }), rowsOf([...library.find({ country: { ne: null } })]));
  await assert.rejects(async () => {
    for await (const _ of reader.find(null, { select: ['nope'] }));
  }, /Unknown column 'nope' in select/);
  library.close();
});

test('browser reader: NaN never equals or orders against a value, as in the library', async () => {
  const bytes = write(null, [{ id: 1, score: 5 }, { id: 2, score: NaN }, { id: 3, score: 7 }, { id: 4, score: null }], {
    columns: [{ name: 'id', type: 'int' }, { name: 'score', type: 'float' }],
  });
  const reader = await JazminBrowser.open(new Blob([bytes]));
  const library = open(bytes);
  for (const filter of [{ score: 5 }, { score: { ne: 5 } }, { score: { gte: 6 } }, { score: { lte: 6 } }, { score: { in: [5, 7] } }, { score: { gt: 0, lt: 10 } }]) {
    assert.deepEqual(await browserRows(reader, filter), rowsOf([...library.find(filter)]), JSON.stringify(filter));
    assert.equal(await reader.count(filter), library.count(filter), JSON.stringify(filter));
  }
});

test('browser reader: count() takes exact index answers without reading rows, as the library does (issue #16)', async () => {
  const columns = [
    { name: 'id', type: 'int', nullable: false, index: 'sorted' },
    { name: 'section', type: 'string', nullable: false, index: 'sorted' },
    { name: 'score', type: 'float', index: 'sorted' },
  ];
  const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-browser-count-')), 'indexed.jzm');
  write(file, Array.from({ length: 1000 }, (_, i) => ({ id: i, section: `S${Math.floor(i / 100)}`, score: i % 7 === 0 ? NaN : i / 10 })), { columns, sortedBy: ['id'], chunkRows: 64 });
  append(file, { delete: { section: 'S5', id: { lt: 520 } } });
  const bytes = fs.readFileSync(file);
  let read = 0;
  class CountingBlob extends Blob {
    slice(start = 0, end = this.size, type) {
      read += Math.max(0, Math.min(end, this.size) - start);
      return super.slice(start, end, type);
    }
  }
  const reader = await JazminBrowser.open(new CountingBlob([bytes]));
  const library = open(file);
  for (const filter of [
    { section: 'S5' }, { section: { in: ['S3', 'S10', null] } }, { section: { gte: 'S3', lt: 'S6' } }, { section: { startsWith: 'S1' } },
    { section: { ne: 'S2' } }, { score: 0 }, { score: { gte: 10, lt: 20 } }, { score: { gt: NaN } }, { section: 'S5', score: { gt: 55 } },
  ]) assert.equal(await reader.count(filter), library.count(filter), JSON.stringify(filter));
  library.close();
  const filter = { section: { in: ['S2', 'S7'] } };
  const counter = await JazminBrowser.open(new CountingBlob([bytes]));
  read = 0;
  assert.equal(await counter.count(filter), 200);
  const counted = read;
  const finder = await JazminBrowser.open(new CountingBlob([bytes]));
  read = 0;
  assert.equal((await browserRows(finder, filter)).length, 200);
  assert.ok(counted < read / 2, `count read ${counted} bytes, find ${read}`);
});

test('browser reader: keys are checked, and an online key asks for its unlock token', async () => {
  const { JazminKeyError, JazminUnlockRequiredError } = JazminBrowser;
  await assert.rejects(JazminBrowser.open(fixture('js-key.jzm')), JazminKeyError);
  await assert.rejects(JazminBrowser.open(fixture('js-key.jzm'), { key: `${keys.key.slice(0, -2)}xx` }), /checksum|wrong length/);
  await assert.rejects(JazminBrowser.open(fixture('js-plain.jzm'), { key: keys.key }), /not encrypted/);
  await assert.rejects(JazminBrowser.open(fixture('js-access.jzm'), { key: JazminKey.generate().toString() }), /A master key can't be used in a browser/);
  await assert.rejects(JazminBrowser.open(fixture('js-access.jzm'), { key: JazminKey.generate().createAccessKey().toString() }), /not signed by the owner/);
  const error = await JazminBrowser.open(fixture('js-access.jzm'), { key: keys.carol }).catch((e) => e);
  assert.ok(error instanceof JazminUnlockRequiredError);
  assert.match(error.keyId, /^[0-9a-f]{16}$/);
  await assert.rejects(JazminBrowser.open(fixture('js-brotli.jzm')), /Brotli/);
});

test('browser reader reports the visible column groups as the library does', async () => {
  const owner = JazminKey.generate();
  const key = owner.createAccessKey();
  const bytes = write(null, [{ id: 1 }], {
    columns: [{ name: 'id', type: 'int' }],
    key: owner,
    access: { grants: [{ key }] },
  });
  const library = open(bytes, { key: key.toString(), accessState: false });
  const browser = await JazminBrowser.open(new Uint8Array(bytes), { key: key.toString() });
  try {
    assert.deepEqual(browser.access.visibleColumnGroups, library.access.visibleColumnGroups);
    assert.deepEqual(browser.access.visibleColumnGroups, ['*']);
  } finally {
    library.close();
  }
});

test("an owner key that isn't a point on the curve is an invalid owner signature, in both readers", async () => {
  // The signature section names the owner's public key; an access key whose fingerprint matches it reaches the check.
  const bytes = Buffer.from(fixture('js-access.jzm'));
  const t = bytes.length - 44;
  const at = Number(bytes.readBigUInt64LE(t + 24));
  const length = bytes.readUInt32LE(t + 32);
  const point = Buffer.concat([Buffer.from([4]), Buffer.alloc(64, 1)]);
  point.copy(bytes, at + 16);
  bytes.writeUInt32LE(crc32(bytes.subarray(at + 16, at + length)), at + 12);
  const key = new JazminAccessKey(crypto.randomBytes(32), fingerprint(point));
  assert.throws(() => open(bytes, { key }), (e) => e instanceof JazminFormatError && /owner signature is invalid/.test(e.message));
  await assert.rejects(JazminBrowser.open(bytes, { key: key.toString() }), (e) => e.name === 'JazminFormatError' && /owner signature is invalid/.test(e.message));
});

test('browser reader: damaged files fail with a JazminError', async () => {
  const damaged = path.join(dir, 'damaged');
  for (const name of fs.readdirSync(damaged)) {
    try {
      const reader = await JazminBrowser.open(fs.readFileSync(path.join(damaged, name)));
      for await (const row of reader.find()) assert.ok(row);
      for (const f of await reader.files()) await reader.readFile(f.path);
    } catch (error) {
      assert.ok(error instanceof JazminBrowser.JazminError, `${name}: ${error.stack}`);
    }
  }
});

test('browser reader: a table whose columns repeat a name is refused (spec 6.2)', async () => {
  // Found by the long fuzz run: with two columns named alike, one column's values were given as the other's.
  await assert.rejects(JazminBrowser.open(fs.readFileSync(path.join(dir, 'damaged', 'column-duplicate-name.jzm'))).then((r) => r.find().next()),
    (error) => error instanceof JazminBrowser.JazminError && /two columns are named 'name'/.test(error.message));
});

test('the browser reader reads integers and dates at the edges of a safe number exactly, as the library does', async () => {
  // Varints of up to 7 bytes (49 bits) are read as numbers, longer ones as BigInts; delta sums switch at ±2^53.
  const ints = [0, 1, -1, 2 ** 49 - 1, 2 ** 49, 2 ** 49 + 1, -(2 ** 49), 2 ** 53 - 1, -(2 ** 53 - 1), 2n ** 53n, -(2n ** 53n), 2n ** 60n,
    -(2n ** 63n), 2n ** 63n - 1n, 123456789, -987654321];
  const dates = [new Date(-62135596800000), new Date(253402300799999), new Date(0), new Date(Date.UTC(2026, 9, 7))];
  const rows = ints.map((n, i) => ({ id: i, n, at: dates[i % dates.length] }));
  const sorted = [...rows].sort((a, b) => (BigInt(a.n) < BigInt(b.n) ? -1 : BigInt(a.n) > BigInt(b.n) ? 1 : 0));
  const columns = [{ name: 'id', type: 'int' }, { name: 'n', type: 'int' }, { name: 'at', type: 'datetime' }];
  for (const [name, data, options] of [['plain', rows, {}], ['sorted by n (delta)', sorted, { sortedBy: ['n'] }]]) {
    const bytes = write(null, data, { columns, ...options });
    const expected = [...open(bytes).rows()];
    const reader = await JazminBrowser.open(new Blob([bytes]));
    assert.deepEqual(await browserRows(reader), rowsOf(expected), name);
    const arrays = await reader.columnArrays(null, { select: ['at'] });
    assert.deepEqual([...arrays.values.at], expected.map((r) => r.at.getTime()), name);
  }
});

test('browser reader: filters on nested columns select the rows nested-filters.json lists, from either writer', async (t) => {
  const filters = JSON.parse(fs.readFileSync(path.join(dir, 'nested-filters.json'), 'utf8'));
  for (const name of ['js-nested.jzm', 'dotnet-nested.jzm']) {
    if (!fs.existsSync(path.join(dir, name))) {
      t.diagnostic(`${name} not written yet`);
      continue;
    }
    const reader = await JazminBrowser.open(new Blob([fixture(name)]));
    for (const { filter, ids } of filters) {
      const found = [];
      for await (const row of reader.find(filter)) found.push(row.id);
      assert.deepEqual(found, ids, `${name}: ${JSON.stringify(filter)}`);
      const selected = []; // the filter's nested columns decoded with only the fields it reads
      for await (const row of reader.find(filter, { select: ['id'] })) selected.push(row.id);
      assert.deepEqual(selected, ids);
      assert.equal(await reader.count(filter), ids.length);
    }
  }
});

test('browser reader: filters on nested columns skip, read and decode as the library does', async () => {
  // Values that grow with the id, so each chunk of 32 rows holds its own range of them (10 chunks).
  const columns = [
    { name: 'id', type: 'int', nullable: false },
    {
      name: 'staff', type: 'list', item: {
        type: 'object', fields: [
          { name: 'name', type: 'string' }, { name: 'badge', type: 'int' }, { name: 'bio', type: 'string' },
          { name: 'tags', type: 'list', item: { type: 'string' } },
        ],
      },
    },
    { name: 'head', type: 'object', fields: [{ name: 'city', type: 'string' }, { name: 'zip', type: 'string' }] },
  ];
  const rows = Array.from({ length: 320 }, (_, i) => ({
    id: i,
    staff: i % 9 === 0 ? null : [{ name: `S${i}`, badge: i, bio: `bio ${i}`, tags: ['a', `t${i % 3}`] }, { name: `T${i}`, badge: i + 1, bio: null, tags: [] }],
    head: i % 7 === 0 ? null : { city: `C${Math.floor(i / 32)}`, zip: `${1000 + i}` },
  }));
  const bytes = write(null, rows, { columns, chunkRows: 32 });
  for (const [filter, options] of [
    [{ staff: { any: { badge: 100 } } }, { select: ['id'] }],
    [{ staff: { any: { badge: { gt: 300 }, name: { lt: 'T' } } } }, {}],
    [{ staff: { all: { tags: { any: 'a' } } } }, { select: ['id', 'head'] }],
    [{ head: { match: { city: 'C5' } } }, { select: ['id'] }],
    [{ or: [{ staff: { any: { badge: 5 } } }, { head: { match: { zip: '1300' } } }] }, { select: ['id'] }],
    [{ not: { staff: { any: { bio: null } } } }, { select: ['id'] }],
  ]) {
    const library = open(bytes);
    const { ms: libraryMs, ...expected } = library.explain(filter, { analyze: true, ...options });
    const reader = await JazminBrowser.open(new Blob([bytes]));
    const { ms, ...actual } = await reader.explain(filter, { analyze: true, ...options });
    assert.deepEqual(actual, expected, JSON.stringify(filter));
    assert.ok(ms >= 0 && libraryMs >= 0);
    const found = [];
    for await (const row of reader.find(filter, options)) found.push(row);
    assert.deepEqual(rowsOf(found), rowsOf([...library.find(filter, options)]), JSON.stringify(filter));
    assert.equal(await reader.count(filter), library.count(filter));
    library.close();
  }
});

test('browser reader: filtered reads return what the library returns, when few rows of a chunk match or many do', async () => {
  // Every column type, chunks of 128 rows; filters matching a row or two per chunk (by index candidates and by scan),
  // and many.
  const columns = [
    { name: 'id', type: 'int', nullable: false },
    { name: 'name', type: 'string', index: 'sorted' },
    { name: 'note', type: 'string' },
    { name: 'amount', type: 'decimal' },
    { name: 'doc', type: 'json' },
    { name: 'blob', type: 'binary' },
    { name: 'score', type: 'float' },
    { name: 'flag', type: 'bool' },
    { name: 'at', type: 'datetime' },
    { name: 'tags', type: 'list', item: { type: 'string' } },
    { name: 'code', type: 'string', index: 'sorted' }, // 1 row in 97
  ];
  const rows = Array.from({ length: 600 }, (_, i) => ({
    id: i,
    name: i % 7 === 0 ? null : `name ${i % 13}`,
    note: i % 5 === 0 ? null : `note ${i} ${'x'.repeat(i % 9)}`,
    amount: i % 6 === 0 ? null : `${i}.${String(i % 100).padStart(2, '0')}`,
    doc: i % 4 === 0 ? null : { i },
    blob: i % 8 === 0 ? null : Buffer.from([i & 255, 7]),
    score: i % 9 === 0 ? null : i / 3,
    flag: i % 2 === 0,
    at: i % 10 === 0 ? null : new Date(Date.UTC(2026, 0, 1) + i * 3_600_000),
    tags: i % 11 === 0 ? null : [`t${i % 4}`, `u${i}`],
    code: `c${i % 97}`,
  }));
  const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-few-')), 'rows.jzm');
  write(file, rows, { columns, chunkRows: 128 });
  append(file, { delete: { id: 102 } });
  const filters = [
    { id: { in: [3, 33, 50, 299] } }, { code: 'c5' }, { code: { in: ['c5', 'c9'] }, flag: true }, { name: 'name 4' },
    { amount: { gt: '100' } }, { note: { contains: 'xxxxxxx' } }, { not: { flag: true } },
  ];
  const library = open(file);
  const reader = await JazminBrowser.open(new Blob([fs.readFileSync(file)]));
  try {
    for (const filter of filters) {
      const label = JSON.stringify(filter);
      assert.deepEqual(await browserRows(reader, filter), rowsOf([...library.find(filter)]), label);
      for (const options of [{ select: ['note', 'tags', 'at'], limit: 1000 }, { offset: 1, limit: 3 }]) {
        const page = await reader.query(filter, { ...options, total: false });
        assert.deepEqual(rowsOf(page.rows), rowsOf([...library.find(filter, options)]), `${label} ${JSON.stringify(options)}`);
      }
      const select = ['id', 'note', 'amount', 'score', 'flag', 'at'];
      const arrays = await reader.columnArrays(filter, { select, offset: 1, limit: 8 });
      const want = library.columnArrays(filter, { select, offset: 1, limit: 8 });
      assert.deepEqual(plain(arrays), plain(want), `${label} column arrays`);
    }
  } finally {
    library.close();
  }
});

test("a sorted text index whose smallest key is the empty text answers lookups in the browser too", async () => {
  const texts = ['', 'a', null, 'b', '', 'ab', 'z'];
  const rows = Array.from({ length: 700 }, (_, i) => ({ seq: i, text: texts[i % texts.length] }));
  const bytes = write(null, rows, { columns: [{ name: 'seq', type: 'int' }, { name: 'text', type: 'string', index: 'sorted' }], sortedBy: ['seq'] });
  const reader = await globalThis.JazminBrowser.open(bytes);
  assert.equal((await reader.query({ text: 'a' }, { limit: 1000 })).total, rows.filter((x) => x.text === 'a').length);
  assert.equal(await reader.count({ text: '' }), rows.filter((x) => x.text === '').length);
});

test('actions by file group: the browser reader takes what the library takes, for each key', async () => {
  const owner = JazminKey.generate();
  const keys = { a: owner.createAccessKey(), b: owner.createAccessKey(), all: owner.createAccessKey() };
  const rows = ['A', 'B'].flatMap((g) => Array.from({ length: 10 }, (_, i) => ({ id: i, group: g })));
  const bytes = write(null, rows, {
    columns: [{ name: 'id', type: 'int' }, { name: 'group', type: 'string' }], key: owner, sortedBy: ['group', 'id'],
    files: [
      { path: 'terms.pdf', content: 'terms', groups: ['A', 'B'], groupActions: { A: { save: false, list: false }, B: { save: true, print: false } } },
      { path: 'font.woff2', content: 'font', actions: { list: false } },
    ],
    access: { partitionBy: 'group', grants: [{ key: keys.a, rows: ['A'] }, { key: keys.b, rows: ['B'] }, { key: keys.all, rows: '*' }] },
  });
  for (const [name, key] of Object.entries(keys)) {
    const library = open(bytes, { key: key.toString(), accessState: false });
    const browser = await JazminBrowser.open(new Uint8Array(bytes), { key: key.toString() });
    const actions = (files) => Object.fromEntries(files.map((f) => [f.path, f.actions ?? null]));
    assert.deepEqual(actions(await browser.files()), actions(library.files), name);
    library.close();
  }
  const all = await JazminBrowser.open(new Uint8Array(bytes), { key: keys.all.toString() });
  assert.deepEqual((await all.files()).find((f) => f.path === 'terms.pdf').actions, { save: true }, 'through both groups: what either allows');
});

test('locked files: the browser reader lists them and opens them as the library does (spec 6.8.1)', async () => {
  const owner = JazminKey.generate();
  const key = owner.createAccessKey();
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-browser-locks-'));
  const file = path.join(dir, 'claim.jzm');
  write(file, [{ id: 1, group: 'A' }, { id: 2, group: 'B' }], {
    columns: [{ name: 'id', type: 'int' }, { name: 'group', type: 'string' }], key: owner,
    access: { partitionBy: 'group', grants: [{ key, rows: '*' }] },
    files: [
      { path: 'p.txt', content: 'password file', lock: 'p' }, { path: 'o.txt', content: 'online file', lock: 'o' },
      { path: 'b.bin', content: Buffer.alloc(300 * 1024, 7), lock: 'b' }, { path: 'open.txt', content: 'open' },
    ],
    locks: { p: { password: 'pw', iterations: 1000 }, o: { online: true, keyService: 'https://keys.provider.example/jazmin' }, b: { password: 'bp', online: true, iterations: 1000 } },
    package: { keyService: 'https://keys.owner.example' }, // the online locks' key services (spec 6.8.2): o's own, b the file's
  });
  const library = open(file, { key: key.toString(), accessState: false });
  const browser = await JazminBrowser.open(new Uint8Array(fs.readFileSync(file)), { key: key.toString() });
  const plainFiles = (files) => files.map((f) => ({ path: f.path, lock: f.lock ?? null })).sort((a, b) => (a.path < b.path ? -1 : 1));
  assert.deepEqual(plainFiles(await browser.files()), plainFiles(library.files));
  assert.deepEqual(await browser.locks(), library.locks);
  assert.deepEqual((await browser.locks()).map((l) => l.keyService ?? null), ['https://keys.owner.example/', 'https://keys.provider.example/jazmin', null]);
  assert.equal(new TextDecoder().decode(await browser.readFile('open.txt')), 'open');
  await assert.rejects(browser.readFile('p.txt'), (e) => e instanceof JazminBrowser.JazminFileLockedError && e.kind === 'password' && /unlock it with its password/.test(e.message));
  await assert.rejects(browser.unlock('p', { password: 'wrong' }), /Wrong password for lock 'p'/);
  await assert.rejects(browser.unlock('o', { unlockToken: 'jzf1-AAAA' }), /Unlock token has the wrong length/);
  await assert.rejects(browser.unlock('b', { password: 'bp' }), /needs its password and an unlock token/);
  const token = (id) => issueFileUnlockToken(file, owner, id);
  await browser.unlock('p', { password: 'pw' });
  await browser.unlock('o', { unlockToken: token('o') });
  await assert.rejects(browser.unlock('b', { password: 'nope', unlockToken: token('b') }), /Wrong password or unlock token/);
  await browser.unlock('b', { password: 'bp', unlockToken: token('b') });
  library.unlock('p', { password: 'pw' });
  library.unlock('o', { unlockToken: token('o') });
  library.unlock('b', { password: 'bp', unlockToken: token('b') });
  for (const p of ['p.txt', 'o.txt', 'b.bin']) assert.ok(Buffer.from(await browser.readFile(p)).equals(library.readFile(p)), p);
  assert.deepEqual(await browser.locks(), library.locks, 'every lock open in both');
  // Another table of the same file shares the unlocks.
  const other = await browser.openTable(browser.table);
  assert.equal(new TextDecoder().decode(await other.readFile('p.txt')), 'password file');
  library.close();
});

test('masked columns: the browser reader lists them, unlocks them in every table reader, and gives the rows the library gives (spec 7.6.8)', async () => {
  const owner = JazminKey.generate();
  const key = owner.createAccessKey();
  const columns = [
    { name: 'id', type: 'int' }, { name: 'account', type: 'string', mask: { lock: 'pay', show: { keepFormat: true, last: 4 } } },
    { name: 'name', type: 'string' }, { name: 'salary', type: 'decimal', mask: { lock: 'hr', rows: { id: { gte: 2 } } } },
  ];
  const people = [{ id: 1, account: '4821 0393 7712 4821', name: 'Ann', salary: '1.00' }, { id: 2, account: '9', name: 'Ben', salary: '2.00' }];
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-browser-masks-'));
  const file = path.join(dir, 'staff.jzm');
  write(file, { notes: [{ n: 1 }], people }, {
    tables: [{ name: 'notes', columns: [{ name: 'n', type: 'int' }] }, { name: 'people', columns }],
    key: owner, access: { grants: [{ key }] },
    locks: { pay: { password: 'pw', iterations: 1000 }, hr: { online: true, keyService: 'https://keys.example/hr' } },
  });
  const library = open(file, { key: key.toString(), accessState: false, table: 'people' });
  const notes = await JazminBrowser.open(new Uint8Array(fs.readFileSync(file)), { key: key.toString() });
  const browser = await notes.openTable('people');
  const rowsOf = async (reader) => (await reader.query(null)).rows;
  assert.deepEqual(await notes.masked(), []);
  assert.deepEqual(await browser.masked(), library.masked);
  assert.deepEqual((await browser.masked()).map((m) => m.at), [1, 2], 'account between id and name; salary after name');
  assert.deepEqual(await browser.locks(), library.locks);
  assert.deepEqual(browser.columns.map((c) => c.name), library.columns.map((c) => c.name));
  assert.deepEqual(await rowsOf(browser), [...library.rows()]);
  // Exports give each masked column as one column, as the library's do, before and after unlocking.
  const sameExports = async (when) => {
    for (const format of ['csv', 'json', 'xml']) {
      for (const options of [{}, { revealMasked: false }, { masked: 'raw' }, { select: ['name', 'salary'] }, { select: ['salary', 'id', 'name'] }, { select: ['name', 'id'], masked: 'raw' }]) {
        const exported = { csv: JazminBrowser.toCSV, json: JazminBrowser.toJSON, xml: JazminBrowser.toXML }[format];
        assert.equal(await exported(browser, options), exportString(library, format, options), `${when} ${format} ${JSON.stringify(options)}`);
      }
    }
  };
  await sameExports('locked');
  // A name the view does not have is refused, as the library refuses it.
  for (const options of [{ select: ['id', 'nope'] }, { select: ['salary_unmasked'] }, { select: ['nope'], masked: 'raw' }]) {
    await assert.rejects(JazminBrowser.toCSV(browser, options), (e) => e instanceof JazminBrowser.JazminValidationError && /^Unknown column '/.test(e.message), JSON.stringify(options));
  }
  await assert.rejects(browser.unlock('pay', { password: 'nope' }), /Wrong password for lock 'pay'/);
  await notes.unlock('pay', { password: 'pw' }); // through another table's reader: this one is built again in place
  library.unlock('pay', { password: 'pw' });
  assert.deepEqual(browser.columns.map((c) => c.name), ['id', 'account', 'name', 'account_shown', 'salary_unmasked']);
  assert.deepEqual(await rowsOf(browser), [...library.rows()]);
  assert.deepEqual((await browser.query({ account: '9' })).rows.map((r) => r.id), [2], 'unlocked, a column like any other');
  await browser.unlock('hr', { unlockToken: issueFileUnlockToken(file, owner, 'hr') });
  library.unlock('hr', { unlockToken: issueFileUnlockToken(file, owner, 'hr') });
  assert.deepEqual(await rowsOf(browser), [...library.rows()]);
  assert.deepEqual((await browser.masked()).map((m) => [m.lock.unlocked, m.at]), [[true, 1], [true, 3]]);
  assert.deepEqual(await browser.masked(), library.masked, 'the same places once unlocked');
  await sameExports('unlocked');
  library.close();
});

test('reverse: the browser reader reads last first as the library does, in find, query and the query add-on', async () => {
  const columns = [{ name: 'id', type: 'int' }, { name: 'at', type: 'datetime' }, { name: 'account', type: 'string', index: ['sorted'] }];
  const rows = Array.from({ length: 3000 }, (_, i) => ({ id: i, at: new Date(Date.UTC(2026, 0, 1) + i * 60_000), account: `A${i % 23}` }));
  const bytes = write(null, rows, { columns, sortedBy: ['at'], chunkRows: 200 });
  const library = open(bytes);
  const browser = await JazminBrowser.open(new Uint8Array(bytes));
  const ids = (list) => list.map((r) => r.id);
  for (const [filter, options] of [[null, { limit: 30 }], [null, { offset: 2500 }], [{ account: 'A4' }, { offset: 2, limit: 50 }], [{ id: { gte: 1000, lt: 1400 } }, {}]]) {
    const got = [];
    for await (const row of browser.find(filter, { ...options, reverse: true })) got.push(row.id);
    assert.deepEqual(got, ids([...library.find(filter, { ...options, reverse: true })]), JSON.stringify([filter, options]));
  }
  assert.deepEqual(ids((await browser.query({ account: 'A4' }, { limit: 3, reverse: true, total: false })).rows), ids([...library.find({ account: 'A4' }, { limit: 3, reverse: true })]));
  const query = JazminBrowser.from(browser).where((t) => t.account === 'A7').reverse().take(4);
  assert.deepEqual(ids(await query.toArray()), ids([...library.find({ account: 'A7' }, { reverse: true, limit: 4 })]));
  assert.equal(query.explain().reverse, true);
  library.close();
});

test('other text orders: the browser reader gives sort as the library does, and reads the rows in that order', async () => {
  const columns = [{ name: 'region', type: 'string' }, { name: 'name', type: 'string' }];
  const bytes = write(null, ['A', 'B'].flatMap((region) => ['file1', 'File2', 'file10'].map((name) => ({ region, name }))),
    { columns, sortedBy: ['region', { column: 'name', nocase: true, natural: true }], chunkRows: 2 });
  const library = open(bytes);
  const browser = await JazminBrowser.open(new Uint8Array(bytes));
  assert.deepEqual(browser.sortedBy, library.sortedBy);
  assert.deepEqual(browser.sort, library.sort);
  const names = [];
  for await (const row of browser.find(null, { reverse: true })) names.push(row.name);
  assert.deepEqual(names, [...library.rows({ reverse: true })].map((r) => r.name));
  library.close();
});

test('document pages: the browser reader gives package.pages and files and each group page as the library does (spec 6.8)', async () => {
  const owner = JazminKey.generate();
  const [a, b] = [owner.createAccessKey(), owner.createAccessKey()];
  const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-browser-pages-')), 'pages.jzm');
  write(file, [{ id: 1, branch: 'A' }, { id: 2, branch: 'B' }], {
    columns: [{ name: 'id', type: 'int' }, { name: 'branch', type: 'string' }], key: owner,
    files: [
      { path: 'index.html', content: 'all' }, { path: 'app.js', content: 'js' },
      { path: 'board.html', content: 'board', groups: ['A'], page: { title: 'Board pack', order: 1, actions: { print: false } } },
    ],
    package: { pages: [{ path: 'index.html', title: 'Overview' }], files: ['app.js'] },
    access: { partitionBy: 'branch', grants: [{ key: a, rows: ['A'] }, { key: b, rows: ['B'] }] },
  });
  for (const key of [a, b]) { // the owner key never opens a shared file in a browser
    const library = open(file, { key: key.toString(), accessState: false });
    const browser = await JazminBrowser.open(new Uint8Array(fs.readFileSync(file)), { key: key.toString() });
    assert.deepEqual(browser.package, library.package);
    const pages = (list) => list.filter((f) => f.page).map((f) => [f.path, f.page]);
    assert.deepEqual(pages(await browser.files()), pages(library.files));
  }
  const asA = await JazminBrowser.open(new Uint8Array(fs.readFileSync(file)), { key: a.toString() });
  assert.deepEqual((await asA.files()).find((f) => f.path === 'board.html').page, { title: 'Board pack', order: 1, actions: { print: false } });
});

test('estimate(): the browser reader says what a read will cost exactly as the library does', async () => {
  const cases = [
    ['js-paged-key.jzm', { id: 7 }, {}], ['js-paged-key.jzm', { country: 'NA' }, {}], ['js-paged-key.jzm', { score: { gt: 50 } }, {}],
    ['js-paged-key.jzm', null, {}], ['js-paged-key.jzm', null, { offset: 100 }], ['js-access.jzm', { score: { gt: 50 } }, {}],
    ['js-access.jzm', null, { offset: 100 }],
  ];
  for (const [name, filter, options] of cases) {
    const label = `${name} ${JSON.stringify(filter)} ${JSON.stringify(options)}`;
    const [secret, nodeKey] = name === 'js-access.jzm' ? [keys.bob, keys.bob] : [keys.key, keys.key];
    const library = open(path.join(dir, name), { key: nodeKey, accessState: false });
    const browser = await JazminBrowser.open(new Uint8Array(fixture(name)), { key: secret });
    assert.deepEqual(await browser.estimate(filter, options), library.estimate(filter, options), label);
    library.close();
  }
});

// A File is a snapshot: once the file changes on disk, browsers refuse to read it (Chrome: NotReadableError). The reader
// says so in words a person can act on, keeping the browser's error as the cause (#259).
test('browser reader: a file changed on disk since it was opened gives a JazminFileChangedError', async () => {
  const bytes = fixture('js-plain.jzm');
  const changed = new DOMException('The requested file could not be read, typically due to permission problems that have occurred after a reference to a file was acquired.', 'NotReadableError');
  let onDisk = true;
  const expectChanged = (error) => {
    assert.ok(error instanceof JazminBrowser.JazminFileChangedError);
    assert.ok(error instanceof JazminBrowser.JazminError);
    assert.equal(error.name, 'JazminFileChangedError');
    assert.equal(error.message, 'The file changed on disk since it was opened: open it again.');
    assert.equal(error.cause, changed);
    return true;
  };

  // A { size, read } source (for example, one that wraps a File) whose read fails as a File's does.
  const source = { size: bytes.length, read: async (offset, length) => { if (!onDisk) throw changed; return bytes.subarray(offset, offset + length); } };
  const reader = await JazminBrowser.open(source);
  onDisk = false;
  await assert.rejects(browserRows(reader), expectChanged);

  // A File or Blob whose slices can no longer be read.
  class SnapshotBlob extends Blob {
    slice(...args) {
      const part = super.slice(...args);
      if (!onDisk) part.arrayBuffer = () => Promise.reject(changed);
      return part;
    }
  }
  onDisk = true;
  const fromBlob = await JazminBrowser.open(new SnapshotBlob([bytes]));
  onDisk = false;
  await assert.rejects(browserRows(fromBlob), expectChanged);
  await assert.rejects(JazminBrowser.open(new SnapshotBlob([bytes])), expectChanged); // already changed when opened

  // A source's other errors are its own, unchanged.
  const offline = new Error('network is down');
  await assert.rejects(JazminBrowser.open({ size: bytes.length, read: async () => { throw offline; } }), (error) => error === offline);
});

// Limits per key (spec 7.9.1): each library's spec/fixtures/edit-limits files give the browser reader each key's limit
// and what it may send, as the library gives them.
for (const writer of ['js', 'dotnet']) {
  test(`browser reader: ${writer}-edit-limits.jzm gives each key's limit as the library does`, async (t) => {
    const file = path.join(dir, 'edit-limits', `${writer}-edit-limits.jzm`);
    if (!fs.existsSync(file)) return t.skip('fixture not generated yet');
    const limits = JSON.parse(fs.readFileSync(path.join(dir, 'edit-limits', 'edit-limits.json'), 'utf8'));
    for (const [name, seen] of Object.entries(limits.seen)) {
      const inBrowser = await JazminBrowser.open(new Blob([fs.readFileSync(file)]), { key: keys[name] });
      assert.deepEqual([inBrowser.package.edit, inBrowser.access.edit, inBrowser.edit], [limits.package.edit, seen.limit, seen.edit], name);
    }
    const lost = await JazminBrowser.open(new Blob([fs.readFileSync(path.join(dir, 'edit-limits', `${writer}-edit-limits-lost.jzm`))]), { key: keys[limits.lost.key] });
    assert.deepEqual([lost.access.editLost, lost.edit.columns, lost.edit.add, lost.edit.delete], [true, [], false, false]);
  });
}
