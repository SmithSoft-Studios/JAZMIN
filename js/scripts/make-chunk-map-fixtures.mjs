// Writes spec/fixtures/chunk-map: access-controlled files whose owner's chunk map (spec 7.6.5) is wrong, one way per
// file (test/fixture-helpers.js, WRONG_CHUNK_MAPS). Each is js-many-partitions-access.jzm written again, the same
// way, with the writer asked to write another map than the true one: every section is signed as usual, so the file
// opens, and a reader must find the map wrong and read every partition's chunk directory instead.
//
//   node scripts/make-chunk-map-fixtures.mjs           write the files that are not there yet, then check them all
//   node scripts/make-chunk-map-fixtures.mjs --all     write every file again, then check them
//   node scripts/make-chunk-map-fixtures.mjs --check   check the files that are there
//
// The files differ on every run (file ids, salts and nonces are random); what they hold does not. `npm test` checks
// the committed ones (chunk-map.test.js), and the conformance suite reads them in every library.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { append, open, write } from '../src/index.js';
import { CHUNK_MAP } from '../src/writer.js';
import { FIXTURES, RIGHT_MAP, assertWrongMap, wrongMapFile } from '../test/chunk-map-helpers.js';
import { APPEND_DELETE, PARTITIONS_SPLIT, WRONG_CHUNK_MAPS, fromCanonical, partitionsFixture } from '../test/fixture-helpers.js';

const read = (file) => JSON.parse(fs.readFileSync(path.join(FIXTURES, file), 'utf8'));
const keys = read('keys.json');
const allRows = (file) => {
  const reader = open(file, { key: keys.key });
  try {
    return [...reader.rows()];
  } finally {
    reader.close();
  }
};

if (!process.argv.includes('--check')) {
  const dataset = read('dataset.json');
  const rows = dataset.rows.map((r) => fromCanonical(dataset.columns, r));
  fs.mkdirSync(path.join(FIXTURES, 'chunk-map'), { recursive: true });
  for (const [name, change] of Object.entries(WRONG_CHUNK_MAPS)) {
    // As make-fixtures.js writes js-many-partitions-access.jzm.
    const file = wrongMapFile(name);
    if (fs.existsSync(file) && !process.argv.includes('--all')) continue; // a committed file stays as it is
    write(file, rows.slice(0, PARTITIONS_SPLIT[0]), {
      columns: dataset.columns, metadata: dataset.metadata, chunkRows: 64, key: keys.key, access: partitionsFixture(keys), [CHUNK_MAP]: change.base,
    });
    append(file, { key: keys.key, insert: rows.slice(...PARTITIONS_SPLIT), delete: APPEND_DELETE, chunkRows: 64, [CHUNK_MAP]: change.appended });
  }
}

const right = allRows(path.join(FIXTURES, RIGHT_MAP));
for (const name of Object.keys(WRONG_CHUNK_MAPS)) {
  assertWrongMap(name, keys.key);
  assert.deepEqual(allRows(wrongMapFile(name)), right, `${name}: not the rows of ${RIGHT_MAP}`);
  console.log(`chunk-map/${name}.jzm: ${fs.statSync(wrongMapFile(name)).size} bytes, its map is wrong as named, its rows are those of ${RIGHT_MAP}`);
}
