// Writes the file the Rust core is measured on: 200,000 rows of the fixture dataset's nine columns, with no
// indexes, written by the JavaScript library. The same rows every time.
//
//   node rust/bench/make-file.mjs big.jzm [rows] [plain|key|indexes|access|files] [appended]
//
// With `key` as the third argument the file is encrypted with the test key of spec/fixtures/keys.json (made up, and
// published on purpose: never a key for real data). With `indexes`, the columns name, country, score and joined have
// a sorted index, and name a trigram index too, to measure lookups. With `access`, the file is access-controlled
// (spec 7.6) under the same test key as its owner: partitioned by country, with balance and blob in a column group of
// their own (with `files`: as `key`, and with two embedded files, of 64 MiB and of 1 MiB), the indexes of `indexes`, and the test access keys `bob` (the rows of ZA, without that group) and
// `sally` (BW and NA, every column), `carol` (every row, without that group; an online key: the script prints its unlock
// token) and `erin` (as carol, not online; both expire in 2099). Its rows are stored grouped by partition (`regroup`), so that chunks are full.
//
// With `appended` as the fourth argument, the file is then appended to (spec 11.2), to measure compacting: five appends
// of 1,000 more rows each, and one that deletes the rows of 80 of the 4,001 scores (about one row in fifty).
import fs from 'node:fs';
import { JazminKey, JazminWriter, append, listUnlockTokens } from '../../js/src/index.js';

const [file, rows = '200000', protect, then] = process.argv.slice(2);
if (!file) {
  console.error('usage: node rust/bench/make-file.mjs <file.jzm> [rows] [plain|key|indexes|access|files] [appended]');
  process.exit(1);
}
const surnames = ['Smith', 'Ndlovu', 'Zoë 👋', 'van der Merwe', 'Okafor'];
const countries = ['ZA', 'NA', 'BW', 'ZW', 'Côte d’Ivoire', null];
const columns = [
  { name: 'id', type: 'int', nullable: false }, { name: 'name', type: 'string' }, { name: 'country', type: 'string' },
  { name: 'score', type: 'float' }, { name: 'balance', type: 'decimal' }, { name: 'joined', type: 'datetime' },
  { name: 'active', type: 'bool' }, { name: 'blob', type: 'binary' }, { name: 'extra', type: 'json' },
];
if (protect === 'indexes' || protect === 'access') for (const c of columns) if (['name', 'country', 'score', 'joined'].includes(c.name)) c.index = c.name === 'name' ? ['sorted', 'trigram'] : ['sorted'];
const keys = JSON.parse(fs.readFileSync(new URL('../../spec/fixtures/keys.json', import.meta.url), 'utf8'));
const key = ['key', 'access', 'files'].includes(protect) ? keys.key : undefined;
// Bytes that do not compress, the same every time.
const noise = (length) => {
  const out = Buffer.alloc(length);
  let x = 0x2545f491;
  for (let i = 0; i < length; i += 4) {
    x ^= x << 13; x ^= x >>> 17; x ^= x << 5;
    out.writeInt32LE(x | 0, i);
  }
  return out;
};
const files = protect === 'files' ? [{ path: 'big.bin', content: noise(64 << 20) }, { path: 'small.bin', content: noise(1 << 20) }] : undefined;
const access = protect === 'access' ? {
  partitionBy: 'country',
  columnGroups: { pii: ['balance', 'blob'] },
  grants: [
    { key: keys.bob, rows: ['ZA'], columns: ['*'] }, { key: keys.sally, rows: ['BW', 'NA'], columns: '*' },
    { key: keys.carol, rows: '*', columns: ['*'], label: 'Carol', mode: 'online', expires: '2099-01-01T00:00:00.000Z' },
    { key: keys.erin, rows: '*', columns: ['*'], label: 'Erin', expires: '2099-01-01T00:00:00.000Z' },
  ],
} : undefined;
const writer = new JazminWriter(file, { columns, key, access, files, regroup: access ? true : undefined });
const row = (i) => ({
  id: i,
  name: i % 97 ? `Person ${i} ${surnames[i % 5]}` : null,
  country: countries[i % 6],
  score: (i % 4001) / 8 - 250,
  balance: `${i}.${String(i % 100).padStart(2, '0')}`,
  joined: new Date(Date.UTC(2015, 0, 1) + i * 3_600_000),
  active: i % 3 ? i % 2 === 0 : null,
  blob: Buffer.from([i & 255, (i >> 8) & 255, 7]),
  extra: { i, tags: ['x', i % 2 === 0] },
});
for (let i = 0; i < Number(rows); i++) writer.writeRow(row(i));
writer.finish();
if (then === 'appended') {
  let next = Number(rows);
  for (let n = 0; n < 5; n++) append(file, { key, insert: Array.from({ length: 1000 }, () => row(next++)) });
  const done = append(file, { key, delete: { score: { in: Array.from({ length: 80 }, (_, i) => i * 50 / 8 - 250) } } });
  console.log(`appended to: ${done.rowCount} rows, and ${done.deletedRowCount} deleted that the file still holds`);
}
if (access) for (const t of listUnlockTokens(file, JazminKey.parse(keys.key))) console.log(`unlock token of ${t.label}: ${t.token}`);
