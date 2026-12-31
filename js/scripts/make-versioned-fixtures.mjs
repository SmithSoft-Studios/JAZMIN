// Regenerates spec/fixtures/js-versioned.jzm: a file with a full write and two appends, each version carrying a note
// (spec 11.3). The .NET and Rust versions tests read it to prove they read the `previous`/`note` fields JS writes.
// Run: node scripts/make-versioned-fixtures.mjs   (only when the versions format or this fixture changes)
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { append, write } from '../src/index.js';

const dir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../spec/fixtures');
const columns = [
  { name: 'id', type: 'int', nullable: false, index: 'sorted' },
  { name: 'country', type: 'string' },
];
const row = (id, country) => ({ id, country });

const file = path.join(dir, 'js-versioned.jzm');
// Version 0: the full write. Versions 1 and 2: appends, each with its own note. Version 2 also deletes id 1.
write(file, [row(1, 'ZA'), row(2, 'NG'), row(3, 'ZA')], { columns, note: 'first write' });
append(file, { insert: [row(4, 'KE'), row(5, 'ZA')], note: 'added east africa' });
append(file, { insert: [row(6, 'NA')], delete: { id: { eq: 1 } }, note: 'added NA, dropped 1' });

fs.writeFileSync(path.join(dir, 'versioned-expected.json'), `${JSON.stringify({
  // What every implementation's versions() must report for js-versioned.jzm, newest first.
  versions: [
    { version: 2, note: 'added NA, dropped 1', rows: 5 },
    { version: 1, note: 'added east africa', rows: 5 },
    { version: 0, note: 'first write', rows: 3 },
  ],
  // Live id sets opened as-of each version.
  asOf: { 0: [1, 2, 3], 1: [1, 2, 3, 4, 5], 2: [2, 3, 4, 5, 6] },
}, null, 2)}\n`);

process.stdout.write(`wrote ${file} and versioned-expected.json\n`);
