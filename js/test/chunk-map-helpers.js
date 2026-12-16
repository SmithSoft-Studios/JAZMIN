// Reads the owner's chunk map (spec 7.6.5) as a file holds it, for the fixtures whose map is wrong
// (spec/fixtures/chunk-map): scripts/make-chunk-map-fixtures.mjs checks what it wrote with this, and chunk-map.test.js
// the committed files.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { JazminKey, open } from '../src/index.js';
import { sectionKeyFrom } from '../src/access.js';
import { decodeChunkMap } from '../src/catalog.js';
import { APPEND_STATE } from '../src/reader.js';
import { decodeSection } from '../src/section.js';
import { WRONG_CHUNK_MAPS, madeUpPartition } from './fixture-helpers.js';

export const FIXTURES = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../spec/fixtures');
/** The file the fixtures are written again from: the same rows, with a map that is right. */
export const RIGHT_MAP = 'js-many-partitions-access.jzm';
export const wrongMapFile = (name) => path.join(FIXTURES, 'chunk-map', `${name}.jzm`);

/** A table's two chunk map sections, decoded: { base, appended, chunkCount, rowCount }. */
export function readChunkMaps(file, key) {
  const reader = open(file, { key: JazminKey.parse(key) });
  try {
    const state = reader[APPEND_STATE];
    const t = state.tableIndex;
    const entry = state.ownerCatalog.find((e) => e.table === t);
    const bytes = fs.readFileSync(file);
    const read = (ref, sectionId) => (ref
      ? decodeChunkMap(decodeSection(bytes.subarray(ref.offset, ref.offset + ref.length), { key: sectionKeyFrom(state.ownerSecrets.owner, state.salt, sectionId), fileId: state.fileId, sectionId }))
      : null);
    return {
      base: read(entry?.chunkMap, `${t}/chunkmap`),
      appended: read(entry?.chunkMapAppended, `${t}/chunkmap/${entry?.chunkMapSegment}`),
      chunkCount: state.table.chunkCount,
      rowCount: state.table.rowCount,
    };
  } finally {
    reader.close();
  }
}

// Partition ids differ from file to file (they come from the file's secrets): what is compared is which are made up.
const shape = (map) => ({ rowCounts: [...map.rowCounts], partitionOf: [...map.partitionOf], madeUp: map.partitions.map((id) => id === madeUpPartition(id)) });

/** Fails unless the file's chunk map is the right one with the change its name stands for, and nothing else. */
export function assertWrongMap(name, key) {
  const right = readChunkMaps(path.join(FIXTURES, RIGHT_MAP), key);
  const wrong = readChunkMaps(wrongMapFile(name), key);
  const change = WRONG_CHUNK_MAPS[name];
  assert.equal(wrong.chunkCount, right.chunkCount, `${name}: chunks`);
  assert.equal(wrong.rowCount, right.rowCount, `${name}: rows`);
  for (const section of ['base', 'appended']) {
    assert.ok(right[section] && wrong[section], `${name}: the ${section} map section is there`);
    const expected = change[section] ? change[section](right[section]) : right[section];
    assert.deepEqual(shape(wrong[section]), shape(expected), `${name}: the ${section} map section`);
    if (change[section]) assert.notDeepEqual(shape(wrong[section]), shape(right[section]), `${name}: the ${section} map section is wrong`);
  }
}
