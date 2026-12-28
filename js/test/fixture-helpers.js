// Canonical (JSON-safe) form used by spec/fixtures/dataset.json:
// int -> decimal string, datetime -> ISO-8601 string, binary -> base64, others as JSON.

export function fromCanonical(columns, row) {
  const out = {};
  for (const c of columns) {
    const v = row[c.name] ?? null;
    if (v === null) out[c.name] = null;
    else if (c.type === 'int') out[c.name] = Number.isSafeInteger(Number(v)) ? Number(v) : BigInt(v);
    else if (c.type === 'datetime') out[c.name] = new Date(v);
    else if (c.type === 'binary') out[c.name] = Buffer.from(v, 'base64');
    else out[c.name] = v;
  }
  return out;
}

export function toCanonical(columns, row) {
  const out = {};
  for (const c of columns) {
    const v = row[c.name] ?? null;
    if (v === null) out[c.name] = null;
    else if (c.type === 'int') out[c.name] = String(v);
    else if (c.type === 'datetime') out[c.name] = v.toISOString();
    else if (c.type === 'binary') out[c.name] = Buffer.from(v).toString('base64');
    else out[c.name] = v;
  }
  return out;
}

/** Access options for the *-access.jzm fixtures (mirrored in the .NET InteropTests). */
export function accessFixture(keys) {
  return {
    partitionBy: 'country',
    columnGroups: { pii: ['balance', 'blob'] },
    grants: [
      { key: keys.bob, rows: ['ZA'], columns: ['*'], label: 'Bob' },
      { key: keys.sally, rows: ['BW', 'NA'], columns: '*', label: 'Sally' },
      { key: keys.carol, columns: ['*'], label: 'Carol', mode: 'online', expires: FIXTURE_EXPIRY },
      { key: keys.erin, columns: ['*'], label: 'Erin', expires: FIXTURE_EXPIRY },
    ],
  };
}

export const FIXTURE_EXPIRY = '2099-01-01T00:00:00.000Z';

/** What each key should see in an access fixture: [keyName, rowPredicate, hiddenColumns]. */
export const ACCESS_VIEWS = [
  ['key', () => true, []],
  ['bob', (r) => r.country === 'ZA', ['balance', 'blob']],
  ['sally', (r) => r.country === 'BW' || r.country === 'NA', []],
  ['carol', () => true, ['balance', 'blob']], // online: needs an unlock token
  ['erin', () => true, ['balance', 'blob']], // offline, expiring
];

/**
 * The *-tables*.jzm fixtures (several tables, D-3): the dataset as table 'people', then table 'countries' with one row
 * per country (canonical form). In the access variant both are partitioned by country, with the access fixture's grants.
 */
export const COUNTRY_COLUMNS = [
  { name: 'country', type: 'string', index: ['sorted'] },
  { name: 'people', type: 'int' },
  { name: 'firstId', type: 'int' },
];

export function countryRows(datasetRows) {
  const byCountry = new Map();
  for (const r of datasetRows) {
    if (r.country === null) continue;
    const c = byCountry.get(r.country) ?? { country: r.country, people: '0', firstId: r.id };
    c.people = String(Number(c.people) + 1);
    byCountry.set(r.country, c);
  }
  return [...byCountry.values()].sort((a, b) => (a.country < b.country ? -1 : a.country > b.country ? 1 : 0));
}

export function tablesFixture(datasetColumns, access, accessOf = accessFixture) {
  const { partitionBy, columnGroups, ...grants } = access ? accessOf(access) : {};
  return {
    ...(access ? { access: grants } : {}),
    tables: [
      { name: 'people', columns: datasetColumns, ...(access ? { partitionBy, columnGroups } : {}) },
      { name: 'countries', columns: COUNTRY_COLUMNS, sortedBy: ['country'], ...(access ? { partitionBy } : {}) },
    ],
  };
}

/** Countries each key sees in *-tables-access.jzm (the grants of ACCESS_VIEWS). */
export const COUNTRY_VIEWS = [
  ['key', () => true],
  ['bob', (c) => c.country === 'ZA'],
  ['sally', (c) => c.country === 'BW' || c.country === 'NA'],
  ['erin', () => true],
];

/** The *-appended*.jzm fixtures: rows [0, APPEND_SPLIT) written, the rest appended, then APPEND_DELETE applied. */
export const APPEND_SPLIT = 400;
export const APPEND_DELETE = { id: { lt: 10 } };

/** Rows of the dataset still live in an appended fixture. */
export const appendedLive = (r) => BigInt(r.id) >= 10n;

/**
 * *-many-partitions-access.jzm: rows [0, PARTITIONS_SPLIT[0]) written partitioned by id (more partitions than the
 * header lists, so a partition table), then rows up to PARTITIONS_SPLIT[1] appended (a delta) and APPEND_DELETE applied.
 */
export const PARTITIONS_SPLIT = [100, 120];

/** Access options for *-many-partitions-access.jzm (mirrored in the .NET InteropTests). */
export function partitionsFixture(keys) {
  return {
    partitionBy: 'id',
    columnGroups: { pii: ['balance', 'blob'] },
    grants: [
      { key: keys.bob, rows: ['7', '42', '105'], columns: ['*'], label: 'Bob' },
      { key: keys.sally, rows: '*', columns: '*', label: 'Sally' },
    ],
  };
}

/** What each key should see in *-many-partitions-access.jzm: [keyName, rowPredicate, hiddenColumns]. */
export const PARTITION_VIEWS = [
  ['key', () => true, []],
  ['bob', (r) => ['7', '42', '105'].includes(r.id), ['balance', 'blob']],
  ['sally', () => true, []],
];

/** A partition id no table has, as long as `id` (base64url): made up, the same on every run. */
export const madeUpPartition = (id) => Buffer.alloc(Buffer.from(id, 'base64url').length, 0x5a).toString('base64url');

/**
 * spec/fixtures/chunk-map/*.jzm: js-many-partitions-access.jzm written again (the same rows, options, append and
 * deletes) with an owner's chunk map (spec 7.6.5) that is wrong, one way per file. Every other section is as the
 * writer writes it, so the file is signed and opens; a reader must give the rows it gives for the file whose map is
 * right. `base` changes the map of the full write (chunks 0 to 99, one row and one partition each), `appended` the
 * section of the chunks appended since (100 to 119). Each takes and returns { rowCounts, partitions, partitionOf }.
 */
export const WRONG_CHUNK_MAPS = {
  // Each chunk of the full write is named in another chunk's partition: the chunk directories read do not hold it.
  'wrong-partition': { base: (m) => ({ ...m, partitionOf: [...m.partitionOf].reverse() }) },
  // The right number of chunks and of rows, but each odd chunk's rows are counted in the chunk before it.
  'wrong-rows': { base: (m) => ({ ...m, rowCounts: m.rowCounts.map((n, o) => (o % 2 ? 0 : n + (m.rowCounts[o + 1] ?? 0))) }) },
  // Chunk 20 is counted a row too many and chunk 80 a row too few: the chunks between them (21 to 79) have their true
  // partition and their true row count, and a first row that is one too high.
  'shifted-rows': { base: (m) => ({ ...m, rowCounts: m.rowCounts.map((n, o) => (o === 20 ? n + 1 : o === 80 ? n - 1 : n)) }) },
  // The map does not cover the table: its last chunk is missing.
  short: { appended: (m) => ({ ...m, rowCounts: m.rowCounts.slice(0, -1), partitionOf: m.partitionOf.slice(0, -1) }) },
  // The map covers a chunk more than the table has.
  long: { appended: (m) => ({ ...m, rowCounts: [...m.rowCounts, 1], partitionOf: [...m.partitionOf, 0] }) },
  // One chunk (42, which holds the row of id 42) is named in a partition the table does not have.
  'unknown-partition': { base: (m) => ({ ...m, partitions: m.partitions.map((id, p) => (p === m.partitionOf[42] ? madeUpPartition(id) : id)) }) },
  // The last appended chunk names a partition its section does not list.
  'unlisted-partition': { appended: (m) => ({ ...m, partitionOf: [...m.partitionOf.slice(0, -1), m.partitions.length] }) },
};

/**
 * *-regrouped-access.jzm: the dataset written with the access fixture's options, chunkRows 64 and regroup (issue #275).
 * The order both writers store its rows in: rows held per partition (country), a partition's rows written once it holds
 * chunkRows, the rest at the end, the partition held first first (no limit is reached with 500 rows).
 */
export function regroupedOrder(rows, partitionOf, chunkRows = 64) {
  const held = new Map();
  const stored = [];
  for (const row of rows) {
    const p = partitionOf(row);
    if (!held.has(p)) held.set(p, []);
    const list = held.get(p);
    list.push(row);
    if (list.length >= chunkRows) {
      held.delete(p);
      stored.push(...list);
    }
  }
  for (const list of held.values()) stored.push(...list);
  return stored;
}

/** Embedded files of the *-files-key.jzm and *-files-access.jzm fixtures (mirrored in the .NET InteropTests). */
export function fixtureFiles() {
  const pattern = Buffer.from(Array.from({ length: 600_000 }, (_, i) => (i * 31 + 7) & 255));
  return [
    { path: 'index.html', content: '<h1>JAZMIN interop</h1>' },
    { path: 'docs/za.bin', content: pattern, groups: ['ZA'] },
    { path: 'docs/shared.bin', content: pattern, groups: ['BW', 'NA'] }, // same bytes: stored once
    { path: 'img/logo.svg', content: '<svg xmlns="http://www.w3.org/2000/svg"/>', groups: ['template'] },
    { path: 'empty.txt', content: '' },
  ];
}

export const FIXTURE_PACKAGE = { entry: 'index.html', title: 'Interop' };

/**
 * Embedded files of the *-files-enriched.jzm fixtures (spec 6.8): report.html is seen through two file groups (ZA
 * and the file group 'template', both granted to Bob in filesAccessFixture) with per-group actions that differ, and
 * is a page of the document. The owner reads back the groups, the per-group actions and the page; each library writes
 * one and the others read it. Mirrored in the .NET and Rust interop tests.
 */
export function enrichedFiles() {
  return [
    { path: 'index.html', content: '<h1>JAZMIN enriched</h1>' },
    {
      path: 'report.html', content: '<h1>Report</h1>', groups: ['ZA', 'template'],
      groupActions: { ZA: { print: false, pdf: false }, template: { print: true } },
      page: { title: 'Report', order: 2 },
    },
  ];
}
export const ENRICHED_PACKAGE = { entry: 'index.html', title: 'Enriched' };

/**
 * The *-document-key.jzm fixtures: a document whose files say what viewers may do with them (actions), and page
 * settings for its PDFs (spec 6.8, format 1.4). Mirrored in the .NET InteropTests.
 */
export const DOCUMENT_FILES = [
  { path: 'index.html', content: '<h1>JAZMIN interop document</h1>', actions: { print: false, pdf: { format: 'A5', margin: { top: '12mm' } } } },
  { path: 'data.csv', content: 'a,b\n1,2\n', actions: { open: false, save: false } },
  { path: 'logo.svg', content: '<svg xmlns="http://www.w3.org/2000/svg"/>' },
];
export const DOCUMENT_PACKAGE = { entry: 'index.html', title: 'Document', pdf: { format: 'Letter', landscape: true, scale: 0.9 } };

/**
 * The *-edit-key.jzm fixtures: a document that changes its rows (package.edit), and *-edit-changes.jzm, a change file
 * for it (sealed with the file's key): each library applies the other's (spec 7.9). Mirrored in the .NET InteropTests.
 */
export const EDIT_COLUMNS = [
  { name: 'claim', type: 'string', nullable: false }, { name: 'region', type: 'string', nullable: false }, { name: 'status', type: 'string' },
  { name: 'amount', type: 'decimal' }, { name: 'due', type: 'datetime' }, { name: 'note', type: 'string' },
];
export const EDIT_ROWS = [
  { claim: 'C-1', region: 'A', status: 'open', amount: '100.50', due: new Date(Date.UTC(2026, 9, 1)), note: null },
  { claim: 'C-2', region: 'A', status: 'open', amount: '20.00', due: null, note: 'call back' },
  { claim: 'C-3', region: 'B', status: 'closed', amount: '7.25', due: null, note: null },
];
export const EDIT_SETTINGS = { key: ['claim'], columns: ['region', 'status', 'amount', 'due', 'note'], add: true, delete: true };
export const EDIT_CHANGES = {
  update: [{ claim: 'C-1', status: 'paid', amount: '99.95', due: new Date(Date.UTC(2026, 10, 1)) }],
  add: [{ claim: 'C-9', region: 'B', status: 'new', note: 'from the document' }],
  delete: [{ claim: 'C-2' }],
};
/** The rows once EDIT_CHANGES are applied. */
export const EDIT_AFTER = [
  { ...EDIT_ROWS[0], status: 'paid', amount: '99.95', due: new Date(Date.UTC(2026, 10, 1)) },
  EDIT_ROWS[2],
  { claim: 'C-9', region: 'B', status: 'new', amount: null, due: null, note: 'from the document' },
];

/** Access options for *-files-access.jzm: the fixture grants, with Bob also granted the 'template' file group. */
export function filesAccessFixture(keys) {
  const access = accessFixture(keys);
  access.grants[0] = { ...access.grants[0], files: ['template'] };
  return access;
}

/**
 * *-locks-access.jzm (spec 6.8.1): the fixture grants (Bob also sees the 'template' file group) and stored files behind
 * locks of each kind. One lock covers two files; one file is in several blocks; two files are not locked. Mirrored in
 * the .NET InteropTests.
 */
export function lockFixtureFiles() {
  const pattern = Buffer.from(Array.from({ length: 600_000 }, (_, i) => (i * 17 + 3) & 255));
  return [
    { path: 'index.html', content: '<h1>JAZMIN locks</h1>' },
    { path: 'img/logo.svg', content: '<svg xmlns="http://www.w3.org/2000/svg"/>', groups: ['template'] },
    { path: 'contracts/za.txt', content: 'Contract for ZA', groups: ['ZA'], lock: 'contracts' },
    { path: 'contracts/terms.txt', content: 'Terms for every reader', lock: 'contracts' },
    { path: 'pay/slips.bin', content: pattern, groups: ['BW', 'NA'], lock: 'payroll' },
    { path: 'board/minutes.txt', content: 'Minutes of the board', lock: 'board' },
  ];
}

/** The locks of *-locks-access.jzm: a password, an unlock token from a key service of its own, and both. */
export const FIXTURE_LOCKS = {
  contracts: { password: 'open-contracts', iterations: 1000 },
  payroll: { online: true, keyService: 'https://pay.example/unlock' },
  board: { password: 'board-password', online: true, iterations: 1000 },
};

export const LOCKS_PACKAGE = { entry: 'index.html', title: 'Interop locks', keyService: 'https://keys.example/jazmin' };

/**
 * *-masks-access.jzm (spec 7.6.8): the dataset with three masked columns, each behind a lock of another kind. `score`
 * shows nothing; `name` is masked only in the rows with an id of 100 or more and shows its first and last characters;
 * `joined` shows nothing. Bob is granted two of them, Sally all three, Carol and Erin none. Mirrored in the .NET
 * InteropTests.
 */
export const MASK_LOCKS = {
  scores: { password: 'see-scores', iterations: 1000 },
  names: { online: true },
  dates: { password: 'see-dates', online: true, iterations: 1000 },
};

export function maskFixtureColumns(columns) {
  const masks = { score: { lock: 'scores', show: 'none' }, name: { lock: 'names', show: { first: 1, last: 2 }, rows: { id: { gte: 100 } } }, joined: { lock: 'dates' } };
  return columns.map((c) => (masks[c.name] ? { ...c, mask: masks[c.name] } : c));
}

export function masksAccessFixture(keys) {
  const access = accessFixture(keys);
  access.grants[0] = { ...access.grants[0], columns: ['*', 'mask.score', 'mask.name'] };
  return access;
}

/**
 * *-shapes-access.jzm: the tables fixture with the saved shapes of spec/fixtures/saved-shapes.json; Sally's key also sees
 * the named file group 'finance', whose shape uses balance.
 */
export function shapesAccessFixture(keys) {
  const access = accessFixture(keys);
  access.grants[1] = { ...access.grants[1], files: ['finance'] };
  return access;
}

/** Which embedded files each key sees in *-files-access.jzm. */
export const FILES_VIEWS = {
  key: ['docs/shared.bin', 'docs/za.bin', 'empty.txt', 'img/logo.svg', 'index.html'],
  bob: ['docs/za.bin', 'empty.txt', 'img/logo.svg', 'index.html'],
  sally: ['docs/shared.bin', 'empty.txt', 'index.html'],
  carol: ['docs/shared.bin', 'docs/za.bin', 'empty.txt', 'index.html'],
  erin: ['docs/shared.bin', 'docs/za.bin', 'empty.txt', 'index.html'],
};

/**
 * Nested columns (spec 5.4): spec/fixtures/nested.json holds these columns and rows, the rows in the form JSON output
 * writes them (all fields, nulls written; decimals as numbers, so without trailing zeros; dates with milliseconds;
 * binary as base64). Each library writes <writer>-nested.jzm from it, and its JSON output of either file is the rows.
 */
export const NESTED_COLUMNS = [
  { name: 'id', type: 'int', nullable: false },
  {
    name: 'staff', type: 'list', item: {
      type: 'object', fields: [
        { name: 'name', type: 'string' },
        { name: 'active', type: 'bool' },
        { name: 'score', type: 'float' },
        { name: 'pay', type: 'decimal' },
        { name: 'since', type: 'datetime' },
        { name: 'photo', type: 'binary' },
        { name: 'extra', type: 'json' },
        { name: 'tags', type: 'list', item: { type: 'string', nullable: false } },
        { name: 'projects', type: 'list', item: { type: 'object', fields: [{ name: 'code', type: 'string' }, { name: 'hours', type: 'int' }] } },
      ],
    },
  },
  { name: 'head', type: 'object', fields: [{ name: 'city', type: 'string' }, { name: 'at', type: 'object', fields: [{ name: 'lat', type: 'float' }, { name: 'lng', type: 'float' }] }] },
  { name: 'grid', type: 'list', item: { type: 'list', item: { type: 'int' } } },
];

/**
 * Decimals at several scales (spec 5.2, 10.4): spec/fixtures/decimals.json holds these columns and rows, each decimal as
 * its text. Each library writes <writer>-decimals.jzm from it. Equal values are written in more than one way (`1`,
 * `1.0`, `1.00`; `0`, `0.0`, `-0.0`), so the file shows what compares by value.
 */
export const DECIMAL_COLUMNS = [
  { name: 'id', type: 'int', nullable: false },
  { name: 'item', type: 'string' },
  { name: 'price', type: 'decimal' },
  { name: 'paid', type: 'decimal' },
];

export function decimalFixtureRows() {
  const prices = [
    ['tea', '1'], ['tea', '1.0'], ['tea', '1.00'], ['milk', '0'], ['milk', '0.0'], ['milk', '-0.0'], ['milk', '0.00'], ['rice', '2.5'], ['rice', '2.50'],
    ['rice', null], ['tea', '100'], ['tea', '100.00'], ['salt', '-3.10'], ['salt', '-3.1'], ['salt', '3.1'], [null, null],
    ['rice', '12345678901234567890.10'], ['rice', '12345678901234567890.1'], ['tea', '1.000'], ['salt', '3.10'],
  ];
  return prices.map(([item, price], i) => ({ id: String(i), item, price, paid: i % 4 === 3 ? null : `${i}.${'5'.padEnd(1 + (i % 3), '0')}` }));
}

/** Shapes that group decimals.json, each with its JSON: the same from every implementation (the Rust core gave it first). */
export const DECIMAL_GROUPS = [
  [{ $rows: { price: 'price', n: { $count: true }, ids: { $rows: 'id' } }, $groupBy: 'price' },
    '[{"price":1,"n":4,"ids":[0,1,2,18]},{"price":0,"n":4,"ids":[3,4,5,6]},{"price":2.5,"n":2,"ids":[7,8]},{"price":null,"n":2,"ids":[9,15]},{"price":100,"n":2,"ids":[10,11]},{"price":-3.10,"n":2,"ids":[12,13]},{"price":3.1,"n":2,"ids":[14,19]},{"price":12345678901234567890.10,"n":2,"ids":[16,17]}]'],
  [{ $rows: { item: 'item', price: 'price', n: { $count: true }, sum: { $sum: 'paid' } }, $groupBy: ['item', 'price'] },
    '[{"item":"tea","price":1,"n":4,"sum":23.000},{"item":"milk","price":0,"n":4,"sum":16.500},{"item":"rice","price":2.5,"n":2,"sum":8.500},{"item":"rice","price":null,"n":1,"sum":9.5},{"item":"tea","price":100,"n":2,"sum":10.50},{"item":"salt","price":-3.10,"n":2,"sum":26.00},{"item":"salt","price":3.1,"n":2,"sum":14.500},{"item":null,"price":null,"n":1,"sum":null},{"item":"rice","price":12345678901234567890.10,"n":2,"sum":34.000}]'],
  [{ $rows: { price: 'price', n: { $count: true }, low: { $min: 'paid' } }, $groupBy: 'price', $sort: ['-price'] },
    '[{"price":12345678901234567890.10,"n":2,"low":16.50},{"price":100,"n":2,"low":10.50},{"price":3.1,"n":2,"low":14.500},{"price":2.5,"n":2,"low":8.500},{"price":1,"n":4,"low":0.5},{"price":0,"n":4,"low":4.50},{"price":-3.10,"n":2,"low":12.5},{"price":null,"n":2,"low":9.5}]'],
];

export function nestedFixtureRows() {
  return Array.from({ length: 150 }, (_, i) => ({
    id: i,
    staff: i % 7 === 0 ? null : i % 5 === 0 ? [] : Array.from({ length: 1 + (i % 4) }, (_, n) => (n === 2 ? null : {
      name: n === 1 ? null : `E${i}-${n} ${['Zoë 👋', 'Côte d’Ivoire', 'plain'][i % 3]}`,
      active: n === 3 ? null : (i + n) % 2 === 0,
      score: (i * 10 + n) / 4,
      pay: n === 1 ? null : i * 100 + n + 0.5,
      since: new Date(Date.UTC(2024, 0, 1) + (i + n) * 86_400_000 + n * 1_000).toISOString(),
      photo: n === 0 ? Buffer.from([i & 255, 0, 255]).toString('base64') : null,
      extra: n === 3 ? { i, list: [1, 'x', null] } : null,
      tags: i % 4 === 0 ? [] : ['a', `t${n}`],
      projects: n === 1 ? null : Array.from({ length: (i + n) % 3 }, (_, k) => ({ code: k === 1 ? null : `P${(i + k) % 9}`, hours: k === 2 ? null : k * 8 })),
    })),
    head: i % 3 === 0 ? null : { city: i % 2 === 0 ? 'Durban' : null, at: i % 4 === 1 ? null : { lat: -29.5 + i / 8, lng: 31 - i / 16 } },
    grid: i % 4 === 0 ? null : [[], [1, null, i], [null]],
  }));
}

/**
 * *-nested-grown.jzm (spec 5.4, fields added by appending): rows [0, NESTED_GROWN_SPLIT) of nested.json written before
 * the last fields existed (staff items without `projects`, `head` without `at`), the rest appended with every field.
 */
export const NESTED_GROWN_SPLIT = 100;

/** The nested columns without the fields added later. */
export function nestedColumnsBefore(columns) {
  const copy = JSON.parse(JSON.stringify(columns));
  copy.find((c) => c.name === 'staff').item.fields.pop();
  copy.find((c) => c.name === 'head').fields.pop();
  return copy;
}

/** A nested.json row without the fields added later (to write before they existed), or with them null (as read back). */
export function nestedRowBefore(row, asRead) {
  const strip = (o, name) => {
    if (!o) return o;
    const { [name]: dropped, ...rest } = o;
    void dropped;
    return asRead ? { ...rest, [name]: null } : rest;
  };
  return { ...row, staff: row.staff && row.staff.map((s) => strip(s, 'projects')), head: strip(row.head, 'at') };
}

/**
 * Filters on nested columns (spec 9.2) over nested.json's rows, each with the condition it means in plain JavaScript (on
 * the rows as nested.json holds them): spec/fixtures/nested-filters.json lists each filter and the ids it selects.
 */
export const NESTED_FILTERS = [
  [{ staff: { any: { pay: { gte: 1000 }, active: true } } }, (r) => r.staff?.some((s) => s && s.pay !== null && s.pay >= 1000 && s.active === true)],
  [{ staff: { all: { score: { gt: 3 } } } }, (r) => r.staff !== null && r.staff.every((s) => s && s.score > 3)],
  [{ staff: { any: { tags: { any: 't1' } } } }, (r) => r.staff?.some((s) => s?.tags?.includes('t1'))],
  [{ staff: { any: { projects: { any: { hours: 8, code: null } } } } }, (r) => r.staff?.some((s) => s?.projects?.some((p) => p.hours === 8 && p.code === null))],
  [{ head: { match: { city: 'Durban', at: { match: { lat: { lt: -20 } } } } } }, (r) => r.head?.city === 'Durban' && r.head.at !== null && r.head.at.lat < -20],
  [{ head: { match: { at: null } } }, (r) => r.head !== null && r.head.at === null],
  [{ grid: { any: { any: { gte: 100 } } } }, (r) => r.grid?.some((row) => row?.some((v) => v !== null && v >= 100))],
  [{ or: [{ staff: { any: { name: { startsWith: 'E1' } } } }, { head: null }] }, (r) => r.staff?.some((s) => s?.name?.startsWith('E1')) || r.head === null],
  [{ not: { staff: { any: { since: { gte: '2024-03-01T00:00:00.000Z' } } } } }, (r) => !r.staff?.some((s) => s && s.since >= '2024-03-01T00:00:00.000Z')],
  [{ staff: { any: { pay: 100.5 } } }, (r) => r.staff?.some((s) => s?.pay === 100.5)],
];

/**
 * Limits per key (spec 7.9.1), from spec/fixtures/edit-limits.json: the write options of the access file (`lost`: the
 * limited key's limit lost, as an older release's append leaves it; `kept`: settings that allow no more than the limit).
 */
export function editLimitsOptions(limits, keys, { lost = false, kept = false } = {}) {
  return {
    columns: limits.columns, key: keys.key, files: limits.files,
    package: kept ? { ...limits.package, edit: limits.kept.edit } : limits.package,
    access: {
      partitionBy: limits.partitionBy,
      grants: limits.grants.map(({ key, edit, ...g }) => ({
        ...g, key: keys[key], ...(lost && key === limits.lost.key ? { editLost: true } : edit && !(kept && limits.kept.unlimited.includes(key)) ? { edit } : {}),
      })),
    },
  };
}

/** The rows of edit-limits.json's change file, every column filled in (null where the row doesn't set it). */
export function editLimitsChangeRows(limits) {
  const blank = Object.fromEntries(limits.change.columns.flatMap((n) => [[n, null], [`jazmin.before.${n}`, null]]));
  return limits.change.rows.map((row) => ({ ...blank, ...row }));
}

/** The change file's columns. */
export function editLimitsChangeColumns(limits) {
  return [
    { name: 'jazmin.op', type: 'string', nullable: false }, { name: 'jazmin.set', type: 'json' }, { name: 'ack', type: 'string', nullable: false },
    ...limits.change.columns.flatMap((n) => [{ name: n, type: 'string' }, { name: `jazmin.before.${n}`, type: 'string' }]),
  ];
}
