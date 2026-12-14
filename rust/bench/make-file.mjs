// Writes the file the Rust core is measured on: 200,000 rows of the fixture dataset's nine columns, with no
// indexes, written by the JavaScript library. The same rows every time.
//
//   node rust/bench/make-file.mjs big.jzm [rows]
import { JazminWriter } from '../../js/src/index.js';

const [file, rows = '200000'] = process.argv.slice(2);
if (!file) {
  console.error('usage: node rust/bench/make-file.mjs <file.jzm> [rows]');
  process.exit(1);
}
const surnames = ['Smith', 'Ndlovu', 'Zoë 👋', 'van der Merwe', 'Okafor'];
const countries = ['ZA', 'NA', 'BW', 'ZW', 'Côte d’Ivoire', null];
const columns = [
  { name: 'id', type: 'int', nullable: false }, { name: 'name', type: 'string' }, { name: 'country', type: 'string' },
  { name: 'score', type: 'float' }, { name: 'balance', type: 'decimal' }, { name: 'joined', type: 'datetime' },
  { name: 'active', type: 'bool' }, { name: 'blob', type: 'binary' }, { name: 'extra', type: 'json' },
];
const writer = new JazminWriter(file, { columns });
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
