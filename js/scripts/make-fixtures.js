// Regenerates spec/fixtures: the shared interop dataset and the JS-written .jzm files.
// Run: node scripts/make-fixtures.js   (only when the dataset or format changes)
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { JazminKey, append, open, toJSON, write, writeChanges } from '../src/index.js';
import { CHUNK_MAP, PAGING } from '../src/writer.js';
import {
  APPEND_DELETE, APPEND_SPLIT, COUNTRY_COLUMNS, DOCUMENT_FILES, DOCUMENT_PACKAGE, EDIT_CHANGES, EDIT_COLUMNS, EDIT_ROWS, EDIT_SETTINGS, ENRICHED_PACKAGE, FIXTURE_PACKAGE, PARTITIONS_SPLIT, accessFixture, countryRows, enrichedFiles, filesAccessFixture, fixtureFiles,
  DECIMAL_COLUMNS, FIXTURE_LOCKS, LOCKS_PACKAGE, MASK_LOCKS, maskFixtureColumns, masksAccessFixture, decimalFixtureRows, lockFixtureFiles, NESTED_COLUMNS, NESTED_FILTERS, editLimitsChangeColumns, editLimitsChangeRows, editLimitsOptions, NESTED_GROWN_SPLIT, fromCanonical, nestedColumnsBefore, nestedFixtureRows, nestedRowBefore, partitionsFixture, shapesAccessFixture, tablesFixture,
} from '../test/fixture-helpers.js';

const dir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../spec/fixtures');
fs.mkdirSync(dir, { recursive: true });

const countries = ['ZA', 'NA', 'BW', 'ZW', 'Côte d’Ivoire'];
const dataset = {
  columns: [
    { name: 'id', type: 'int', nullable: false, description: 'Row identifier', index: ['sorted'] },
    { name: 'name', type: 'string', index: ['trigram', 'sorted'] },
    { name: 'country', type: 'string', index: ['sorted'] },
    { name: 'score', type: 'float' },
    { name: 'balance', type: 'decimal' },
    { name: 'joined', type: 'datetime', index: ['sorted'] },
    { name: 'active', type: 'bool', index: ['sorted'] },
    { name: 'blob', type: 'binary' },
    { name: 'extra', type: 'json', attributes: { note: 'free-form' } },
  ],
  metadata: { title: 'JAZMIN interop dataset', version: 1 },
  rows: Array.from({ length: 500 }, (_, i) => ({
    id: i === 499 ? '9007199254740993' : String(i), // last id exceeds 2^53
    name: i % 9 === 0 ? null : `Person ${i} ${['Johnson', 'Smith', 'Ndlovu', 'Zoë 👋'][i % 4]}`,
    country: i % 25 === 0 ? null : countries[i % countries.length],
    score: i % 11 === 0 ? null : i * 0.25 - 40,
    balance: i % 13 === 0 ? null : `${i}.${String(i % 100).padStart(2, '0')}`,
    joined: i % 17 === 0 ? null : new Date(Date.UTC(2015, 0, 1) + i * 3_600_000 * 7).toISOString(),
    active: i % 5 === 0 ? null : i % 2 === 0,
    blob: i % 3 === 0 ? null : Buffer.from([i & 0xff, (i >> 8) & 0xff, 7]).toString('base64'),
    extra: i % 4 === 0 ? null : { i, tags: ['x', i % 2 === 0] },
  })),
};
fs.writeFileSync(path.join(dir, 'dataset.json'), JSON.stringify(dataset, null, 1));

// Reuse existing keys, so regenerating the JS fixtures keeps the .NET-written ones valid.
const keysPath = path.join(dir, 'keys.json');
const ownerKey = JazminKey.generate();
const keys = fs.existsSync(keysPath) ? JSON.parse(fs.readFileSync(keysPath, 'utf8')) : {
  key: ownerKey.export(),
  password: 'jazmin-interop',
  kdfIterations: 1000,
  // Access-controlled fixtures: the owner is `key`; Bob sees ZA rows without the pii columns,
  // Sally sees BW and NA rows with every column.
  bob: ownerKey.createAccessKey().toString(),
  sally: ownerKey.createAccessKey().toString(),
  // Time-limited grants (far-future expiry so the fixtures stay valid): Carol online, Erin offline.
  carol: ownerKey.createAccessKey().toString(),
  erin: ownerKey.createAccessKey().toString(),
};
fs.writeFileSync(keysPath, JSON.stringify(keys, null, 2));

const rows = dataset.rows.map((r) => fromCanonical(dataset.columns, r));
const base = { columns: dataset.columns, metadata: dataset.metadata, chunkRows: 64 };
write(path.join(dir, 'js-plain.jzm'), rows, base);
write(path.join(dir, 'js-brotli.jzm'), rows, { ...base, codec: 'brotli' });
write(path.join(dir, 'js-key.jzm'), rows, { ...base, key: keys.key });
write(path.join(dir, 'js-password.jzm'), rows, { ...base, password: keys.password, kdfIterations: keys.kdfIterations });
// Key slots in small pages (spec 7.6.4), so readers of either library find slots across pages.
write(path.join(dir, 'js-access.jzm'), rows, { ...base, key: keys.key, access: accessFixture(keys), [PAGING]: { keySlotPageBytes: 300 } });
// The same, written with regroup (issue #275): each country's rows together, in the order regroupedOrder gives.
write(path.join(dir, 'js-regrouped-access.jzm'), rows, { ...base, key: keys.key, access: accessFixture(keys), regroup: true });

// Sorted indexes in many small pages (spec 8.3).
write(path.join(dir, 'js-paged-key.jzm'), rows, { ...base, key: keys.key, [PAGING]: { pageBytes: 512 } });
// The same, with keys and first row ids as differences (reader feature 'index-deltas', spec 8.1).
write(path.join(dir, 'js-paged-compact.jzm'), rows, { ...base, compactIndexes: true, [PAGING]: { pageBytes: 512 } });

// Embedded files (spec 6.8).
const withFiles = { ...base, files: fixtureFiles(), package: FIXTURE_PACKAGE };
write(path.join(dir, 'js-files-key.jzm'), rows, { ...withFiles, key: keys.key });
// Written as before the owner chunk map (spec 7.6.5), so readers keep reading such files.
write(path.join(dir, 'js-files-access.jzm'), rows, { ...withFiles, key: keys.key, access: filesAccessFixture(keys), [CHUNK_MAP]: false });
// A file's per-group actions and a page (spec 6.8): the Rust core reads this in its interop tests.
write(path.join(dir, 'js-files-enriched.jzm'), rows, { ...base, key: keys.key, files: enrichedFiles(), package: ENRICHED_PACKAGE, access: filesAccessFixture(keys), [CHUNK_MAP]: false });
// Stored files behind locks (spec 6.8.1): a password, an unlock token, and both.
write(path.join(dir, 'js-locks-access.jzm'), rows, { ...base, files: lockFixtureFiles(), package: LOCKS_PACKAGE, locks: FIXTURE_LOCKS, key: keys.key, access: filesAccessFixture(keys) });
// Masked columns (spec 7.6.8): shown masked to the keys granted them until their lock is opened.
write(path.join(dir, 'js-masks-access.jzm'), rows, { ...base, columns: maskFixtureColumns(dataset.columns), locks: MASK_LOCKS, key: keys.key, access: masksAccessFixture(keys) });
// A document: what viewers may do with its files, and its page settings for PDFs (format 1.4).
write(path.join(dir, 'js-document-key.jzm'), rows, { ...base, key: keys.key, files: DOCUMENT_FILES, package: DOCUMENT_PACKAGE });
// A document that changes its rows, and a change file for it (spec 7.9).
write(path.join(dir, 'js-edit-key.jzm'), EDIT_ROWS, {
  columns: EDIT_COLUMNS, key: keys.key, files: [{ path: 'index.html', content: '<h1>Claims</h1>' }], package: { entry: 'index.html', edit: EDIT_SETTINGS },
});
{
  const source = open(path.join(dir, 'js-edit-key.jzm'), { key: keys.key });
  fs.writeFileSync(path.join(dir, 'js-edit-changes.jzm'), writeChanges(source, EDIT_CHANGES, { key: keys.key }));
  source.close();
}

// Limits per key (spec 7.9.1, spec/fixtures/edit-limits/edit-limits.json), in a folder of their own (opened with
// their own keys, not as the other fixtures are): the file, the same with one limit lost, one whose settings allow no
// more than its limit, and the limited key's change file outside its limit, made by hand with its submission key (as a sender bypassing writeChanges would).
{
  const limitsDir = path.join(dir, 'edit-limits');
  const limits = JSON.parse(fs.readFileSync(path.join(limitsDir, 'edit-limits.json'), 'utf8'));
  write(path.join(limitsDir, 'js-edit-limits.jzm'), limits.rows, editLimitsOptions(limits, keys));
  write(path.join(limitsDir, 'js-edit-limits-lost.jzm'), limits.rows, editLimitsOptions(limits, keys, { lost: true }));
  write(path.join(limitsDir, 'js-edit-limits-kept.jzm'), limits.rows, editLimitsOptions(limits, keys, { kept: true }));
  const sender = open(path.join(limitsDir, 'js-edit-limits.jzm'), { key: keys[limits.change.sender], accessState: false });
  write(path.join(limitsDir, 'js-edit-limits-changes.jzm'), editLimitsChangeRows(limits), {
    columns: editLimitsChangeColumns(limits), key: sender.submissionKey,
    metadata: { 'jazmin.changes': { version: 1, file: sender.fileId, table: sender.table, key: ['ack'], columns: limits.change.columns, sender: sender.access.keyId } },
  });
  sender.close();
}

// Written by the browser writer (js/browser/jazmin-browser.js), as a page would: without indexes, which browsers don't
// write. The other library reads them in its interop tests.
await import('../browser/jazmin-browser.js');
const browserColumns = dataset.columns.map(({ index, ...column }) => column);
for (const [name, lock] of [['browser-plain.jzm', {}], ['browser-key.jzm', { key: keys.key }], ['browser-password.jzm', { password: keys.password, kdfIterations: keys.kdfIterations }]]) {
  const blob = await globalThis.JazminBrowser.write(rows, { columns: browserColumns, metadata: dataset.metadata, chunkRows: 64, ...lock });
  fs.writeFileSync(path.join(dir, name), Buffer.from(await blob.arrayBuffer()));
}
// Embedded files written in the browser (no viewer package settings: browsers don't write them).
const browserFiles = await globalThis.JazminBrowser.write(rows, { columns: browserColumns, metadata: dataset.metadata, chunkRows: 64, key: keys.key, files: fixtureFiles() });
fs.writeFileSync(path.join(dir, 'browser-files-key.jzm'), Buffer.from(await browserFiles.arrayBuffer()));

// Appended fixtures (spec 11.2): 400 rows written, then the last 100 appended and ids < 10 deleted.
for (const [name, options] of [
  ['js-appended.jzm', {}],
  ['js-appended-access.jzm', { key: keys.key, access: accessFixture(keys) }],
]) {
  const file = path.join(dir, name);
  write(file, rows.slice(0, APPEND_SPLIT), { ...base, ...options });
  append(file, { key: options.key, insert: rows.slice(APPEND_SPLIT), delete: APPEND_DELETE, chunkRows: 64 });
}

// More partitions than the header lists (spec 6.3): a partition table, then an append that writes a delta.
const manyPartitions = path.join(dir, 'js-many-partitions-access.jzm');
write(manyPartitions, rows.slice(0, PARTITIONS_SPLIT[0]), { ...base, key: keys.key, access: partitionsFixture(keys) });
append(manyPartitions, { key: keys.key, insert: rows.slice(...PARTITIONS_SPLIT), delete: APPEND_DELETE, chunkRows: 64 });

// Several tables (D-3): the dataset, then a lookup table of countries; plain and access-controlled.
const countryTable = countryRows(dataset.rows).map((r) => fromCanonical(COUNTRY_COLUMNS, r));
write(path.join(dir, 'js-tables.jzm'), { people: rows, countries: countryTable }, { ...tablesFixture(dataset.columns), metadata: dataset.metadata, chunkRows: 64 });
write(path.join(dir, 'js-tables-access.jzm'), { people: rows, countries: countryTable }, { ...tablesFixture(dataset.columns, keys), key: keys.key, metadata: dataset.metadata, chunkRows: 64 });

// Saved export shapes (docs/design/saved-shapes.md): the tables fixtures with spec/fixtures/saved-shapes.json.
const savedShapes = JSON.parse(fs.readFileSync(path.join(dir, 'saved-shapes.json'), 'utf8')).shapes;
const shapesBase = { metadata: dataset.metadata, chunkRows: 64, key: keys.key, shapes: savedShapes };
write(path.join(dir, 'js-shapes-key.jzm'), { people: rows, countries: countryTable }, { ...tablesFixture(dataset.columns), ...shapesBase });
write(path.join(dir, 'js-shapes-access.jzm'), { people: rows, countries: countryTable }, { ...tablesFixture(dataset.columns, keys, shapesAccessFixture), ...shapesBase });

// Export shape (docs/design/export-shapes.md): the expected output of spec/fixtures/shape.json on the dataset.
const shape = JSON.parse(fs.readFileSync(path.join(dir, 'shape.json'), 'utf8'));
fs.writeFileSync(path.join(dir, 'shape-expected.json'), `${toJSON(open(write(null, rows, base)), { shape, pretty: true })}`);

// Links between tables (export-shapes.md section 7): spec/fixtures/shape-links.json on js-tables.jzm.
const linkShape = JSON.parse(fs.readFileSync(path.join(dir, 'shape-links.json'), 'utf8'));
const tablesFile = open(path.join(dir, 'js-tables.jzm'));
fs.writeFileSync(path.join(dir, 'shape-links-expected.json'), `${toJSON(tablesFile, { shape: linkShape, pretty: true })}`);
tablesFile.close();

// Nested columns (spec 5.4): the columns and rows both libraries write their *-nested.jzm from.
const nestedRows = nestedFixtureRows();
fs.writeFileSync(path.join(dir, 'nested.json'), `${JSON.stringify({ columns: NESTED_COLUMNS, rows: nestedRows }, null, 1)}
`);
write(path.join(dir, 'js-nested.jzm'), nestedRows, { columns: NESTED_COLUMNS, chunkRows: 64 });
// Decimals at several scales (spec 5.2, 10.4): the columns and rows both libraries write their *-decimals.jzm from.
const decimalRows = decimalFixtureRows();
fs.writeFileSync(path.join(dir, 'decimals.json'), `${JSON.stringify({ columns: DECIMAL_COLUMNS, rows: decimalRows }, null, 1)}
`);
write(path.join(dir, 'js-decimals.jzm'), decimalRows.map((r) => fromCanonical(DECIMAL_COLUMNS, r)), { columns: DECIMAL_COLUMNS, chunkRows: 4 });
// Filters on nested columns (spec 9.2), with the ids each selects in nested.json.
fs.writeFileSync(path.join(dir, 'nested-filters.json'), `${JSON.stringify(NESTED_FILTERS.map(([filter, test]) => ({ filter, ids: nestedRows.filter(test).map((r) => r.id) })), null, 1)}
`);
// Fields added by appending (spec 5.4): the first rows written before the last fields existed, the rest appended.
const grownFile = path.join(dir, 'js-nested-grown.jzm');
write(grownFile, nestedRows.slice(0, NESTED_GROWN_SPLIT).map((row) => nestedRowBefore(row, false)), { columns: nestedColumnsBefore(NESTED_COLUMNS), chunkRows: 64 });
append(grownFile, { insert: nestedRows.slice(NESTED_GROWN_SPLIT), columns: NESTED_COLUMNS.filter((c) => c.name === 'staff' || c.name === 'head'), chunkRows: 64 });

// Code generation (J-8 Part 2, docs/design/schema-and-codegen.md section 3): a file whose columns exercise the type
// mapping and the naming rules of `jazmin schema --as cs|ts` - every scalar type, a nested object and a list, and
// names that are not plain identifiers (an underscore, a space, a hyphen), which need a [JazminProperty] attribute in
// C# and a quoted key in TypeScript. Read by the codegen goldens (spec/conformance/codegen) in both libraries.
const CODEGEN_COLUMNS = [
  { name: 'id', type: 'int', nullable: false },
  { name: 'first_name', type: 'string' },
  { name: 'full name', type: 'string' },
  { name: 'user-id', type: 'int' },
  { name: 'score', type: 'float' },
  { name: 'balance', type: 'decimal' },
  { name: 'joined', type: 'datetime' },
  { name: 'active', type: 'bool' },
  { name: 'photo', type: 'binary' },
  { name: 'extra', type: 'json' },
  { name: 'home_address', type: 'object', fields: [{ name: 'line_1', type: 'string' }, { name: 'post code', type: 'string' }, { name: 'zip', type: 'int' }] },
  { name: 'order_ids', type: 'list', item: { name: 'item', type: 'int' } },
];
const CODEGEN_ROWS = [
  { id: 1, first_name: 'Ann', 'full name': 'Ann Lee', 'user-id': 7, score: 1.5, balance: '12.50', joined: new Date('2024-01-02T00:00:00.000Z'), active: true, photo: Buffer.from('x'), extra: { k: 1 }, home_address: { line_1: '1 Road', 'post code': 'AB1', zip: 100 }, order_ids: [1, 2, null] },
  { id: 2, first_name: null, 'full name': null, 'user-id': null, score: null, balance: null, joined: null, active: null, photo: null, extra: null, home_address: null, order_ids: null },
];
write(path.join(dir, 'js-codegen-nested.jzm'), CODEGEN_ROWS, { columns: CODEGEN_COLUMNS, chunkRows: 64 });

console.log(`Fixtures written to ${dir}`);
