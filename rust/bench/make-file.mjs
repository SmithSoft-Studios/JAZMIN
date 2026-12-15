// Writes the file the Rust core is measured on: 200,000 rows of the fixture dataset's nine columns, with no
// indexes, written by the JavaScript library. The same rows every time.
//
//   node rust/bench/make-file.mjs big.jzm [rows] [key|indexes|access]
//
// With `key` as the third argument the file is encrypted with the test key of spec/fixtures/keys.json (made up, and
// published on purpose: never a key for real data). With `indexes`, the columns name, country, score and joined have
// a sorted index, and name a trigram index too, to measure lookups. With `access`, the file is access-controlled
// (spec 7.6) under the same test key as its owner: partitioned by country, with balance and blob in a column group of
// their own, the indexes of `indexes`, and the test access keys `bob` (the rows of ZA, without that group) and
// `sally` (BW and NA, every column). Its rows are stored grouped by partition (`regroup`), so that chunks are full.
import fs from 'node:fs';
import { JazminWriter } from '../../js/src/index.js';

const [file, rows = '200000', protect] = process.argv.slice(2);
if (!file) {
  console.error('usage: node rust/bench/make-file.mjs <file.jzm> [rows] [key|indexes|access]');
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
const key = protect === 'key' || protect === 'access' ? keys.key : undefined;
const access = protect === 'access' ? {
  partitionBy: 'country',
  columnGroups: { pii: ['balance', 'blob'] },
  grants: [{ key: keys.bob, rows: ['ZA'], columns: ['*'] }, { key: keys.sally, rows: ['BW', 'NA'], columns: '*' }],
} : undefined;
const writer = new JazminWriter(file, { columns, key, access, regroup: access ? true : undefined });
for (let i = 0; i < Number(rows); i++) {
  writer.writeRow({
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
}
writer.finish();
