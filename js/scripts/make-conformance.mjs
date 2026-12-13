// Writes the conformance suite's case files (spec/conformance/cases) and shared row sets (spec/conformance/rows).
// The cases are listed below; each one's `expect` is what this library gives. That alone proves nothing: a case
// counts because the .NET tests (ConformanceTests) then pass the same file, and because rows are checked here against
// the fixtures' own data (dataset.json, nested-filters.json) wherever those say what the answer is.
//
//   node scripts/make-conformance.mjs           write the files
//   node scripts/make-conformance.mjs --check   fail if a file would change (CI)
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { FIXTURES, SUITE, run } from '../test/conformance-helpers.js';

const check = process.argv.includes('--check');
const read = (file) => JSON.parse(fs.readFileSync(path.join(FIXTURES, file), 'utf8'));
const dataset = read('dataset.json');
const nestedFilters = read('nested-filters.json');

const KEY = { $ref: 'fixtures/keys.json#/key' };
const PASSWORD = { $ref: 'fixtures/keys.json#/password' };
const ACCESS_KEY = { $ref: 'fixtures/keys.json#/bob' };
// A master key that opens none of these files: made up, and published with the signed fixtures.
const OTHER_KEY = { $ref: 'fixtures/publisher/expected.json#/secrets/key' };
const both = (name) => [`js-${name}.jzm`, `dotnet-${name}.jzm`];

/** Rows that must equal a row set: the fixtures' dataset, or a file under spec/conformance/rows this script writes. */
const SETS = {
  dataset: { ref: 'fixtures/dataset.json#/rows', rows: dataset.rows },
  appended: { ref: 'conformance/rows/appended.json', rows: dataset.rows.filter((r) => BigInt(r.id) >= 10n) }, // rows with id < 10 were deleted
  countries: { ref: 'conformance/rows/countries.json' },
  nested: { ref: 'conformance/rows/nested.json' },
  'nested-grown': { ref: 'conformance/rows/nested-grown.json' },
};

const groups = [];
/** A group is one case file: `level/name.json`. */
function group(level, name, about, build) {
  const cases = [];
  const add = (id, spec, files, action, extra = {}) => cases.push({ id: `${level}/${name}/${id}`, spec, files, ...extra, do: action });
  build(add);
  groups.push({ level, name, about, cases });
}

const ids = (filter, options = {}) => ({ op: 'find', filter, select: ['id'], ...options });

// Damaged files the two libraries answer differently when everything is read: allowed to read, allowed to refuse.
// package-duplicate-name: the package settings repeat a name. Both libraries refuse it when the settings are asked for;
// only this library's verify() reads the settings, so only this library refuses it here (#339).
const EITHER_WAY = new Set(['package-duplicate-name']);

// ---- plain: files with no key ----

const PLAIN = [...both('plain'), 'browser-plain.jzm', ...both('brotli'), ...both('paged-compact')];

group('plain', 'dataset', 'The shared dataset (fixtures/dataset.json) in files with no key: stored as it comes, with Brotli, written by '
  + 'the browser writer, and with sorted indexes in small pages (spec 8.3) whose keys are stored as differences (8.1).', (add) => {
  add('rows', ['4', '5', '6.3'], PLAIN, { op: 'rows' }, { rows: 'dataset' });
  add('describe', ['6.1', '6.2', '6.6'], both('plain'), { op: 'describe' });
  add('describe-brotli', ['4.3', '6.2'], both('brotli'), { op: 'describe' });
  add('describe-browser', ['6.2'], ['browser-plain.jzm'], { op: 'describe' });
  add('describe-paged-compact', ['8.1', '8.3', '12'], both('paged-compact'), { op: 'describe' });
  add('verify', ['4.3'], PLAIN, { op: 'verify' });
  add('count', ['6.3'], PLAIN, { op: 'count' });
});

group('plain', 'paging', 'Parts of a table: an offset and a limit, the last rows first, chosen columns, and one row by its number.', (add) => {
  const files = [...both('plain'), ...both('brotli')];
  add('offset-and-limit', ['9.4'], files, { op: 'rows', offset: 10, limit: 5 });
  add('offset-past-the-end', ['9.4'], files, { op: 'rows', offset: 500 });
  add('limit-zero', ['9.4'], files, { op: 'rows', limit: 0 });
  add('reverse', ['9.4'], files, { op: 'rows', reverse: true, limit: 3 });
  add('reverse-with-offset', ['9.4'], files, { op: 'rows', reverse: true, offset: 498 });
  add('select', ['9.4'], files, { op: 'rows', select: ['name', 'id'], limit: 3 });
  add('get-first', ['6.3'], files, { op: 'get', row: 0 });
  add('get-middle', ['6.3'], files, { op: 'get', row: 250 });
  add('get-last', ['5.1', '6.3'], files, { op: 'get', row: 499 });
  add('get-past-the-end', ['6.3'], files, { op: 'get', row: 500 });
});

group('plain', 'appended', 'Files that were appended to (spec 11.2): 400 rows written, 100 appended, and the rows with an id '
  + 'under 10 deleted. A reader gives the rows that are left.', (add) => {
  const files = both('appended');
  add('rows', ['11.2'], files, { op: 'rows' }, { rows: 'appended' });
  add('describe', ['11.2', '6.1'], files, { op: 'describe' });
  add('count', ['11.2'], files, { op: 'count' });
  add('verify', ['11.2', '4.3'], files, { op: 'verify' });
  add('get-deleted-row', ['11.2'], files, { op: 'get', row: 0 });
  add('get-row-after-the-deleted', ['11.2'], files, { op: 'get', row: 10 });
  add('get-appended-row', ['11.2'], files, { op: 'get', row: 450 });
  add('reverse', ['11.2'], files, { op: 'rows', reverse: true, limit: 3, select: ['id'] });
  add('offset-counts-rows-left', ['11.2'], files, { op: 'rows', offset: 0, limit: 2, select: ['id'] });
});

group('plain', 'tables', 'Several tables in one file (spec 6.2): the dataset as "people", and a lookup table "countries".', (add) => {
  const files = both('tables');
  add('describe-first-table', ['6.2'], files, { op: 'describe' });
  add('rows-first-table', ['6.2'], files, { op: 'rows' }, { rows: 'dataset' });
  add('describe-people', ['6.2'], files, { op: 'describe' }, { table: 'people' });
  // Sorted by country, with a sorted index asked for on it: writers since 1.2.0 leave that index out (readers never used
  // it, spec 6.7), older ones wrote it. Both files are right, so the case does not say which indexes there are.
  add('describe-countries', ['6.2', '6.7'], files, { op: 'describe' }, { table: 'countries', omit: ['indexes'] });
  add('rows-countries', ['6.2'], files, { op: 'rows' }, { table: 'countries', rows: 'countries' });
  add('find-in-countries', ['6.2', '9.2'], files, { op: 'find', filter: { people: { gte: 100 } } }, { table: 'countries' });
  add('unknown-table', ['6.2'], files, { op: 'describe' }, { table: 'nobody' });
  add('verify', ['4.3'], files, { op: 'verify' });
});

group('plain', 'nested', 'Lists and objects (spec 5.4), and fields added to them by a later append: rows written before read the '
  + 'new fields as null.', (add) => {
  add('describe', ['5.4', '12'], both('nested'), { op: 'describe' });
  add('rows', ['5.4'], both('nested'), { op: 'rows' }, { rows: 'nested' });
  add('get', ['5.4'], both('nested'), { op: 'get', row: 37 });
  add('select-nested-columns', ['5.4'], both('nested'), { op: 'rows', select: ['head', 'grid'], offset: 20, limit: 4 });
  add('verify', ['5.4', '4.3'], both('nested'), { op: 'verify' });
  add('grown-describe', ['5.4', '11.2'], both('nested-grown'), { op: 'describe' });
  add('grown-rows', ['5.4', '11.2'], both('nested-grown'), { op: 'rows' }, { rows: 'nested-grown' });
  add('grown-verify', ['5.4', '4.3'], both('nested-grown'), { op: 'verify' });
});

group('plain', 'damaged', 'Damaged files (fixtures/damaged), each of which once made a reader fail the wrong way. Reading everything '
  + 'in the file ends in a format error: never another error, a hang or a crash (spec 11).', (add) => {
  for (const name of fs.readdirSync(path.join(FIXTURES, 'damaged')).filter((f) => f.endsWith('.jzm')).sort()) {
    add(name.replace(/\.jzm$/, ''), ['11'], [`damaged/${name}`], { op: 'read-all' }, { damaged: true, eitherWay: EITHER_WAY.has(name.replace(/\.jzm$/, '')) });
  }
});

// ---- query: filters (spec 9) ----

const FILTERS = [
  ['eq-shorthand', { country: 'BW' }],
  ['eq', { country: { eq: 'ZA' } }],
  ['eq-text-with-accents', { country: 'Côte d’Ivoire' }],
  ['eq-int-given-as-text', { id: '42' }],
  ['eq-int-given-as-number', { id: 42 }],
  ['eq-int-beyond-2-to-the-53', { id: '9007199254740993' }],
  ['eq-bool', { active: true }],
  ['eq-bool-false', { active: false }],
  ['eq-decimal-text', { balance: '250.50' }],
  ['eq-decimal-other-scale', { balance: '250.5' }],
  ['eq-float', { score: 22.5 }],
  ['eq-datetime', { joined: '2015-03-14T22:00:00.000Z' }],
  ['eq-nothing-matches', { country: 'XX' }],
  ['ne', { country: { ne: 'BW' } }],
  ['ne-leaves-nulls-out', { active: { ne: true } }],
  ['in', { country: { in: ['BW', 'ZA', 'XX'] } }],
  ['in-ints', { id: { in: [3, '5', 700] } }],
  ['in-empty', { country: { in: [] } }],
  ['gt-int', { id: { gt: 495 } }],
  ['gt-int-beyond-2-to-the-53', { id: { gt: '9007199254740992' } }],
  ['gte-lt-int', { id: { gte: 100, lt: 110 } }],
  ['lte-int', { id: { lte: '20' } }],
  ['gt-float', { score: { gt: 84 } }],
  ['lt-float-negative', { score: { lt: -39 } }],
  ['gte-decimal', { balance: { gte: '499.5' } }],
  ['lt-decimal-number', { balance: { lt: 3 } }],
  ['datetime-range', { joined: { gte: '2015-03-01T00:00:00.000Z', lt: '2015-03-05T00:00:00.000Z' } }],
  ['gt-text', { country: { gt: 'ZA' } }],
  ['gt-bool', { active: { gt: false } }],
  ['lte-text', { name: { lte: 'Person 100 Zz' } }],
  ['contains', { name: { contains: 'Zoë' } }],
  ['contains-is-case-sensitive', { name: { contains: 'zoë' } }],
  ['contains-two-characters', { name: { contains: 'ë ' } }],
  ['contains-emoji', { name: { contains: '👋' } }],
  ['icontains', { name: { icontains: 'johnson' } }],
  ['icontains-upper', { name: { icontains: 'NDLOVU' } }],
  ['icontains-accent', { name: { icontains: 'ZOË' } }],
  ['startsWith', { name: { startsWith: 'Person 1' } }],
  ['startsWith-whole-value', { name: { startsWith: 'Person 1 Smith' } }],
  ['startsWith-empty', { name: { startsWith: '' } }],
  ['isNull', { country: { isNull: true } }],
  ['isNull-false', { blob: { isNull: false }, id: { lt: 12 } }],
  ['null-shorthand', { score: null }],
  ['isNull-json', { extra: { isNull: true } }],
  ['and-of-members', { active: true, score: { gt: 50 } }],
  ['and', { and: [{ country: 'ZA' }, { score: { gte: 50 } }] }],
  ['or', { or: [{ id: { lt: 3 } }, { id: { gt: 497 } }] }],
  ['not', { not: { country: { in: ['BW', 'NA', 'ZW', 'ZA'] } } }],
  ['not-leaves-nulls-out', { not: { active: true }, id: { lt: 20 } }],
  ['or-inside-and', { country: 'NA', or: [{ name: { contains: 'Smith' } }, { score: { gt: 80 } }] }],
  ['every-row', {}],
];
const REFUSED = [
  ['unknown-column', { nobody: 1 }],
  ['unknown-operator', { id: { near: 1 } }],
  ['contains-on-an-int', { id: { contains: '1' } }],
  ['text-for-an-int', { id: 'forty' }],
  ['in-without-a-list', { country: { in: 'BW' } }],
  ['any-on-a-column-that-is-not-a-list', { name: { any: 'x' } }],
];

group('query', 'operators', 'Every operator of the filter language (spec 9.2) on the shared dataset: the ids of the rows each '
  + 'filter selects, in file order. The same from a scan and from the indexes of every layout (plain, small index pages, '
  + 'no indexes at all in the browser writer\'s file).', (add) => {
  const files = [...both('plain'), ...both('paged-compact'), 'browser-plain.jzm'];
  for (const [name, filter] of FILTERS) add(name, name.includes('null') || name.includes('Null') ? ['9.2', '9.3'] : ['9.1', '9.2'], files, ids(filter));
});

group('query', 'counts', 'count() gives the number of rows find() gives (spec 9), from indexes and statistics where it can.', (add) => {
  const files = [...both('plain'), ...both('paged-compact'), 'browser-plain.jzm'];
  for (const [name, filter] of FILTERS) add(name, ['9.2'], files, { op: 'count', filter });
});

group('query', 'refused', 'Filters a reader must refuse (spec 9.2): an unknown column or operator, and an operator the column\'s '
  + 'type does not take.', (add) => {
  for (const [name, filter] of REFUSED) add(name, ['9.2'], both('plain'), ids(filter));
});

group('query', 'paging', 'A filter with an offset, a limit and the last rows first: offset and limit count the rows that match.', (add) => {
  const files = [...both('plain'), ...both('paged-compact')];
  add('limit', ['9.4'], files, ids({ country: 'BW' }, { limit: 4 }));
  add('offset-and-limit', ['9.4'], files, ids({ country: 'BW' }, { offset: 95, limit: 10 }));
  add('reverse', ['9.4'], files, ids({ country: 'BW' }, { reverse: true, limit: 4 }));
  add('reverse-offset', ['9.4'], files, ids({ name: { icontains: 'smith' } }, { reverse: true, offset: 2, limit: 3 }));
  add('whole-rows', ['9.4'], files, { op: 'find', filter: { id: { in: [1, 250, '9007199254740993'] } } });
  add('select', ['9.4'], files, { op: 'find', filter: { id: 7 }, select: ['balance', 'joined', 'blob', 'extra'] });
});

group('query', 'appended', 'Filters on files that were appended to: deleted rows are never returned, and appended rows are found '
  + 'through the indexes the append added (spec 8.3, 11.2).', (add) => {
  const files = both('appended');
  for (const [name, filter] of [
    ['deleted-rows-are-gone', { id: { lt: 15 } }],
    ['across-the-append', { id: { gte: 395, lt: 405 } }],
    ['eq-in-both-parts', { country: 'ZA' }],
    ['icontains-in-both-parts', { name: { icontains: 'johnson' } }],
    ['isNull', { country: null }],
    ['datetime-range', { joined: { gte: '2015-05-20T00:00:00.000Z' } }],
  ]) {
    add(name, ['9.2', '11.2'], files, ids(filter));
    add(`${name}-count`, ['9.2', '11.2'], files, { op: 'count', filter });
  }
});

group('query', 'nested', 'Filters on lists and objects (spec 9.2: any, all, match), with the ids fixtures/nested-filters.json lists.', (add) => {
  nestedFilters.forEach((item, i) => add(`filter-${String(i + 1).padStart(2, '0')}`, ['5.4', '9.2', '9.3'], both('nested'), ids(item.filter), { ids: item.ids }));
});

// ---- encrypted: files with a key or a password (spec 7.1-7.5) ----

const WITH_KEY = [...both('key'), 'browser-key.jzm', ...both('paged-key')];
const WITH_PASSWORD = [...both('password'), 'browser-password.jzm'];

group('encrypted', 'key', 'Files encrypted with a master key (spec 7.2, 7.3): the same rows and answers as the plain files.', (add) => {
  const open = { key: KEY };
  add('rows', ['7.3', '7.4'], WITH_KEY, { op: 'rows' }, { open, rows: 'dataset' });
  add('describe', ['7.3'], both('key'), { op: 'describe' }, { open });
  add('describe-paged', ['7.3', '8.3'], both('paged-key'), { op: 'describe' }, { open });
  add('describe-browser', ['7.3'], ['browser-key.jzm'], { op: 'describe' }, { open });
  add('verify', ['7.5'], WITH_KEY, { op: 'verify' }, { open });
  add('find', ['7.3', '9.2'], WITH_KEY, ids({ country: 'ZA', score: { gte: 50 } }), { open });
  add('find-through-paged-indexes', ['8.3'], WITH_KEY, ids({ name: { startsWith: 'Person 1' } }), { open });
  add('get', ['7.3'], WITH_KEY, { op: 'get', row: 499 }, { open });
  add('count', ['7.3'], WITH_KEY, { op: 'count', filter: { active: true } }, { open });
});

group('encrypted', 'password', 'Files encrypted with a password (spec 7.2: PBKDF2, with the salt and iteration count in the preamble).', (add) => {
  const open = { password: PASSWORD };
  add('rows', ['7.2', '7.3'], WITH_PASSWORD, { op: 'rows' }, { open, rows: 'dataset' });
  add('describe', ['7.2'], both('password'), { op: 'describe' }, { open });
  add('describe-browser', ['7.2'], ['browser-password.jzm'], { op: 'describe' }, { open });
  add('verify', ['7.5'], WITH_PASSWORD, { op: 'verify' }, { open });
  add('find', ['7.2', '9.2'], WITH_PASSWORD, ids({ country: 'ZA', score: { gte: 50 } }), { open });
});

group('encrypted', 'refused', 'What does not open a file: no key, another key, the wrong kind of key or a wrong password. Each is '
  + 'a key error, and never a format error (spec 7.5).', (add) => {
  add('key-file-without-a-key', ['7.5'], WITH_KEY, { op: 'open' });
  add('key-file-with-another-key', ['7.5'], WITH_KEY, { op: 'open' }, { open: { key: OTHER_KEY } });
  add('key-file-with-an-access-key', ['7.5', '7.6'], WITH_KEY, { op: 'open' }, { open: { key: ACCESS_KEY } });
  add('key-file-with-a-password', ['7.5'], WITH_KEY, { op: 'open' }, { open: { password: PASSWORD } });
  add('password-file-without-a-password', ['7.5'], WITH_PASSWORD, { op: 'open' });
  add('password-file-with-a-wrong-password', ['7.5'], WITH_PASSWORD, { op: 'open' }, { open: { password: 'not-the-password' } });
  add('password-file-with-a-key', ['7.5'], WITH_PASSWORD, { op: 'open' }, { open: { key: KEY } });
  add('plain-file-with-a-key', ['7.5'], both('plain'), { op: 'open' }, { open: { key: KEY } });
  add('plain-file-with-a-password', ['7.5'], both('plain'), { op: 'open' }, { open: { password: PASSWORD } });
});

// ---- write the files ----

const sets = new Map(); // name -> rows written under spec/conformance/rows
const files = new Map(); // path under spec/conformance -> text

for (const g of groups) {
  const cases = g.cases.map(({ id, spec, files: fixtures, table, open, rows: set, ids: expectIds, damaged, eitherWay, omit = [], do: action }) => {
    const results = fixtures.map((file) => run({ file, table, open, do: action }));
    for (const result of results) for (const member of omit) delete result.describe[member];
    for (let i = 1; i < results.length; i++) assert.deepEqual(results[i], results[0], `${id}: ${fixtures[i]} and ${fixtures[0]} differ`);
    // A damaged file whose damage this read does not meet: reading it is allowed, and so is refusing it.
    const expect = damaged && (eitherWay || !results[0].error) ? { errorIfAny: 'format' } : results[0];
    if (damaged) assert.ok(!results[0].error || results[0].error === 'format', `${id}: ${results[0].error}`);
    if (expectIds) assert.deepEqual(expect.rows.map((r) => Number(r.id)), expectIds, `${id}: not the ids the fixture lists`);
    if (set) {
      assert.ok(expect.rows, `${id}: ${JSON.stringify(expect)}`);
      const known = SETS[set];
      if (known.rows) assert.deepEqual(expect.rows, known.rows, `${id}: not the rows of ${set}`);
      else if (sets.has(set)) assert.deepEqual(expect.rows, sets.get(set), `${id}: not the rows of ${set}`);
      else sets.set(set, expect.rows);
      if (known.rows && known.ref.startsWith('conformance/')) sets.set(set, known.rows);
      expect.rows = { $ref: known.ref };
    }
    const out = { id, spec, files: fixtures };
    if (table !== undefined) out.table = table;
    if (open) out.open = open;
    return { ...out, do: action, expect };
  });
  files.set(`cases/${g.level}/${g.name}.json`, { level: g.level, about: g.about, cases });
}
for (const [name, rows] of sets) files.set(`rows/${name}.json`, rows);

/** One case, or one row, per line: small files that still show what changed in a diff. */
function text(value) {
  if (Array.isArray(value)) return `[\n${value.map((v) => JSON.stringify(v)).join(',\n')}\n]\n`;
  const { cases, ...head } = value;
  const lines = cases.map((c) => `    ${JSON.stringify(c)}`).join(',\n');
  return `${JSON.stringify(head, null, 2).replace(/\n}$/, '')},\n  "cases": [\n${lines}\n  ]\n}\n`;
}

let changed = 0;
const wanted = new Set();
for (const [name, value] of files) {
  const full = path.join(SUITE, name);
  wanted.add(path.normalize(full));
  const next = text(value);
  const now = fs.existsSync(full) ? fs.readFileSync(full, 'utf8').replaceAll('\r\n', '\n') : null;
  if (now === next) continue;
  changed++;
  if (check) console.error(`differs: spec/conformance/${name}`);
  else {
    fs.mkdirSync(path.dirname(full), { recursive: true });
    fs.writeFileSync(full, next);
  }
}
for (const folder of ['cases', 'rows']) {
  const dir = path.join(SUITE, folder);
  if (!fs.existsSync(dir)) continue;
  for (const entry of fs.readdirSync(dir, { recursive: true })) {
    const full = path.normalize(path.join(dir, entry));
    if (!full.endsWith('.json') || wanted.has(full)) continue;
    changed++;
    if (check) console.error(`not made by this script: ${full}`);
    else fs.rmSync(full);
  }
}
const total = groups.reduce((n, g) => n + g.cases.length, 0);
console.log(`${total} cases in ${groups.length} files, ${sets.size} row sets; ${changed} file(s) ${check ? 'differ' : 'written or removed'}`);
if (check && changed) process.exit(1);
