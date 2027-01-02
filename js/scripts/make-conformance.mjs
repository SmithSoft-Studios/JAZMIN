// Writes the conformance suite's case files (spec/conformance/cases) and shared row sets (spec/conformance/rows).
// The cases are listed below; each one's `expect` is what this library gives. That alone proves nothing: a case
// counts because the .NET tests (ConformanceTests) then pass the same file, and because rows are checked here against
// the fixtures' own data (dataset.json, nested-filters.json) wherever those say what the answer is.
//
//   node scripts/make-conformance.mjs           write the files
//   node scripts/make-conformance.mjs --check   fail if a file would change (CI)
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import Ajv2020 from 'ajv/dist/2020.js';
import { JazminKey, listFileUnlockTokens, listUnlockTokens } from '../src/index.js';
import { FIXTURES, SUITE, resolve, run, writeCase, writtenName } from '../test/conformance-helpers.js';

const check = process.argv.includes('--check');
const read = (file) => JSON.parse(fs.readFileSync(path.join(FIXTURES, file), 'utf8'));
const dataset = read('dataset.json');
const nestedFilters = read('nested-filters.json');

const KEY = { $ref: 'fixtures/keys.json#/key' };
const PASSWORD = { $ref: 'fixtures/keys.json#/password' };
const KDF = { $ref: 'fixtures/keys.json#/kdfIterations' }; // 1,000: the count the fixtures' password files are written with
const ACCESS_KEY = { $ref: 'fixtures/keys.json#/bob' };
// A master key that opens none of these files: made up, and published with the signed fixtures.
const OTHER_KEY = { $ref: 'fixtures/publisher/expected.json#/secrets/key' };
const both = (name) => [`js-${name}.jzm`, `dotnet-${name}.jzm`];

// The unlock tokens of the fixtures' online grants (spec 7.7), worked out with the owner key: a key service would
// give them out. Written first, because the cases below read them from the file as any implementation does.
// Only of the files the JavaScript library wrote, and of the Rust core's, which are written with the same token each
// time: a token belongs to one writing of a file, and the .NET tests write the dotnet-*.jzm fixtures again on every
// build, so those files have no token that lasts.
const tokens = {};
for (const file of fs.readdirSync(FIXTURES).filter((f) => /^(js|rust)-.*access\.jzm$/.test(f)).sort()) {
  const found = listUnlockTokens(path.join(FIXTURES, file), JazminKey.parse(read('keys.json').key));
  // And of its online locks of stored files (spec 6.8.1), as `lock-<id>`.
  const locks = listFileUnlockTokens(path.join(FIXTURES, file), JazminKey.parse(read('keys.json').key));
  if (found.length || locks.length) tokens[file] = Object.fromEntries([...found.map((t) => [t.label.toLowerCase(), t.token]), ...locks.map((t) => [`lock-${t.lockId}`, t.token])]);
}
const TOKENS_FILE = path.join(SUITE, 'unlock-tokens.json');
const tokensText = `${JSON.stringify(tokens, null, 2)}\n`;
let tokensChanged = 0;
if (!fs.existsSync(TOKENS_FILE) || fs.readFileSync(TOKENS_FILE, 'utf8').replaceAll('\r\n', '\n') !== tokensText) {
  tokensChanged = 1;
  if (check) {
    console.error('differs: spec/conformance/unlock-tokens.json');
    process.exit(1);
  }
  fs.writeFileSync(TOKENS_FILE, tokensText);
}

/** Rows that must equal a row set: the fixtures' dataset, or a file under spec/conformance/rows this script writes. */
const SETS = {
  dataset: { ref: 'fixtures/dataset.json#/rows', rows: dataset.rows },
  appended: { ref: 'conformance/rows/appended.json', rows: dataset.rows.filter((r) => BigInt(r.id) >= 10n) }, // rows with id < 10 were deleted
  countries: { ref: 'conformance/rows/countries.json' },
  nested: { ref: 'conformance/rows/nested.json' },
  // As fixtures/decimals.json, but for its one -0.0, which is written as 0.0 (spec 5.2).
  decimals: { ref: 'conformance/rows/decimals.json', rows: read('decimals.json').rows.map((r) => (r.price === '-0.0' ? { ...r, price: '0.0' } : r)) },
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

// ---- plain: files with no key ----

const NESTED = [...both('nested'), 'rust-nested.jzm'];
const PLAIN = [...both('plain'), 'browser-plain.jzm', 'rust-plain.jzm', ...both('brotli'), ...both('paged-compact')];

group('plain', 'dataset', 'The shared dataset (fixtures/dataset.json) in files with no key: stored as it comes, with Brotli, written by '
  + 'the browser writer, and with sorted indexes in small pages (spec 8.3) whose keys are stored as differences (8.1).', (add) => {
  add('rows', ['4', '5', '6.3'], PLAIN, { op: 'rows' }, { rows: 'dataset' });
  add('describe', ['6.1', '6.2', '6.6'], both('plain'), { op: 'describe' });
  add('describe-brotli', ['4.3', '6.2'], both('brotli'), { op: 'describe' });
  add('describe-browser', ['6.2'], ['browser-plain.jzm'], { op: 'describe' });
  // Written by the Rust core (rust/jazmin, tests/writer.rs), with the indexes js-plain.jzm has.
  add('describe-rust', ['6.2'], ['rust-plain.jzm'], { op: 'describe' });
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
  add('select-a-column-twice', ['9.5'], files, { op: 'rows', select: ['id', 'name', 'id'], limit: 3 });
  // A limit and an offset are whole numbers that are not negative (spec 9.6): a negative one is refused, not read as none.
  add('limit-negative', ['9.6'], files, { op: 'rows', limit: -1 });
  add('offset-negative', ['9.6'], files, { op: 'rows', offset: -1 });
  add('offset-negative-last-first', ['9.6'], files, { op: 'rows', reverse: true, offset: -1, limit: 2, select: ['id'] });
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
  // rust-tables.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) from the tables of js-tables.jzm.
  const files = [...both('tables'), 'rust-tables.jzm'];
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
  // Written by the Rust core (rust/jazmin, tests/writer.rs) from the rows of js-nested.jzm.
  add('describe-rust', ['5.4', '12'], ['rust-nested.jzm'], { op: 'describe' });
  add('rows', ['5.4'], NESTED, { op: 'rows' }, { rows: 'nested' });
  add('get', ['5.4'], NESTED, { op: 'get', row: 37 });
  add('select-nested-columns', ['5.4'], NESTED, { op: 'rows', select: ['head', 'grid'], offset: 20, limit: 4 });
  add('verify', ['5.4', '4.3'], NESTED, { op: 'verify' });
  add('grown-describe', ['5.4', '11.2'], both('nested-grown'), { op: 'describe' });
  add('grown-rows', ['5.4', '11.2'], both('nested-grown'), { op: 'rows' }, { rows: 'nested-grown' });
  add('grown-verify', ['5.4', '4.3'], both('nested-grown'), { op: 'verify' });
});

group('plain', 'decimals', 'Decimals written at several scales (spec 5.2; fixtures/decimals.json): equal values written in more '
  + 'than one way (1, 1.0, 1.00). Each reads back as it was written; a zero has no sign.', (add) => {
  add('rows', ['5.2'], both('decimals'), { op: 'rows' }, { rows: 'decimals' });
  add('describe', ['5.2', '6.2'], both('decimals'), { op: 'describe' });
});

group('plain', 'damaged', 'Damaged files (fixtures/damaged), each of which once made a reader fail the wrong way. Reading everything '
  + 'in the file ends in a format error: never another error, a hang or a crash (spec 11).', (add) => {
  for (const name of fs.readdirSync(path.join(FIXTURES, 'damaged')).filter((f) => f.endsWith('.jzm')).sort()) {
    add(name.replace(/\.jzm$/, ''), ['11'], [`damaged/${name}`], { op: 'read-all' }, { damaged: true });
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
  const files = [...both('plain'), ...both('paged-compact'), 'browser-plain.jzm', 'rust-plain.jzm'];
  for (const [name, filter] of FILTERS) add(name, name.includes('null') || name.includes('Null') ? ['9.2', '9.3'] : ['9.1', '9.2'], files, ids(filter));
});

group('query', 'decimals', 'Filters on decimals written at several scales (spec 5.2, 9.2): a decimal is compared by its value, '
  + 'so 1 selects the rows written 1, 1.0, 1.00 and 1.000. The ids of the rows, in file order.', (add) => {
  const files = both('decimals');
  for (const [name, filter, expected] of [
    ['eq', { price: 1 }, [0, 1, 2, 18]],
    ['eq-as-text-with-zeros', { price: '1.0000' }, [0, 1, 2, 18]],
    ['eq-zero', { price: 0 }, [3, 4, 5, 6]],
    ['eq-negative', { price: '-3.1' }, [12, 13]],
    ['eq-beyond-a-double', { price: '12345678901234567890.1' }, [16, 17]],
    ['ne', { price: { ne: '1.0' } }, [3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 16, 17, 19]],
    ['in', { price: { in: ['0.00', '3.10', '7'] } }, [3, 4, 5, 6, 14, 19]],
    ['gt', { price: { gt: '2.50' } }, [10, 11, 14, 16, 17, 19]],
    ['gte-and-lte', { price: { gte: '2.5', lte: '100.0' } }, [7, 8, 10, 11, 14, 19]],
    ['lt-zero', { price: { lt: 0 } }, [12, 13]],
    ['null', { price: null }, [9, 15]],
  ]) add(name, name === 'null' ? ['9.2', '9.3'] : ['5.2', '9.2'], files, ids(filter), { ids: expected });
  add('count', ['5.2', '9.2'], files, { op: 'count', filter: { price: '100.000' } });
});

group('query', 'counts', 'count() gives the number of rows find() gives (spec 9), from indexes and statistics where it can.', (add) => {
  const files = [...both('plain'), ...both('paged-compact'), 'browser-plain.jzm', 'rust-plain.jzm'];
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
  add('select-a-column-twice', ['9.5'], files, { op: 'find', filter: { id: 7 }, select: ['balance', 'id', 'balance'] });
  // Refused before any row is looked for: also where no row matches, and the last row is asked for first.
  add('select-a-column-twice-where-no-row-matches', ['9.5'], files, { op: 'find', filter: { id: -1 }, select: ['id', 'id'], reverse: true });
  add('select-an-unknown-column-where-no-row-matches', ['9.5'], files, { op: 'find', filter: { id: -1 }, select: ['id', 'nope'], reverse: true });
  add('limit-negative', ['9.6'], files, ids({ country: 'BW' }, { limit: -1 }));
  add('offset-negative', ['9.6'], files, ids({ country: 'BW' }, { offset: -1 }));
  add('limit-negative-where-no-row-matches', ['9.6'], files, ids({ id: -1 }, { limit: -1 }));
  add('offset-negative-where-no-row-matches', ['9.6'], files, ids({ id: -1 }, { offset: -1, reverse: true }));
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
  nestedFilters.forEach((item, i) => add(`filter-${String(i + 1).padStart(2, '0')}`, ['5.4', '9.2', '9.3'], NESTED, ids(item.filter), { ids: item.ids }));
});

// ---- encrypted: files with a key or a password (spec 7.1-7.5) ----

// rust-key.jzm and rust-password.jzm are written by the Rust core (rust/jazmin, tests/writer.rs).
const WITH_KEY = [...both('key'), 'browser-key.jzm', 'rust-key.jzm', ...both('paged-key')];
const WITH_PASSWORD = [...both('password'), 'browser-password.jzm', 'rust-password.jzm'];

group('encrypted', 'key', 'Files encrypted with a master key (spec 7.2, 7.3): the same rows and answers as the plain files.', (add) => {
  const open = { key: KEY };
  add('rows', ['7.3', '7.4'], WITH_KEY, { op: 'rows' }, { open, rows: 'dataset' });
  add('describe', ['7.3'], both('key'), { op: 'describe' }, { open });
  add('describe-paged', ['7.3', '8.3'], both('paged-key'), { op: 'describe' }, { open });
  add('describe-browser', ['7.3'], ['browser-key.jzm'], { op: 'describe' }, { open });
  add('describe-rust', ['7.3'], ['rust-key.jzm'], { op: 'describe' }, { open });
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
  add('describe-rust', ['7.2'], ['rust-password.jzm'], { op: 'describe' }, { open });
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

// ---- shared: access-controlled files (spec 7.6, 7.7) ----

const BOB = ACCESS_KEY; // rows of country ZA, without the column group "pii" (balance, blob)
const SALLY = { $ref: 'fixtures/keys.json#/sally' }; // rows of BW and NA, every column
const CAROL = { $ref: 'fixtures/keys.json#/carol' }; // every row, without "pii"; online: needs an unlock token
const ERIN = { $ref: 'fixtures/keys.json#/erin' }; // every row, without "pii"; expires in 2099
// rust-access.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) with the same grants.
const SHARED = [...both('access'), 'rust-access.jzm'];
const visible = (rows, hidden) => rows.map((r) => Object.fromEntries(Object.entries(r).filter(([name]) => !hidden.includes(name))));
const PII = ['balance', 'blob'];
SETS['shared-bob'] = { ref: 'conformance/rows/shared-bob.json', rows: visible(dataset.rows.filter((r) => r.country === 'ZA'), PII) };
SETS['shared-sally'] = { ref: 'conformance/rows/shared-sally.json', rows: dataset.rows.filter((r) => r.country === 'BW' || r.country === 'NA') };
SETS['shared-erin'] = { ref: 'conformance/rows/shared-erin.json', rows: visible(dataset.rows, PII) };

group('shared', 'owner', 'An access-controlled file opened with its owner key (spec 7.6): every row and column, as from a file '
  + 'with one key. The owner reads through the indexes, which only the owner has (7.6.5).', (add) => {
  const open = { key: KEY };
  add('rows', ['7.6.3', '7.6.6'], SHARED, { op: 'rows' }, { open, rows: 'dataset' });
  add('describe', ['7.6.5'], SHARED, { op: 'describe' }, { open });
  add('verify', ['7.6.4', '7.6.5'], SHARED, { op: 'verify' }, { open });
  add('count', ['7.6.6'], SHARED, { op: 'count' }, { open });
  add('get', ['7.6.6'], SHARED, { op: 'get', row: 499 }, { open });
  add('find', ['7.6.6', '9.2'], SHARED, ids({ country: 'ZA', score: { gte: 50 } }), { open });
  add('find-through-an-index', ['7.6.5', '8.1'], SHARED, ids({ name: { startsWith: 'Person 1' } }), { open });
  add('find-text-through-an-index', ['7.6.5', '8.2'], SHARED, ids({ name: { icontains: 'ndlovu' } }), { open });
  add('find-on-a-restricted-column', ['7.6.2', '9.2'], SHARED, ids({ balance: { gte: '499.5' } }), { open });
  add('count-with-a-filter', ['7.6.6', '9.2'], SHARED, { op: 'count', filter: { active: true } }, { open });
  add('reverse', ['7.6.6'], SHARED, { op: 'rows', reverse: true, limit: 3, select: ['id', 'balance'] }, { open });
});

group('shared', 'keys', 'The same file opened with access keys (spec 7.6.6): each key gets the partitions and column groups it was '
  + 'granted and nothing else. Bob: the rows of country ZA, without balance and blob. Sally: the rows of BW and NA, every '
  + 'column. Erin: every row, without balance and blob, with a key that expires in 2099 (7.7).', (add) => {
  const bob = { key: BOB };
  const sally = { key: SALLY };
  const erin = { key: ERIN };
  add('bob-rows', ['7.6.2', '7.6.6'], SHARED, { op: 'rows' }, { open: bob, rows: 'shared-bob' });
  add('bob-describe', ['7.6.5', '7.6.6'], SHARED, { op: 'describe' }, { open: bob });
  add('bob-count', ['7.6.6'], SHARED, { op: 'count' }, { open: bob });
  // Only the owner can check the whole file: an access key cannot open the sections of other keys.
  add('bob-verify', ['7.6.3'], SHARED, { op: 'verify' }, { open: bob });
  add('bob-find', ['7.6.6', '9.2'], SHARED, ids({ score: { gte: 50 } }), { open: bob });
  add('bob-find-another-partition', ['7.6.6'], SHARED, ids({ country: 'BW' }), { open: bob });
  add('bob-find-text', ['7.6.6', '9.2'], SHARED, ids({ name: { icontains: 'ndlovu' } }), { open: bob });
  add('bob-count-with-a-filter', ['7.6.6', '9.2'], SHARED, { op: 'count', filter: { name: null } }, { open: bob });
  add('bob-filter-on-a-hidden-column', ['7.6.6'], SHARED, ids({ balance: { gte: 1 } }), { open: bob });
  add('bob-select-a-hidden-column', ['7.6.6'], SHARED, { op: 'rows', select: ['id', 'balance'], limit: 2 }, { open: bob });
  add('bob-paging', ['7.6.6', '9.4'], SHARED, { op: 'rows', offset: 5, limit: 4, select: ['id', 'country'] }, { open: bob });
  add('bob-reverse', ['7.6.6', '9.4'], SHARED, { op: 'rows', reverse: true, limit: 3, select: ['id'] }, { open: bob });
  add('sally-rows', ['7.6.2', '7.6.6'], SHARED, { op: 'rows' }, { open: sally, rows: 'shared-sally' });
  add('sally-describe', ['7.6.5', '7.6.6'], SHARED, { op: 'describe' }, { open: sally });
  add('sally-find-on-a-restricted-column', ['7.6.2', '9.2'], SHARED, ids({ balance: { gte: '400' } }), { open: sally });
  add('erin-rows', ['7.6.6', '7.7'], SHARED, { op: 'rows' }, { open: erin, rows: 'shared-erin' });
  add('erin-describe', ['7.6.6', '7.7'], SHARED, { op: 'describe' }, { open: erin });
  add('erin-find', ['7.6.6', '7.7', '9.2'], SHARED, ids({ country: null }), { open: erin });
});

group('shared', 'access', 'Who a file is shared with (spec 7.6.5), as a reader says it. With the owner key: each grant by its key\'s '
  + 'id, never by its key, with its rows, column groups, label, kind, expiry, extra file groups and limit, and the columns '
  + 'of each column group. With an access key: its own id, whether it is an online key, its expiry and its limit. A '
  + 'file that is not shared gives null.', (add) => {
  const owner = { key: KEY };
  add('owner', ['7.6.5'], SHARED, { op: 'access' }, { open: owner });
  add('bob', ['7.6.5', '7.6.6'], SHARED, { op: 'access' }, { open: { key: BOB } });
  add('sally', ['7.6.5', '7.6.6'], SHARED, { op: 'access' }, { open: { key: SALLY } });
  add('erin-who-expires', ['7.6.5', '7.7'], SHARED, { op: 'access' }, { open: { key: ERIN } });
  add('owner-with-file-groups', ['7.6.5', '6.8'], [...both('files-access'), 'rust-files-access.jzm'], { op: 'access' }, { open: owner });
  add('owner-with-masked-columns', ['7.6.5', '7.6.8'], [...both('masks-access'), 'rust-masks-access.jzm'], { op: 'access' }, { open: owner });
  add('bob-with-masked-columns', ['7.6.5', '7.6.8'], [...both('masks-access'), 'rust-masks-access.jzm'], { op: 'access' }, { open: { key: BOB } });
  add('owner-of-an-appended-file', ['7.6.5', '11.2'], both('appended-access'), { op: 'access' }, { open: owner });
  add('owner-of-several-tables', ['7.6.5', '6.2'], both('tables-access'), { op: 'access' }, { open: owner, table: 'countries' });
  add('bob-of-several-tables', ['7.6.5', '6.2'], both('tables-access'), { op: 'access' }, { open: { key: BOB }, table: 'countries' });
  const LIMITS = ['edit-limits/js-edit-limits.jzm', 'edit-limits/dotnet-edit-limits.jzm', 'edit-limits/rust-edit-limits.jzm'];
  add('owner-with-limits', ['7.6.5', '7.9.1'], LIMITS, { op: 'access' }, { open: owner });
  add('sally-with-a-limit', ['7.6.5', '7.9.1'], LIMITS, { op: 'access' }, { open: { key: SALLY } });
  add('bob-without-a-limit', ['7.6.5', '7.9.1'], LIMITS, { op: 'access' }, { open: { key: BOB } });
  const LOST = ['edit-limits/js-edit-limits-lost.jzm', 'edit-limits/dotnet-edit-limits-lost.jzm'];
  add('owner-with-a-lost-limit', ['7.6.5', '7.9.1'], LOST, { op: 'access' }, { open: owner });
  add('sally-with-a-lost-limit', ['7.6.5', '7.9.1'], LOST, { op: 'access' }, { open: { key: SALLY } });
  add('a-file-with-one-key', ['7.6'], both('key'), { op: 'access' }, { open: owner });
  add('a-file-with-no-key', ['7.6'], both('plain'), { op: 'access' });
});

group('shared', 'refused', 'What does not open an access-controlled file (spec 7.6.6, 7.7): no key, a password, a master key that is '
  + 'not its owner\'s, and an online key without its unlock token.', (add) => {
  add('without-a-key', ['7.6'], SHARED, { op: 'open' });
  add('with-a-password', ['7.6'], SHARED, { op: 'open' }, { open: { password: PASSWORD } });
  add('with-another-master-key', ['7.6.6'], SHARED, { op: 'open' }, { open: { key: OTHER_KEY } });
  add('online-key-without-its-token', ['7.7'], SHARED, { op: 'open' }, { open: { key: CAROL } });
});

group('shared', 'layouts', 'Access-controlled files in the other layouts: rows regrouped by partition when written, rows appended and '
  + 'deleted (spec 11.2), more partitions than the header lists (6.3), and several tables (6.2), where a grant of a partition '
  + 'covers it in every table (7.6.2).', (add) => {
  const owner = { key: KEY };
  const bob = { key: BOB };
  const sally = { key: SALLY };
  // rust-regrouped-access.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) from the same rows: the same order.
  const regrouped = [...both('regrouped-access'), 'rust-regrouped-access.jzm'];
  add('regrouped-owner-ids', ['7.6.2'], regrouped, { op: 'rows', select: ['id'] }, { open: owner });
  add('regrouped-owner-find', ['7.6.5', '8.1'], regrouped, ids({ country: 'NA', score: { gt: 60 } }), { open: owner });
  add('regrouped-bob-ids', ['7.6.6'], regrouped, { op: 'rows', select: ['id'] }, { open: bob });
  add('regrouped-sally-count', ['7.6.6'], regrouped, { op: 'count' }, { open: sally });
  add('regrouped-verify', ['7.6.4'], regrouped, { op: 'verify' }, { open: owner });
  add('appended-owner-rows', ['7.6.6', '11.2'], both('appended-access'), { op: 'rows' }, { open: owner, rows: 'appended' });
  add('appended-owner-find', ['7.6.5', '11.2'], both('appended-access'), ids({ id: { gte: 395, lt: 405 } }), { open: owner });
  add('appended-bob-ids', ['7.6.6', '11.2'], both('appended-access'), { op: 'rows', select: ['id'] }, { open: bob });
  add('appended-bob-count', ['7.6.6', '11.2'], both('appended-access'), { op: 'count', filter: { id: { lt: 100 } } }, { open: bob });
  add('appended-sally-find', ['7.6.6', '11.2'], both('appended-access'), ids({ id: { gte: 395, lt: 405 } }), { open: sally });
  add('appended-verify', ['7.6.4', '11.2'], both('appended-access'), { op: 'verify' }, { open: owner });
  add('partitions-owner-ids', ['6.3', '7.6.6'], both('many-partitions-access'), { op: 'rows', select: ['id'] }, { open: owner });
  add('partitions-bob-rows', ['6.3', '7.6.6'], both('many-partitions-access'), { op: 'rows' }, { open: bob });
  add('partitions-sally-count', ['6.3', '7.6.4'], both('many-partitions-access'), { op: 'count' }, { open: sally });
  add('partitions-sally-find', ['6.3', '7.6.6'], both('many-partitions-access'), ids({ id: { gte: 95, lt: 105 } }), { open: sally });
  add('partitions-verify', ['6.3', '7.6.4'], both('many-partitions-access'), { op: 'verify' }, { open: owner });
  add('tables-owner-describe', ['6.2', '7.6.5'], both('tables-access'), { op: 'describe' }, { open: owner, table: 'countries', omit: ['indexes'] });
  add('tables-owner-countries', ['6.2', '7.6.6'], both('tables-access'), { op: 'rows' }, { open: owner, table: 'countries', rows: 'countries' });
  add('tables-bob-countries', ['6.2', '7.6.2'], both('tables-access'), { op: 'rows' }, { open: bob, table: 'countries' });
  add('tables-bob-people', ['6.2', '7.6.2'], both('tables-access'), { op: 'rows' }, { open: bob, table: 'people', rows: 'shared-bob' });
  add('tables-sally-countries', ['6.2', '7.6.2'], both('tables-access'), { op: 'rows' }, { open: sally, table: 'countries' });
  add('tables-sally-describe', ['6.2', '7.6.5'], both('tables-access'), { op: 'describe' }, { open: sally });
  add('tables-verify', ['6.2', '7.6.4'], both('tables-access'), { op: 'verify' }, { open: owner });
});

// ---- shared: an owner's chunk map that is wrong (spec 7.6.5) ----

// fixtures/chunk-map: js-many-partitions-access.jzm written again with a chunk map that is wrong, one way per file
// (scripts/make-chunk-map-fixtures.mjs). The files whose map is right come first, so every case's answer is theirs.
const WRONG_MAPS = ['wrong-partition', 'wrong-rows', 'shifted-rows', 'short', 'long', 'unknown-partition', 'unlisted-partition'].map((name) => `chunk-map/${name}.jzm`);

group('shared', 'chunk-map', 'The owner\'s chunk map (spec 7.6.5) only says where to look. The files of fixtures/chunk-map hold the rows of '
  + 'js-many-partitions-access.jzm (120 rows, a partition each, the rows with an id under 10 deleted) and a map that is wrong: '
  + 'chunks named in another partition (wrong-partition), rows counted in another chunk (wrong-rows), chunks with their true rows and a wrong first row (shifted-rows), a chunk too few (short) or '
  + 'too many (long), a partition the table does not have (unknown-partition), and one its section does not list '
  + '(unlisted-partition). A reader gives what it gives for the file whose map is right, whatever it does with the map; an '
  + 'access key never reads the map.', (add) => {
  const files = [...both('many-partitions-access'), ...WRONG_MAPS];
  const owner = { key: KEY };
  const bob = { key: BOB };
  const sally = { key: SALLY };
  // The table is partitioned by id, so a filter on id names its partitions and needs no map (7.6.6). A filter on
  // another indexed column gives row ids, and the map says which partitions hold them.
  const name = (i) => `Person ${i} ${['Johnson', 'Smith', 'Ndlovu', 'Zoë 👋'][i % 4]}`;
  add('owner-find-by-name', ['7.6.5', '8.1'], files, { op: 'find', filter: { name: name(42) } }, { open: owner });
  add('owner-find-by-name-odd-chunk', ['7.6.5', '8.1'], files, { op: 'find', filter: { name: name(57) } }, { open: owner });
  add('owner-find-by-name-last-chunk', ['7.6.5', '8.1'], files, { op: 'find', filter: { name: name(119) } }, { open: owner });
  add('owner-find-by-names', ['7.6.5', '8.1'], files, ids({ name: { in: [5, 11, 42, 100, 119].map(name).concat('Nobody') } }), { open: owner });
  add('owner-find-a-range-of-dates', ['7.6.5', '8.1', '11.2'], files, ids({ joined: { gte: '2015-01-28T17:00:00.000Z', lt: '2015-01-31T15:00:00.000Z' } }), { open: owner });
  add('owner-find-text-in-a-name', ['7.6.5', '8.2'], files, ids({ name: { icontains: 'person 11' } }), { open: owner });
  add('owner-find-by-index-and-more', ['7.6.5', '8.1', '9.2'], files, ids({ country: 'ZA', score: { gte: -20 } }), { open: owner });
  add('owner-find-reverse', ['7.6.5', '9.4'], files, ids({ name: { startsWith: 'Person 5' } }, { reverse: true, offset: 2, limit: 3 }), { open: owner });
  add('owner-count-by-name', ['7.6.5', '8.1'], files, { op: 'count', filter: { name: { in: [3, 42, 57, 119].map(name) } } }, { open: owner });
  add('owner-find-by-partition', ['7.6.5', '7.6.6'], files, { op: 'find', filter: { id: 42 } }, { open: owner });
  add('owner-find-by-partitions', ['7.6.5', '7.6.6'], files, ids({ id: { in: [5, 11, 42, 99, 100, 119, 500] } }), { open: owner });
  add('owner-get', ['7.6.5'], files, { op: 'get', row: 42 }, { open: owner });
  add('owner-get-odd-chunk', ['7.6.5'], files, { op: 'get', row: 57 }, { open: owner });
  add('owner-get-appended', ['7.6.5', '11.2'], files, { op: 'get', row: 100 }, { open: owner });
  add('owner-get-last', ['7.6.5', '11.2'], files, { op: 'get', row: 119 }, { open: owner });
  add('owner-get-deleted', ['7.6.5', '11.2'], files, { op: 'get', row: 3 }, { open: owner });
  add('owner-get-past-the-end', ['7.6.5'], files, { op: 'get', row: 120 }, { open: owner });
  add('owner-rows', ['7.6.5', '7.6.6'], files, { op: 'rows' }, { open: owner });
  add('owner-count', ['7.6.5'], files, { op: 'count' }, { open: owner });
  add('bob-rows', ['7.6.5', '7.6.6'], files, { op: 'rows' }, { open: bob });
  add('bob-find-by-id', ['7.6.5', '7.6.6'], files, { op: 'find', filter: { id: 42 } }, { open: bob });
  add('bob-get', ['7.6.5', '7.6.6'], files, { op: 'get', row: 105 }, { open: bob });
  add('bob-get-a-row-of-another-partition', ['7.6.5', '7.6.6'], files, { op: 'get', row: 57 }, { open: bob });
  add('sally-rows', ['7.6.5', '7.6.6'], files, { op: 'rows', select: ['id', 'balance'] }, { open: sally });
  add('sally-find-by-ids', ['7.6.5', '7.6.6'], files, ids({ id: { in: [5, 11, 42, 99, 100, 119, 500] } }), { open: sally });
  add('sally-get-last', ['7.6.5', '7.6.6'], files, { op: 'get', row: 119 }, { open: sally });
});

// ---- shared: online keys and the clock (spec 7.7) ----

const TOKEN = (file) => ({ $ref: `conformance/unlock-tokens.json#/${file}/carol` });
const mistyped = (token) => token.slice(0, -1) + (token.endsWith('A') ? 'B' : 'A');

group('shared', 'masks', 'Masked columns (spec 7.6.8): a key granted one is told it is there, and reads it only once its lock '
  + '(6.8.1) is opened. "score" is behind a password, "name" behind an unlock token and masked only in the rows with an id '
  + 'of 100 or more (the others are in "name_unmasked", and "name_shown" has what a masked name shows), "joined" behind '
  + 'both. Bob was granted two of them, Sally all three, Erin none. The tokens are those of the file the JavaScript '
  + 'library wrote, which the Rust core\'s file was written with too.', (add) => {
  // rust-masks-access.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) with the same masks and tokens.
  const files = [...both('masks-access'), 'rust-masks-access.jzm'];
  const JS = 'js-masks-access.jzm';
  const SAME_TOKENS = [JS, 'rust-masks-access.jzm'];
  const LOCK_TOKEN = (lock) => ({ $ref: `conformance/unlock-tokens.json#/${JS}/lock-${lock}` });
  const ERIN = { $ref: 'fixtures/keys.json#/erin' };
  const scores = { lock: 'scores', password: 'see-scores' };
  const names = { lock: 'names', unlockToken: LOCK_TOKEN('names') };
  const dates = { lock: 'dates', password: 'see-dates', unlockToken: LOCK_TOKEN('dates') };
  const some = { op: 'find', filter: { id: { in: [5, 50, 155, 152, 177] } } };
  // What each key is told, and reads, with every lock closed.
  for (const [who, key] of [['owner', KEY], ['bob', BOB], ['sally', SALLY], ['erin', ERIN]]) {
    add(`${who}-masked`, ['7.6.8'], files, { op: 'masked' }, { open: { key } });
    add(`${who}-locks`, ['7.6.8', '6.8.1'], files, { op: 'locks' }, { open: { key } });
    add(`${who}-describe`, ['7.6.8'], files, { op: 'describe' }, { open: { key } });
    add(`${who}-rows`, ['7.6.8'], files, some, { open: { key } });
  }
  add('a-masked-column-is-not-a-column-until-unlocked', ['7.6.8'], files, { op: 'find', filter: { score: { gt: 0 } } }, { open: { key: BOB } });
  add('a-masked-column-cannot-be-selected-until-unlocked', ['7.6.8'], files, { op: 'rows', select: ['id', 'score'], limit: 2 }, { open: { key: BOB } });
  add('what-a-masked-value-shows-is-a-column', ['7.6.8'], files, ids({ name_shown: { startsWith: 'P' }, id: { lt: 130 } }), { open: { key: BOB } });
  add('rows-that-are-not-masked', ['7.6.8'], files, ids({ name_unmasked: { contains: 'Smith' } }), { open: { key: BOB } });
  // A password: the column is among the key's columns, where it was defined.
  add('password-masked', ['7.6.8'], files, { op: 'masked' }, { open: { key: BOB, unlock: [scores] } });
  add('password-describe', ['7.6.8'], files, { op: 'describe' }, { open: { key: BOB, unlock: [scores] } });
  add('password-rows', ['7.6.8'], files, some, { open: { key: BOB, unlock: [scores] } });
  add('password-filter', ['7.6.8', '9.2'], files, ids({ score: { gt: 80 } }), { open: { key: BOB, unlock: [scores] } });
  add('password-select', ['7.6.8'], files, { op: 'rows', select: ['score', 'id'], limit: 3 }, { open: { key: BOB, unlock: [scores] } });
  add('password-count', ['7.6.8'], files, { op: 'count', filter: { score: null } }, { open: { key: SALLY, unlock: [scores] } });
  add('password-locks', ['7.6.8', '6.8.1'], files, { op: 'locks' }, { open: { key: SALLY, unlock: [scores] } });
  add('password-twice', ['7.6.8'], files, { op: 'describe' }, { open: { key: BOB, unlock: [scores, scores] } });
  add('password-wrong', ['7.6.8'], files, { op: 'describe' }, { open: { key: BOB, unlock: [{ lock: 'scores', password: 'see-score' }] } });
  add('password-missing', ['7.6.8'], files, { op: 'describe' }, { open: { key: BOB, unlock: [{ lock: 'scores' }] } });
  add('a-lock-the-key-was-not-granted', ['7.6.8'], files, { op: 'describe' }, { open: { key: BOB, unlock: [{ lock: 'dates', password: 'see-dates' }] } });
  add('a-key-with-no-masked-column-sees-no-lock', ['7.6.8'], files, { op: 'describe' }, { open: { key: ERIN, unlock: [scores] } });
  // Every lock is open to the owner key: opening one does nothing, whatever is given for what it needs.
  add('the-owner-unlocks-nothing', ['7.6.8'], files, { op: 'describe' }, { open: { key: KEY, unlock: [scores, { lock: 'scores', password: 'not the password' }] } });
  add('the-owner-and-a-lock-given-less-than-it-needs', ['7.6.8'], files, { op: 'describe' }, { open: { key: KEY, unlock: [{ lock: 'scores' }] } });
  add('the-owner-and-a-lock-the-file-does-not-have', ['7.6.8'], files, { op: 'describe' }, { open: { key: KEY, unlock: [{ lock: 'nobody', password: 'x' }] } });
  add('token-missing', ['7.6.8'], files, { op: 'describe' }, { open: { key: BOB, unlock: [{ lock: 'names', password: 'see-scores' }] } });
  add('token-that-is-not-one', ['7.6.8'], files, { op: 'describe' }, { open: { key: BOB, unlock: [{ lock: 'names', unlockToken: 'jzf1-AAAA' }] } });
  // An unlock token, and both: the tokens of the file the JavaScript library wrote.
  add('token-masked', ['7.6.8'], SAME_TOKENS, { op: 'masked' }, { open: { key: BOB, unlock: [names] } });
  add('token-describe', ['7.6.8'], SAME_TOKENS, { op: 'describe' }, { open: { key: BOB, unlock: [names] } });
  add('token-rows', ['7.6.8'], SAME_TOKENS, some, { open: { key: BOB, unlock: [names] } });
  add('token-filter', ['7.6.8', '9.2'], SAME_TOKENS, ids({ name: { contains: 'Smith' } }), { open: { key: SALLY, unlock: [names] } });
  add('token-of-another-lock', ['7.6.8'], SAME_TOKENS, { op: 'describe' }, { open: { key: BOB, unlock: [{ lock: 'names', unlockToken: LOCK_TOKEN('dates') }] } });
  add('token-of-another-file', ['7.6.8'], ['dotnet-masks-access.jzm'], { op: 'describe' }, { open: { key: BOB, unlock: [names] } });
  add('both', ['7.6.8'], SAME_TOKENS, some, { open: { key: SALLY, unlock: [dates] } });
  add('both-with-a-wrong-password', ['7.6.8'], SAME_TOKENS, { op: 'describe' }, { open: { key: SALLY, unlock: [{ ...dates, password: 'see-scores' }] } });
  add('every-lock-opened-masked', ['7.6.8'], SAME_TOKENS, { op: 'masked' }, { open: { key: SALLY, unlock: [dates, scores, names] } });
  add('every-lock-opened-describe', ['7.6.8'], SAME_TOKENS, { op: 'describe' }, { open: { key: SALLY, unlock: [dates, scores, names] } });
  add('every-lock-opened-rows', ['7.6.8'], SAME_TOKENS, some, { open: { key: SALLY, unlock: [dates, scores, names] } });
  add('verify', ['7.6.8', '7.6.5'], files, { op: 'verify' }, { open: { key: KEY } });
});

// ---- merged: a masked column as one column ----

group('merged', 'masks', 'Each masked column as one column, as viewers show it and exports give it (spec 7.6.8, "As one column"), in the '
  + 'files of the shared level\'s masks group: "score" is behind a password and shows nothing, "name" is behind an unlock '
  + 'token, masked in the rows with an id of 100 or more and shows its first character and its last two, "joined" is '
  + 'behind both. Bob was granted two of them, Sally all three, Erin none. A level of its own: an implementation that '
  + 'reads masked columns only as they are stored does not claim it.', (add) => {
  const files = [...both('masks-access'), 'rust-masks-access.jzm'];
  const JS = 'js-masks-access.jzm';
  const SAME_TOKENS = [JS, 'rust-masks-access.jzm'];
  const LOCK_TOKEN = (lock) => ({ $ref: `conformance/unlock-tokens.json#/${JS}/lock-${lock}` });
  const ERIN = { $ref: 'fixtures/keys.json#/erin' };
  const scores = { lock: 'scores', password: 'see-scores' };
  const names = { lock: 'names', unlockToken: LOCK_TOKEN('names') };
  const dates = { lock: 'dates', password: 'see-dates', unlockToken: LOCK_TOKEN('dates') };
  // Each masked column as one column: a row's value from the unmasked column, else the column once unlocked and
  // revealed, else what it shows.
  const merged = (more = {}) => ({ op: 'merged', filter: { id: { in: [5, 50, 155, 152, 177] } }, ...more });
  for (const [who, key] of [['owner', KEY], ['bob', BOB], ['sally', SALLY], ['erin', ERIN]]) {
    add(`${who}-merged`, ['7.6.8'], files, merged(), { open: { key } });
  }
  add('owner-merged-not-revealed', ['7.6.8'], files, merged({ reveal: false }), { open: { key: KEY } });
  add('password-merged', ['7.6.8'], files, merged(), { open: { key: BOB, unlock: [scores] } });
  add('password-merged-not-revealed', ['7.6.8'], files, merged({ reveal: false }), { open: { key: BOB, unlock: [scores] } });
  add('password-merged-an-empty-value-is-empty', ['7.6.8'], files, { op: 'merged', filter: { score: null }, limit: 3, reveal: false }, { open: { key: SALLY, unlock: [scores] } });
  add('token-merged', ['7.6.8'], SAME_TOKENS, merged(), { open: { key: BOB, unlock: [names] } });
  add('token-merged-not-revealed', ['7.6.8'], SAME_TOKENS, merged({ reveal: false }), { open: { key: BOB, unlock: [names] } });
  add('every-lock-opened-merged', ['7.6.8'], SAME_TOKENS, merged(), { open: { key: SALLY, unlock: [dates, scores, names] } });
  add('every-lock-opened-merged-some-revealed', ['7.6.8'], SAME_TOKENS, merged({ reveal: ['score', 'joined'] }), { open: { key: SALLY, unlock: [dates, scores, names] } });
  add('merged-select', ['7.6.8', '9.4'], files, { op: 'merged', select: ['id', 'name'], reverse: true, offset: 1, limit: 4 }, { open: { key: BOB } });
  add('merged-select-without-a-masked-column', ['7.6.8', '9.4'], files, { op: 'merged', select: ['id', 'country'], limit: 2 }, { open: { key: BOB } });
  add('merged-select-unlocked', ['7.6.8', '9.4'], files, merged({ select: ['id', 'score'] }), { open: { key: BOB, unlock: [scores] } });
  // The columns asked for come in the order asked; a name the view does not have is refused, a shown or an unmasked
  // column too: they are not columns of the view.
  add('merged-select-in-the-order-asked', ['7.6.8', '9.4'], files, merged({ select: ['score', 'name', 'id'] }), { open: { key: BOB } });
  add('merged-select-in-the-order-asked-unlocked', ['7.6.8', '9.4'], files, merged({ select: ['country', 'score', 'id'] }), { open: { key: BOB, unlock: [scores] } });
  add('merged-select-an-unknown-column', ['7.6.8', '9.4'], files, merged({ select: ['id', 'nope'] }), { open: { key: BOB } });
  add('merged-select-a-column-twice', ['7.6.8', '9.5'], files, merged({ select: ['id', 'name', 'id'] }), { open: { key: BOB } });
  add('merged-select-a-masked-column-twice', ['7.6.8', '9.5'], files, merged({ select: ['score', 'id', 'score'] }), { open: { key: BOB, unlock: [scores] } });
  add('merged-select-a-shown-column', ['7.6.8', '9.4'], files, merged({ select: ['id', 'name_shown'] }), { open: { key: BOB } });
  add('merged-select-an-unmasked-column', ['7.6.8', '9.4'], files, merged({ select: ['name_unmasked'] }), { open: { key: BOB } });
  add('merged-select-a-column-the-key-was-not-granted', ['7.6.8', '9.4'], files, merged({ select: ['id', 'score'] }), { open: { key: ERIN } });
  add('a-table-with-no-masked-column-in-the-order-asked', ['7.6.8', '9.4'], both('plain'), { op: 'merged', select: ['name', 'id'], limit: 2 });
  add('a-table-with-no-masked-column-and-an-unknown-column', ['7.6.8', '9.4'], both('plain'), { op: 'merged', select: ['id', 'nope'], limit: 2 });
  add('a-table-with-no-masked-column-and-a-column-twice', ['7.6.8', '9.5'], both('plain'), { op: 'merged', select: ['id', 'id'], limit: 2 });
  add('a-table-with-no-masked-column', ['7.6.8'], both('plain'), { op: 'merged', select: ['id', 'name'], offset: 3, limit: 2 });
});

group('shared', 'online', 'An online key (spec 7.7): Carol\'s key opens its slot only with the unlock token of that file, which the '
  + 'owner\'s key service gives out. The tokens are in spec/conformance/unlock-tokens.json, for the fixtures the JavaScript '
  + 'library and the Rust core wrote: a file has its own, so each case here reads one file. With its token the key reads every row, without '
  + 'balance and blob.', (add) => {
  for (const [writer, file] of [['js', 'js-access.jzm'], ['rust', 'rust-access.jzm']]) {
    const other = 'js-regrouped-access.jzm';
    const open = { key: CAROL, unlockToken: TOKEN(file) };
    add(`${writer}-rows`, ['7.6.6', '7.7'], [file], { op: 'rows' }, { open, rows: 'shared-erin' });
    add(`${writer}-describe`, ['7.6.5', '7.7'], [file], { op: 'describe' }, { open });
    add(`${writer}-count`, ['7.6.6', '7.7'], [file], { op: 'count', filter: { country: 'ZA' } }, { open });
    add(`${writer}-find`, ['7.6.6', '7.7', '9.2'], [file], ids({ score: { gte: 50 }, country: 'NA' }), { open });
    add(`${writer}-select-a-hidden-column`, ['7.6.6', '7.7'], [file], { op: 'rows', select: ['id', 'balance'], limit: 2 }, { open });
    add(`${writer}-access`, ['7.6.5', '7.7'], [file], { op: 'access' }, { open });
    add(`${writer}-the-token-of-another-file`, ['7.7'], [file], { op: 'open' }, { open: { key: CAROL, unlockToken: TOKEN(other) } });
    add(`${writer}-a-mistyped-token`, ['7.7'], [file], { op: 'open' }, { open: { key: CAROL, unlockToken: mistyped(tokens[file].carol) } });
    add(`${writer}-a-token-that-is-not-one`, ['7.7'], [file], { op: 'open' }, { open: { key: CAROL, unlockToken: 'jzu1-AAAA' } });
    add(`${writer}-after-it-expires`, ['7.7'], [file], { op: 'open' }, { open: { ...open, now: '2099-01-01T00:00:00.001Z' } });
  }
  for (const name of ['regrouped-access', 'appended-access', 'tables-access']) {
    for (const file of [`js-${name}.jzm`]) {
      const open = { key: CAROL, unlockToken: TOKEN(file) };
      add(`${file.replace('.jzm', '')}-ids`, ['7.6.6', '7.7'], [file], { op: 'rows', select: ['id'] }, { open, ...(name === 'tables-access' ? { table: 'people' } : {}) });
    }
  }
});

group('shared', 'clock', 'Keys that expire, read at a given time (spec 7.7): a case\'s `now` is the time the reader takes as the '
  + 'current time. Erin\'s key expires at 2099-01-01T00:00:00.000Z: it opens the file up to that moment and not after it, '
  + 'and not when the clock is more than five minutes behind the time the file was written. A key with no expiry, and the '
  + 'owner key, open the file at any time.', (add) => {
  const erin = (now) => ({ key: ERIN, now });
  add('erin-at-the-moment-it-expires', ['7.7'], SHARED, { op: 'count' }, { open: erin('2099-01-01T00:00:00.000Z') });
  add('erin-a-millisecond-later', ['7.7'], SHARED, { op: 'open' }, { open: erin('2099-01-01T00:00:00.001Z') });
  add('erin-long-after', ['7.7'], SHARED, { op: 'rows' }, { open: erin('2150-06-01T12:00:00.000Z') });
  add('erin-with-the-clock-set-back', ['7.7'], SHARED, { op: 'open' }, { open: erin('2000-01-01T00:00:00.000Z') });
  add('bob-long-after', ['7.7'], SHARED, { op: 'count' }, { open: { key: BOB, now: '2150-06-01T12:00:00.000Z' } });
  add('bob-with-the-clock-set-back', ['7.7'], SHARED, { op: 'count' }, { open: { key: BOB, now: '2000-01-01T00:00:00.000Z' } });
  add('owner-long-after', ['7.7'], SHARED, { op: 'count' }, { open: { key: KEY, now: '2150-06-01T12:00:00.000Z' } });
  add('owner-with-the-clock-set-back', ['7.7'], SHARED, { op: 'count' }, { open: { key: KEY, now: '2000-01-01T00:00:00.000Z' } });
});

// ---- level: files ----

// rust-files-key.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) with the same files and settings.
const KEY_FILES = [...both('files-key'), 'rust-files-key.jzm'];
const WITH_FILES = [...KEY_FILES, 'browser-files-key.jzm'];
// rust-files-access.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) with the same files and grants.
const SHARED_FILES = [...both('files-access'), 'rust-files-access.jzm'];
const BLOCK = 256 * 1024; // the reference writers' block size: docs/za.bin (600,000 bytes) is three blocks

group('files', 'embedded', 'Embedded files (spec 6.8) in a file with a key: the list, each file whole (its length and SHA-256 are '
  + 'worked out from the bytes read), and parts of a file, which a reader takes from the blocks that hold them. Two paths with '
  + 'the same bytes are stored once.', (add) => {
  const open = { key: KEY };
  add('list', ['6.8'], WITH_FILES, { op: 'files' }, { open });
  for (const [id, file] of [['a-small-file', 'index.html'], ['a-file-of-three-blocks', 'docs/za.bin'], ['the-same-bytes-by-another-path', 'docs/shared.bin'],
    ['a-file-in-a-named-group', 'img/logo.svg'], ['an-empty-file', 'empty.txt']]) {
    add(`read-${id}`, ['6.8'], WITH_FILES, { op: 'read-file', path: file }, { open });
  }
  add('range-at-the-start', ['6.8'], WITH_FILES, { op: 'read-file-range', path: 'docs/za.bin', start: 0, end: 16 }, { open });
  add('range-across-two-blocks', ['6.8'], WITH_FILES, { op: 'read-file-range', path: 'docs/za.bin', start: BLOCK - 8, end: BLOCK + 8 }, { open });
  add('range-to-the-end', ['6.8'], WITH_FILES, { op: 'read-file-range', path: 'docs/za.bin', start: 600_000 - 12 }, { open });
  add('range-past-the-end', ['6.8'], WITH_FILES, { op: 'read-file-range', path: 'docs/za.bin', start: 600_000 - 4, end: 700_000 }, { open });
  add('range-of-nothing', ['6.8'], WITH_FILES, { op: 'read-file-range', path: 'index.html', start: 5, end: 5 }, { open });
  add('range-of-a-small-file', ['6.8'], WITH_FILES, { op: 'read-file-range', path: 'index.html', start: 4, end: 10 }, { open });
  add('range-that-starts-past-the-end', ['6.8'], WITH_FILES, { op: 'read-file-range', path: 'index.html', start: 1000 }, { open });
  add('a-path-the-file-does-not-have', ['6.8'], WITH_FILES, { op: 'read-file', path: 'docs/none.bin' }, { open });
  add('a-file-without-embedded-files', ['6.8'], both('key'), { op: 'files' }, { open });
  add('rows-beside-the-files', ['6.8'], WITH_FILES, { op: 'rows' }, { open, rows: 'dataset' });
  add('verify', ['6.8'], WITH_FILES, { op: 'verify' }, { open });
  add('without-a-key', ['7.5'], WITH_FILES, { op: 'files' });
});

group('files', 'shared', 'Embedded files in an access-controlled file (spec 6.8, 7.6): a file with no group is for every key; a '
  + 'file in a group is for the keys granted that group, which is a partition (a key granted its rows) or a named file group. '
  + 'A file a key was not granted is, to that key, not there.', (add) => {
  for (const [who, key] of [['owner', KEY], ['bob', BOB], ['sally', SALLY], ['erin', ERIN]]) {
    const open = { key };
    add(`${who}-list`, ['6.8', '7.6.6'], SHARED_FILES, { op: 'files' }, { open });
    for (const [id, file] of [['for-every-key', 'index.html'], ['of-partition-za', 'docs/za.bin'], ['of-partitions-bw-and-na', 'docs/shared.bin'],
      ['of-the-group-template', 'img/logo.svg']]) {
      add(`${who}-reads-the-file-${id}`, ['6.8', '7.6.6'], SHARED_FILES, { op: 'read-file', path: file }, { open });
    }
    add(`${who}-range`, ['6.8', '7.6.6'], SHARED_FILES, { op: 'read-file-range', path: 'docs/za.bin', start: BLOCK - 8, end: BLOCK + 8 }, { open });
  }
  add('online-key-without-its-token', ['7.7'], SHARED_FILES, { op: 'files' }, { open: { key: CAROL } });
  // With her token Carol lists and reads the files her grant gives.
  for (const file of ['js-files-access.jzm', 'rust-files-access.jzm']) {
    const open = { key: CAROL, unlockToken: TOKEN(file) };
    add(`online-key-${file.replace('.jzm', '')}-list`, ['6.8', '7.7'], [file], { op: 'files' }, { open });
    add(`online-key-${file.replace('.jzm', '')}-read`, ['6.8', '7.7'], [file], { op: 'read-file', path: 'index.html' }, { open });
  }
});

group('files', 'locks', 'Stored files behind locks (spec 6.8.1) in an access-controlled file: a lock opened by a password '
  + '("contracts", which covers two files), by an unlock token from a key service ("payroll", a file of three blocks) and by '
  + 'both ("board"). A key lists the locks of the files it sees and reads a locked file only once its lock is opened; the '
  + 'owner key opens every lock. The tokens are those of the file the JavaScript library wrote, which the Rust core\'s file '
  + 'was written with too.', (add) => {
  // rust-locks-access.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) with the same files, locks and tokens.
  const files = [...both('locks-access'), 'rust-locks-access.jzm'];
  const JS = 'js-locks-access.jzm';
  const SAME_TOKENS = [JS, 'rust-locks-access.jzm'];
  const LOCK_TOKEN = (lock) => ({ $ref: `conformance/unlock-tokens.json#/${JS}/lock-${lock}` });
  const contracts = { lock: 'contracts', password: 'open-contracts' };
  const payroll = { lock: 'payroll', unlockToken: LOCK_TOKEN('payroll') };
  const board = { lock: 'board', password: 'board-password', unlockToken: LOCK_TOKEN('board') };
  const read = (file) => ({ op: 'read-file', path: file });
  // What each key is told: the locks of the files it sees, and each file's lock.
  for (const [who, key] of [['owner', KEY], ['bob', ACCESS_KEY], ['sally', SALLY]]) {
    add(`${who}-locks`, ['6.8.1'], files, { op: 'locks' }, { open: { key } });
    add(`${who}-files`, ['6.8.1'], files, { op: 'files' }, { open: { key } });
  }
  // The owner key opens every lock.
  for (const file of ['contracts/za.txt', 'contracts/terms.txt', 'pay/slips.bin', 'board/minutes.txt']) {
    add(`owner-reads-${file.replace(/[/.]/g, '-')}`, ['6.8.1', '7.6.5'], files, read(file), { open: { key: KEY } });
  }
  add('owner-reads-a-part', ['6.8.1'], files, { op: 'read-file-range', path: 'pay/slips.bin', start: BLOCK - 8, end: BLOCK + 8 }, { open: { key: KEY } });
  add('owner-unlocks-again', ['6.8.1'], files, read('contracts/terms.txt'), { open: { key: KEY, unlock: [contracts] } });
  // Locked until its lock is opened; a file with no lock is read as ever.
  add('locked', ['6.8.1'], files, read('contracts/za.txt'), { open: { key: ACCESS_KEY } });
  add('locked-part', ['6.8.1'], files, { op: 'read-file-range', path: 'contracts/terms.txt', start: 0, end: 5 }, { open: { key: ACCESS_KEY } });
  add('locked-online', ['6.8.1'], files, read('pay/slips.bin'), { open: { key: SALLY } });
  add('not-locked', ['6.8.1'], files, read('index.html'), { open: { key: ACCESS_KEY } });
  // A password.
  add('password', ['6.8.1'], files, read('contracts/za.txt'), { open: { key: ACCESS_KEY, unlock: [contracts] } });
  add('password-opens-every-file-of-the-lock', ['6.8.1'], files, read('contracts/terms.txt'), { open: { key: ACCESS_KEY, unlock: [contracts] } });
  add('password-part', ['6.8.1'], files, { op: 'read-file-range', path: 'contracts/terms.txt', start: 6, end: 9 }, { open: { key: SALLY, unlock: [contracts] } });
  add('password-locks-after', ['6.8.1'], files, { op: 'locks' }, { open: { key: SALLY, unlock: [contracts] } });
  add('password-twice', ['6.8.1'], files, read('contracts/terms.txt'), { open: { key: ACCESS_KEY, unlock: [contracts, contracts] } });
  add('password-leaves-other-locks', ['6.8.1'], files, read('board/minutes.txt'), { open: { key: ACCESS_KEY, unlock: [contracts] } });
  add('password-wrong', ['6.8.1'], files, read('contracts/za.txt'), { open: { key: ACCESS_KEY, unlock: [{ lock: 'contracts', password: 'open-contract' }] } });
  add('password-missing', ['6.8.1'], files, read('contracts/za.txt'), { open: { key: ACCESS_KEY, unlock: [{ lock: 'contracts' }] } });
  add('password-of-another-lock', ['6.8.1'], files, read('contracts/za.txt'), { open: { key: ACCESS_KEY, unlock: [{ lock: 'contracts', password: 'board-password' }] } });
  add('no-such-lock', ['6.8.1'], files, { op: 'locks' }, { open: { key: ACCESS_KEY, unlock: [{ lock: 'vault', password: 'open-contracts' }] } });
  add('a-lock-the-key-does-not-see', ['6.8.1', '7.6.6'], files, { op: 'locks' }, { open: { key: ACCESS_KEY, unlock: [{ lock: 'payroll', password: 'open-contracts' }] } });
  add('online-lock-without-a-token', ['6.8.1'], files, read('pay/slips.bin'), { open: { key: SALLY, unlock: [{ lock: 'payroll' }] } });
  add('online-lock-with-a-password', ['6.8.1'], files, read('pay/slips.bin'), { open: { key: SALLY, unlock: [{ lock: 'payroll', password: 'open-contracts' }] } });
  add('both-with-the-password-alone', ['6.8.1'], files, read('board/minutes.txt'), { open: { key: SALLY, unlock: [{ lock: 'board', password: 'board-password' }] } });
  add('token-that-is-not-one', ['6.8.1'], files, read('pay/slips.bin'), { open: { key: SALLY, unlock: [{ lock: 'payroll', unlockToken: 'jzf1-AAAA' }] } });
  add('token-of-an-online-key', ['6.8.1', '7.7'], files, read('pay/slips.bin'), { open: { key: SALLY, unlock: [{ lock: 'payroll', unlockToken: TOKEN('js-files-access.jzm') }] } });
  // An unlock token, and both: the tokens of the file the JavaScript library wrote.
  add('token', ['6.8.1'], SAME_TOKENS, read('pay/slips.bin'), { open: { key: SALLY, unlock: [payroll] } });
  add('token-part', ['6.8.1'], SAME_TOKENS, { op: 'read-file-range', path: 'pay/slips.bin', start: 2 * BLOCK - 3, end: 2 * BLOCK + 5 }, { open: { key: SALLY, unlock: [payroll] } });
  add('token-of-another-lock', ['6.8.1'], SAME_TOKENS, read('pay/slips.bin'), { open: { key: SALLY, unlock: [{ lock: 'payroll', unlockToken: LOCK_TOKEN('board') }] } });
  add('token-of-another-file', ['6.8.1'], ['dotnet-locks-access.jzm'], read('pay/slips.bin'), { open: { key: SALLY, unlock: [payroll] } });
  add('both', ['6.8.1'], SAME_TOKENS, read('board/minutes.txt'), { open: { key: ACCESS_KEY, unlock: [board] } });
  add('both-with-a-wrong-password', ['6.8.1'], SAME_TOKENS, read('board/minutes.txt'), { open: { key: ACCESS_KEY, unlock: [{ ...board, password: 'open-contracts' }] } });
  add('both-with-the-token-of-another-lock', ['6.8.1'], SAME_TOKENS, read('board/minutes.txt'), { open: { key: ACCESS_KEY, unlock: [{ ...board, unlockToken: LOCK_TOKEN('payroll') }] } });
  add('every-lock-opened', ['6.8.1'], SAME_TOKENS, { op: 'locks' }, { open: { key: SALLY, unlock: [contracts, payroll, board] } });
  // The rest of the file is read as ever, locks opened or not.
  add('rows-are-not-locked', ['6.8.1', '7.6.6'], files, { op: 'count' }, { open: { key: ACCESS_KEY } });
  add('describe', ['6.8.1', '12'], files, { op: 'describe' }, { open: { key: KEY } });
  add('verify', ['6.8.1', '7.6.5'], files, { op: 'verify' }, { open: { key: KEY } });
});

group('files', 'settings', 'What a file says to viewers (spec 6.8): its package settings, which are in the header and so are read '
  + 'with any key, and what viewers may do with each embedded file (its actions). A reader gives the actions it knows, of '
  + 'the right types; an action left out is allowed. Neither stops a key from reading a file it sees.', (add) => {
  const open = { key: KEY };
  // rust-document-key.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) with the same files and settings.
  const DOCUMENT = [...both('document-key'), 'rust-document-key.jzm'];
  add('package-of-a-document', ['6.8'], DOCUMENT, { op: 'package' }, { open });
  add('package-with-edit-settings', ['6.8', '7.9'], both('edit-key'), { op: 'package' }, { open });
  add('package-of-a-file-with-files', ['6.8'], KEY_FILES, { op: 'package' }, { open });
  add('package-with-the-owner-key', ['6.8', '7.6.5'], SHARED_FILES, { op: 'package' }, { open });
  add('package-with-an-access-key', ['6.8', '7.6.5'], SHARED_FILES, { op: 'package' }, { open: { key: BOB } });
  // A file whose grants limit what keys send back stores its edit settings as editByKey: a reader gives them as edit.
  const LIMITS = ['edit-limits/js-edit-limits.jzm', 'edit-limits/dotnet-edit-limits.jzm', 'edit-limits/rust-edit-limits.jzm'];
  add('package-with-limits-per-key', ['6.8', '7.9.1'], LIMITS, { op: 'package' }, { open: { key: BOB } });
  add('package-with-limits-per-key-for-the-owner', ['6.8', '7.9.1'], LIMITS, { op: 'package' }, { open });
  add('no-package-with-a-key', ['6.8'], both('key'), { op: 'package' }, { open });
  add('no-package-without-a-key', ['6.8'], PLAIN, { op: 'package' });
  add('no-package-in-a-shared-file', ['6.8'], SHARED, { op: 'package' }, { open: { key: SALLY } });
  add('actions-some-refused', ['6.8'], DOCUMENT, { op: 'actions', path: 'data.csv' }, { open });
  add('actions-with-page-settings', ['6.8'], DOCUMENT, { op: 'actions', path: 'index.html' }, { open });
  add('actions-none-given', ['6.8'], DOCUMENT, { op: 'actions', path: 'logo.svg' }, { open });
  add('actions-of-a-file-that-is-not-there', ['6.8'], DOCUMENT, { op: 'actions', path: 'nothing.txt' }, { open });
  add('actions-none-given-in-a-shared-file', ['6.8', '7.6.6'], SHARED_FILES, { op: 'actions', path: 'index.html' }, { open: { key: BOB } });
  add('actions-of-a-file-the-key-was-not-granted', ['6.8', '7.6.6'], SHARED_FILES, { op: 'actions', path: 'docs/shared.bin' }, { open: { key: BOB } });
  // Settings that are valid JSON and not an object: the file is damaged. Its rows read (plain/damaged).
  const NOT_AN_OBJECT = ['damaged/package-not-an-object.jzm'];
  add('package-that-is-not-an-object', ['6.8', '11'], NOT_AN_OBJECT, { op: 'package' });
  add('package-that-is-not-an-object-fails-the-check', ['6.8', '11'], NOT_AN_OBJECT, { op: 'verify' });
  add('files-are-read-whatever-the-actions-say', ['6.8'], DOCUMENT, { op: 'read-file', path: 'data.csv' }, { open });
});

group('files', 'shapes', 'Saved export shapes (spec 6.8): the named shapes a file keeps, in the order of their names as text. A '
  + 'reader lists the shapes its key can use: those of the file groups the key sees, less any that names a column '
  + 'the key cannot see (checked as spec 10.4 checks a shape). The fixtures have two tables; a shape may read the second, or link to it.', (add) => {
  // rust-shapes-key.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) with the same tables and shapes.
  const WITH_KEY = [...both('shapes-key'), 'rust-shapes-key.jzm'];
  // rust-shapes-access.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) with the same shapes and grants.
  const SHARED_SHAPES = [...both('shapes-access'), 'rust-shapes-access.jzm'];
  add('with-a-key', ['6.8', '10.4'], WITH_KEY, { op: 'shapes' }, { open: { key: KEY } });
  add('the-owner-sees-every-shape', ['6.8', '7.6.5'], SHARED_SHAPES, { op: 'shapes' }, { open: { key: KEY } });
  add('a-key-without-a-column-a-shape-uses', ['6.8', '10.4'], SHARED_SHAPES, { op: 'shapes' }, { open: { key: BOB } });
  add('a-key-without-the-file-group-of-a-shape', ['6.8', '7.6.6'], SHARED_SHAPES, { op: 'shapes' }, { open: { key: SALLY } });
  add('a-key-that-expires', ['6.8', '7.7'], SHARED_SHAPES, { op: 'shapes' }, { open: { key: ERIN } });
  add('no-shapes-in-a-file-with-files', ['6.8'], KEY_FILES, { op: 'shapes' }, { open: { key: KEY } });
  add('no-shapes-in-a-shared-file-with-files', ['6.8'], SHARED_FILES, { op: 'shapes' }, { open: { key: BOB } });
  add('no-shapes-in-a-file-without-files', ['6.8'], PLAIN, { op: 'shapes' });
  add('the-second-table-lists-the-same-shapes', ['6.8'], WITH_KEY, { op: 'shapes' }, { open: { key: KEY }, table: 'countries' });
});

// ---- files: running an export shape ----

group('files', 'shape-json', 'Export shapes run to JSON (spec 10.4): a template that turns rows into nested JSON. The result is the JSON '
  + 'text with no whitespace (or, with "pretty", indented by two spaces and ended by a line break), compared as text: '
  + 'see "The text of a shape" in the README. Links to other tables ($from) read the linked table with the same key.', (add) => {
  const DATA = [...both('plain'), 'browser-plain.jzm', 'rust-plain.jzm', ...both('paged-compact')];
  const run = (shape, more = {}) => ({ op: 'shape', shape, ...more });
  const key = { open: { key: KEY } };
  // Values: every type as a row's value, and what a set gives.
  add('rows-with-every-type', ['10.1', '10.4'], DATA, run({ $rows: { id: 'id', name: 'name', country: 'country', score: 'score', balance: 'balance', joined: 'joined', active: 'active', blob: 'blob', extra: 'extra' }, $limit: 12 }));
  add('a-list-of-values', ['10.4'], DATA, run({ $rows: 'name', $filter: { country: 'ZA' }, $limit: 5 }));
  add('the-last-rows-with-text-beyond-ascii', ['10.1', '10.4'], DATA, run({ $rows: { id: 'id', name: 'name', country: 'country' }, $filter: { id: { gte: 497 } } }));
  add('the-shape-as-a-list', ['10.4'], DATA, run({ $rows: 'id', $limit: 3 }));
  add('an-empty-shape', ['10.4'], DATA, run({}));
  add('first-values-of-the-set', ['10.4'], DATA, run({ id: 'id', name: 'name', joined: 'joined', nested: { country: 'country', extra: 'extra' } }));
  add('first-values-with-an-export-filter', ['10.4'], DATA, run({ id: 'id', name: 'name', blob: 'blob' }, { filter: { country: 'ZW' } }));
  add('literals-and-metadata', ['10.4'], DATA, run({ title: { $meta: 'title' }, version: { $meta: 'version' }, missing: { $meta: 'nothing' }, n: 3, half: 2.5, yes: true, no: false, none: null, text: { $value: 'as given, not a column' }, list: { $value: [1, 'two', null, { $three: [true] }] }, empty: {} }));
  add('totals', ['10.4'], DATA, run({ rows: { $count: true }, ids: { $sum: 'id' }, scores: { $sum: 'score' }, balances: { $sum: 'balance' },
    first: { id: { $min: 'id' }, name: { $min: 'name' }, score: { $min: 'score' }, balance: { $min: 'balance' }, joined: { $min: 'joined' }, active: { $min: 'active' }, country: { $min: 'country' } },
    last: { id: { $max: 'id' }, name: { $max: 'name' }, score: { $max: 'score' }, balance: { $max: 'balance' }, joined: { $max: 'joined' }, active: { $max: 'active' }, country: { $max: 'country' } } }));
  add('totals-with-an-export-filter', ['10.4', '9'], DATA, run({ rows: { $count: true }, balances: { $sum: 'balance' }, first: 'name' }, { filter: { country: { in: ['ZA', 'BW'] }, active: true } }));
  add('a-set-with-no-rows', ['10.4'], DATA, run({ first: 'name', rows: { $count: true }, ids: { $sum: 'id' }, scores: { $sum: 'score' }, balances: { $sum: 'balance' }, low: { $min: 'id' }, high: { $max: 'joined' }, list: { $rows: 'id' }, groups: { $groupBy: 'country', $rows: 'country' } }, { filter: { country: 'nowhere' } }));
  add('a-sum-of-nulls-is-null', ['10.4'], DATA, run({ rows: { $count: true }, balances: { $sum: 'balance' }, scores: { $sum: 'score' }, low: { $min: 'score' } }, { filter: { id: 0 } }));
  // Lists: filters, sorts, limits.
  add('a-list-filter-with-an-export-filter', ['10.4', '9'], DATA, run({ active: { $rows: 'id', $filter: { active: true }, $limit: 4 }, others: { $rows: 'id', $filter: { active: false }, $limit: 4 }, all: { $count: true } }, { filter: { country: 'NA' } }));
  add('sorted-by-text-descending', ['10.4', '5.2'], DATA, run({ $rows: { id: 'id', name: 'name' }, $sort: ['-name'], $limit: 6 }));
  add('sorted-with-nulls-first', ['10.4', '5.3'], DATA, run({ $rows: { id: 'id', country: 'country' }, $sort: ['country', '-id'], $limit: 6 }));
  add('sorted-by-a-decimal', ['10.4', '5.2'], DATA, run({ $rows: { id: 'id', balance: 'balance' }, $sort: ['-balance'], $limit: 5, $filter: { id: { lt: 120 } } }));
  add('sorted-by-a-datetime-and-a-bool', ['10.4', '5.2'], DATA, run({ $rows: { id: 'id', active: 'active', joined: 'joined' }, $sort: ['-active', '-joined'], $limit: 5 }));
  add('sorted-by-a-float', ['10.4', '5.2'], DATA, run({ $rows: { id: 'id', score: 'score' }, $sort: ['score', 'id'], $limit: 5 }));
  add('equal-items-keep-their-order', ['10.4'], DATA, run({ $rows: { id: 'id', active: 'active' }, $sort: ['active'], $filter: { id: { lt: 12 } } }));
  add('a-limit-of-none', ['10.4'], DATA, run({ $rows: 'id', $limit: 0 }));
  add('a-limit-written-with-a-fraction', ['10.4'], DATA, run({ $rows: 'id', $limit: 3.0, $xmlItem: null, $filter: null }));
  add('the-item-name-is-for-xml-only', ['10.4'], DATA, run({ people: { $rows: 'id', $limit: 2, $xmlItem: 'person' } }));
  // Groups.
  add('groups', ['10.4'], DATA, run({ $groupBy: 'country', $rows: { country: 'country', people: { $count: true }, total: { $sum: 'balance' }, first: 'name', since: { $min: 'joined' }, best: { $max: 'score' } } }));
  add('groups-by-two-columns', ['10.4'], DATA, run({ $groupBy: ['country', 'active'], $rows: { country: 'country', active: 'active', people: { $count: true }, ids: { $sum: 'id' } } }));
  add('groups-sorted-and-limited', ['10.4'], DATA, run({ byCountry: { $groupBy: 'country', $sort: ['-country'], $limit: 3, $rows: { country: 'country', people: { $count: true } } } }));
  add('groups-sorted-by-a-first-value', ['10.4'], DATA, run({ $groupBy: 'country', $sort: ['-joined'], $rows: { country: 'country', joined: 'joined' }, $filter: { id: { gte: 250 } } }));
  add('groups-by-a-bool-a-float-and-a-datetime', ['10.4', '5.2'], DATA, run({ active: { $groupBy: 'active', $rows: { active: 'active', n: { $count: true } } }, score: { $groupBy: 'score', $rows: 'score', $limit: 4 }, joined: { $groupBy: 'joined', $rows: { joined: 'joined', n: { $count: true } }, $limit: 3 } }));
  add('groups-of-a-filtered-list', ['10.4', '9'], DATA, run({ $groupBy: 'country', $filter: { active: true, id: { lt: 100 } }, $rows: { country: 'country', ids: { $sum: 'id' } } }, { filter: { country: { in: ['ZA', 'NA', 'ZW'] } } }));
  add('groups-with-their-rows', ['10.4'], DATA, run({ $groupBy: 'country', $sort: ['country'], $rows: { country: 'country', people: { $count: true }, first: { $rows: { id: 'id', name: 'name' }, $limit: 2 }, active: { $rows: 'id', $filter: { active: true }, $limit: 3 }, newest: { $rows: 'joined', $sort: ['-joined'], $limit: 1 } } }));
  add('groups-inside-groups', ['10.4'], DATA, run({ $groupBy: 'country', $rows: { country: 'country', byActive: { $groupBy: 'active', $sort: ['active'], $rows: { active: 'active', people: { $count: true }, total: { $sum: 'balance' }, ids: { $rows: 'id', $limit: 2 } } } }, $filter: { id: { lt: 60 } } }));
  add('pretty', ['10.4'], DATA, run({ title: { $meta: 'title' }, people: { $count: true }, none: { $rows: 'id', $limit: 0 }, empty: {}, byCountry: { $groupBy: 'country', $limit: 2, $rows: { country: 'country', ids: { $rows: 'id', $limit: 2 }, extra: 'extra' } } }, { pretty: true }));
  // Decimals written at several scales: equal values are one group, shown as its first row wrote the value.
  add('groups-of-decimals-are-by-value', ['10.4', '5.2'], both('decimals'), run({ $groupBy: 'price', $rows: { price: 'price', n: { $count: true }, ids: { $rows: 'id' } } }));
  add('groups-by-a-string-and-a-decimal', ['10.4', '5.2'], both('decimals'), run({ $groupBy: ['item', 'price'], $rows: { item: 'item', price: 'price', n: { $count: true }, sum: { $sum: 'paid' } } }));
  add('groups-of-decimals-sorted', ['10.4', '5.2'], both('decimals'), run({ $groupBy: 'price', $sort: ['-price'], $rows: { price: 'price', n: { $count: true }, low: { $min: 'paid' } } }));
  add('groups-of-decimals-limited-and-filtered', ['10.4', '5.2'], both('decimals'), run({ $groupBy: 'price', $limit: 2, $filter: { item: { ne: 'tea' } }, $rows: { price: 'price', items: { $rows: 'item' } } }));
  add('decimals-as-written-and-their-totals', ['10.4', '5.2'], both('decimals'), run({ rows: { $rows: { id: 'id', price: 'price', paid: 'paid' } }, sum: { $sum: 'price' }, low: { $min: 'price' }, high: { $max: 'price' }, paid: { $sum: 'paid' }, n: { $count: true } }));
  add('decimals-sorted-by-value', ['10.4', '5.2'], both('decimals'), run({ $rows: { id: 'id', price: 'price' }, $sort: ['-price', 'id'] }));
  // Other files: a key, nested columns, a second table, rows deleted by appending.
  add('with-a-key', ['10.4', '7.3'], WITH_KEY, run({ people: { $count: true }, total: { $sum: 'balance' }, some: { $rows: { id: 'id', blob: 'blob' }, $limit: 3, $filter: { id: { gt: 0 } } } }), key);
  add('nested-columns', ['10.1', '5.4'], both('nested'), run({ $rows: Object.fromEntries(read('../conformance/rows/nested.json').length ? Object.keys(read('../conformance/rows/nested.json')[0]).map((name) => [name, name]) : []), $limit: 4 }));
  add('the-second-table', ['10.4', '6.2'], both('tables'), run({ $rows: { country: 'country' }, $sort: ['-country'], $limit: 3 }), { table: 'countries' });
  add('after-appends-and-deletes', ['10.4'], both('appended'), run({ rows: { $count: true }, low: { $min: 'id' }, first: { $rows: 'id', $limit: 3 } }));
  // Access keys: the rows and columns of the grant.
  add('an-access-key-sees-its-rows', ['10.4', '7.6.6'], SHARED, run({ rows: { $count: true }, byCountry: { $groupBy: 'country', $rows: { country: 'country', people: { $count: true } } } }), { open: { key: BOB } });
  add('an-access-key-with-every-column', ['10.4', '7.6.6'], SHARED, run({ $groupBy: 'country', $sort: ['country'], $rows: { country: 'country', total: { $sum: 'balance' } } }), { open: { key: SALLY } });
  add('a-column-the-key-cannot-see', ['10.4', '7.6.6'], SHARED, run({ $rows: { id: 'id', balance: 'balance' } }), { open: { key: BOB } });
  // Mistakes: found before any row is read.
  add('an-unknown-column', ['10.4'], DATA, run({ people: { $rows: { id: 'id', town: 'town' } } }));
  add('a-shape-that-is-not-an-object', ['10.4'], DATA, run([{ $rows: 'id' }]));
  add('an-export-filter-that-does-not-fit', ['10.4', '9'], DATA, run({ $rows: 'id' }, { filter: { town: 'x' } }));
  // Saved shapes, by name (spec 6.8).
  const SAVED = [...both('shapes-key'), 'rust-shapes-key.jzm'];
  const SHARED_SAVED = [...both('shapes-access'), 'rust-shapes-access.jzm'];
  add('a-saved-shape', ['6.8', '10.4'], SAVED, run('People by country'), key);
  add('a-saved-shape-with-a-limit', ['6.8', '10.4'], SAVED, run('Balances'), key);
  add('a-saved-shape-of-another-table', ['6.8', '10.4'], SAVED, run('Countries'), key);
  add('a-saved-shape-with-an-export-filter', ['6.8', '10.4'], SAVED, run('People by country', { filter: { country: { in: ['ZA', 'BW'] } } }), key);
  add('a-saved-shape-with-an-access-key', ['6.8', '7.6.6'], SHARED_SAVED, run('People by country'), { open: { key: BOB } });
  add('a-saved-shape-the-key-cannot-use', ['6.8', '7.6.6'], SHARED_SAVED, run('Balances'), { open: { key: BOB } });
  add('no-saved-shape-of-that-name', ['6.8'], SAVED, run('Nothing'), key);
  // Links to other tables (spec 10.4, "Links"): people and countries, paired on the country's code.
  const TABLES = both('tables');
  const countries = { table: 'countries' };
  const country = (more) => ({ $from: 'countries', $on: { country: 'country' }, ...more });
  const people = (more) => ({ $from: 'people', $on: { country: 'country' }, ...more });
  add('a-link-for-each-row', ['10.4'], TABLES, run({ $rows: { id: 'id', country: 'country', about: country({ $one: { people: 'people', firstId: 'firstId' } }) }, $limit: 8 }));
  add('a-link-to-a-value', ['10.4'], TABLES, run({ $rows: { id: 'id', people: country({ $one: 'people' }) }, $filter: { id: { gte: 494 } } }));
  add('a-null-links-no-row', ['10.4'], TABLES, run({ $rows: { id: 'id', one: country({ $one: { people: 'people' } }), list: country({ $rows: 'people' }) }, $filter: { country: null }, $limit: 2 }));
  add('linked-rows-as-a-list', ['10.4'], TABLES, run({ $rows: { country: 'country', first: people({ $rows: { id: 'id', name: 'name' }, $limit: 3 }) } }), countries);
  add('linked-rows-sorted-and-limited', ['10.4'], TABLES, run({ $rows: { country: 'country', last: people({ $rows: 'id', $sort: ['-id'], $limit: 2 }), best: people({ $rows: { id: 'id', score: 'score' }, $sort: ['-score', 'id'], $limit: 2 }) } }), countries);
  add('linked-rows-that-are-equal-keep-their-order', ['10.4'], TABLES, run({ $rows: { country: 'country', some: people({ $rows: { id: 'id', active: 'active' }, $sort: ['active'], $limit: 4 }), others: people({ $rows: 'id', $sort: ['-active'], $limit: 3 }), none: people({ $rows: 'id', $sort: ['id'], $limit: 0 }) } }), countries);
  add('linked-rows-with-a-filter', ['10.4', '9'], TABLES, run({ $rows: { country: 'country', active: people({ $rows: 'id', $filter: { active: true, id: { lt: 40 } } }), none: people({ $rows: 'id', $filter: { id: { lt: 0 } } }), nothing: people({ $one: 'id', $filter: { id: { lt: 0 } } }) } }), countries);
  add('linked-rows-in-groups', ['10.4'], TABLES, run({ $rows: { country: 'country', byActive: people({ $groupBy: 'active', $sort: ['active'], $rows: { active: 'active', people: { $count: true }, total: { $sum: 'balance' } } }) } }), countries);
  add('linked-rows-as-one-set', ['10.4'], TABLES, run({ $rows: { country: 'country', said: 'people', found: people({ $one: { people: { $count: true }, total: { $sum: 'balance' }, first: 'name', since: { $min: 'joined' }, best: { $max: 'score' }, some: { $rows: 'id', $filter: { active: false }, $limit: 2 } } }) } }), countries);
  add('the-first-values-and-totals-of-linked-rows', ['10.4'], TABLES, run({ $rows: { country: 'country', found: people({ $one: { first: 'name', id: 'id', people: { $count: true }, last: { $max: 'id' } } }) } }), countries);
  add('nulls-on-both-sides-link-no-row', ['10.4'], TABLES, run({ $rows: { id: 'id', same: { $from: 'people', $on: { country: 'country' }, $one: { $count: true } }, list: { $from: 'people', $on: { country: 'country' }, $rows: 'id', $limit: 2 } }, $filter: { id: { in: [0, 1] } } }));
  add('a-link-on-an-int', ['10.4'], TABLES, run({ $rows: { country: 'country', first: { $from: 'people', $on: { id: 'firstId' }, $one: { id: 'id', name: 'name', joined: 'joined' } } } }), countries);
  add('a-link-on-two-columns', ['10.4'], TABLES, run({ $rows: { id: 'id', first: { $from: 'countries', $on: { country: 'country', firstId: 'id' }, $one: 'people' } }, $limit: 8 }));
  add('a-link-in-a-set-uses-its-first-values', ['10.4'], TABLES, run({ first: 'country', about: country({ $one: { people: 'people' } }), list: country({ $rows: 'firstId' }) }, { filter: { country: 'ZA' } }));
  add('a-link-in-a-set-with-no-rows', ['10.4'], TABLES, run({ about: country({ $one: { people: 'people' } }), list: country({ $rows: 'firstId' }) }, { filter: { id: { lt: 0 } } }));
  add('a-link-at-the-top', ['10.4'], TABLES, run(country({ $rows: { country: 'country', people: 'people' } }), { filter: { id: 7 } }));
  add('a-link-in-each-group', ['10.4'], TABLES, run({ $groupBy: 'country', $rows: { country: 'country', found: { $count: true }, about: country({ $one: { said: 'people' } }) } }));
  add('a-link-inside-a-link', ['10.4'], TABLES, run({ $rows: { country: 'country', people: people({ $rows: { id: 'id', home: country({ $one: 'firstId' }) }, $limit: 2 }) }, $limit: 3 }), countries);
  add('a-link-to-the-same-table', ['10.4'], TABLES, run({ $rows: { id: 'id', neighbours: { $from: 'people', $on: { country: 'country' }, $one: { people: { $count: true }, lowest: { $min: 'id' } } } }, $filter: { id: { in: [1, 2, 3] } } }));
  add('a-link-on-a-decimal-and-a-datetime', ['10.4', '5.2'], TABLES, run({ $rows: { id: 'id', same: { $from: 'people', $on: { balance: 'balance', joined: 'joined' }, $rows: 'id' } }, $filter: { id: { in: [1, 250] } } }));
  add('a-link-with-a-key', ['10.4', '7.3'], SAVED, run({ $rows: { country: 'country', people: people({ $one: { $count: true } }) } }), { ...key, ...countries });
  add('a-saved-shape-with-a-link', ['6.8', '10.4'], SAVED, run('People with country'), key);
  add('a-link-with-an-access-key', ['10.4', '7.6.6'], SHARED_SAVED, run({ $rows: { country: 'country', said: 'people', seen: people({ $one: { $count: true } }), ids: people({ $rows: 'id', $limit: 2 }) } }), { open: { key: BOB }, ...countries });
  add('a-saved-shape-with-a-link-and-an-access-key', ['6.8', '7.6.6'], SHARED_SAVED, run('People with country'), { open: { key: SALLY } });
  add('a-link-to-a-table-that-is-not-there', ['10.4'], TABLES, run({ $rows: { id: 'id', town: { $from: 'towns', $on: { country: 'country' }, $one: 'people' } } }));
  add('a-link-on-columns-of-two-types', ['10.4'], TABLES, run({ $rows: { id: 'id', about: { $from: 'countries', $on: { people: 'country' }, $one: 'people' } } }));
  add('a-link-with-a-column-the-key-cannot-see', ['10.4', '7.6.6'], SHARED_SAVED, run({ $rows: { country: 'country', total: people({ $one: { $sum: 'balance' } }) } }), { open: { key: BOB }, ...countries });
});

// ---- files: an export shape as XML ----

group('files', 'shape-xml', 'Export shapes run to XML (spec 10.3, 10.4): the same shapes with "format": "xml", and the name of the root element '
  + 'in "root" ("export" without it). The result is the text as written: the XML declaration, then one element to a line, indented by two '
  + 'spaces for each element that is open. Null values are left out.', (add) => {
  const DATA = [...both('plain'), 'browser-plain.jzm', 'rust-plain.jzm', ...both('paged-compact')];
  const TABLES = both('tables');
  const SAVED = [...both('shapes-key'), 'rust-shapes-key.jzm'];
  const xml = (shape, more = {}) => ({ op: 'shape', format: 'xml', shape, ...more });
  const key = { open: { key: KEY } };
  const countries = { table: 'countries' };
  add('rows-with-every-type', ['10.3', '10.4'], DATA, xml({ $rows: { id: 'id', name: 'name', country: 'country', score: 'score', balance: 'balance', joined: 'joined', active: 'active', blob: 'blob', extra: 'extra' }, $limit: 4 }));
  add('text-beyond-ascii', ['10.3'], DATA, xml({ $rows: { id: 'id', name: 'name', country: 'country' }, $filter: { id: { gte: 497 } } }));
  add('a-root-element-by-name', ['10.4'], DATA, xml({ $rows: 'id', $limit: 2 }, { root: 'people' }));
  add('a-root-name-that-starts-with-xml', ['10.3', '10.4'], DATA, xml({ rows: { $count: true } }, { root: 'xmlExport' }));
  add('items-by-name', ['10.4'], DATA, xml({ people: { $rows: { id: 'id', name: 'name' }, $xmlItem: 'person', $limit: 2 }, ids: { $rows: 'id', $limit: 3 }, named: { $rows: 'id', $limit: 2, $xmlItem: 'id' } }));
  add('names-that-are-not-xml-names', ['10.3', '10.4'], DATA, xml({ $rows: { 'first name': 'name', xmlId: 'id', XMLid: 'id', '1st': 'id', 'a&b<c>"d\'e': 'country', 'dotted.name-1_x': 'id', '': 'id', 'é': 'id' }, $limit: 1, $filter: { id: 1 } }));
  // A carriage return is written as a character reference, and in the name of a field a tab and a line feed too: as
  // they stand, XML reads the first as a line feed and the others as spaces, so the text would not come back.
  add('line-ends-and-tabs', ['10.3'], DATA, xml({ text: { $value: 'one\r\ntwo\rthree\nfour\tfive' }, 'a\tb\nc\rd\r\ne': { $value: 'x' }, only: { $value: '\r' } }));
  add('an-empty-shape', ['10.4'], DATA, xml({}));
  add('empty-objects-and-lists', ['10.4'], DATA, xml({ none: { $rows: 'id', $limit: 0 }, empty: {}, deep: { empty: {}, none: { $rows: { id: 'id' }, $filter: { id: { lt: 0 } } } } }));
  add('literals-and-metadata', ['10.4'], DATA, xml({ title: { $meta: 'title' }, version: { $meta: 'version' }, missing: { $meta: 'nothing' }, n: 3, half: 2.5, yes: true, no: false, none: null,
    text: { $value: 'as given, with <tags> & "quotes"' }, list: { $value: [1, 'two', null, { three: 3 }] }, object: { $value: { a: 1, b: ['x'] } }, nothing: { $value: null }, blank: { $value: '' } }));
  add('nulls-are-left-out', ['10.3', '10.4'], DATA, xml({ $rows: { id: 'id', name: 'name', country: 'country', score: 'score', active: 'active', extra: 'extra' }, $filter: { id: { in: [0, 97] } } }));
  add('totals', ['10.4'], DATA, xml({ rows: { $count: true }, ids: { $sum: 'id' }, scores: { $sum: 'score' }, balances: { $sum: 'balance' },
    first: { id: { $min: 'id' }, name: { $min: 'name' }, score: { $min: 'score' }, balance: { $min: 'balance' }, joined: { $min: 'joined' }, active: { $min: 'active' } },
    last: { id: { $max: 'id' }, name: { $max: 'name' }, joined: { $max: 'joined' }, active: { $max: 'active' } } }));
  add('a-set-with-no-rows', ['10.4'], DATA, xml({ first: 'name', rows: { $count: true }, ids: { $sum: 'id' }, scores: { $sum: 'score' }, balances: { $sum: 'balance' }, low: { $min: 'id' }, list: { $rows: 'id' } }, { filter: { id: { lt: 0 } } }));
  add('groups-with-their-rows', ['10.4'], DATA, xml({ $groupBy: 'country', $sort: ['country'], $xmlItem: 'country', $limit: 3,
    $rows: { code: 'country', people: { $count: true }, total: { $sum: 'balance' }, first: { $rows: { id: 'id', name: 'name' }, $limit: 2, $xmlItem: 'person' },
      byActive: { $groupBy: 'active', $sort: ['active'], $rows: { active: 'active', people: { $count: true } } } } }));
  add('with-an-export-filter', ['10.4', '9'], DATA, xml({ rows: { $count: true }, some: { $rows: 'id', $limit: 3 } }, { filter: { country: 'ZW', active: true } }));
  // A list or an object is its JSON text. The columns here hold no text beyond ASCII: how such text is written inside the JSON is not compared.
  add('nested-columns', ['10.3', '5.4'], both('nested'), xml({ $rows: { id: 'id', grid: 'grid' }, $limit: 4 }));
  add('with-a-key', ['10.4', '7.3'], WITH_KEY, xml({ people: { $count: true }, some: { $rows: { id: 'id', blob: 'blob' }, $limit: 2, $filter: { id: { gt: 0 } } } }), key);
  // Links: a link that finds no row is left out, as a null is.
  add('a-link-for-each-row', ['10.4'], TABLES, xml({ $rows: { id: 'id', about: { $from: 'countries', $on: { country: 'country' }, $one: { people: 'people', firstId: 'firstId' } }, said: { $from: 'countries', $on: { country: 'country' }, $one: 'people' } }, $limit: 3 }));
  add('linked-rows-as-a-list', ['10.4'], TABLES, xml({ $rows: { country: 'country', people: { $from: 'people', $on: { country: 'country' }, $rows: { id: 'id', name: 'name' }, $sort: ['-id'], $limit: 2, $xmlItem: 'person' },
    totals: { $from: 'people', $on: { country: 'country' }, $one: { people: { $count: true }, total: { $sum: 'balance' } } } }, $limit: 2, $xmlItem: 'country' }), countries);
  add('a-linked-list-at-the-top', ['10.4'], TABLES, xml({ $from: 'countries', $on: { country: 'country' }, $rows: { country: 'country', people: 'people' } }, { filter: { id: 7 }, root: 'countries' }));
  add('a-saved-shape', ['6.8', '10.4'], SAVED, xml('People by country'), key);
  add('a-saved-shape-with-a-link', ['6.8', '10.4'], SAVED, xml('People with country', { root: 'people' }), key);
  add('an-access-key-sees-its-rows', ['10.4', '7.6.6'], [...both('shapes-access'), 'rust-shapes-access.jzm'], xml({ rows: { $count: true }, byCountry: { $groupBy: 'country', $rows: { country: 'country', people: { $count: true } } } }), { open: { key: BOB } });
  // What cannot be written.
  add('a-root-name-that-is-not-a-name', ['10.4'], DATA, xml({ $rows: 'id', $limit: 1 }, { root: 'two words' }));
  add('a-root-name-that-starts-with-a-digit', ['10.4'], DATA, xml({ $rows: 'id', $limit: 1 }, { root: '1st' }));
  add('a-value-xml-cannot-hold', ['10.3', '10.4'], DATA, xml({ rows: { $count: true }, bell: { $value: 'a\u0007b' } }));
  add('a-name-xml-cannot-hold', ['10.3', '10.4'], DATA, xml({ rows: { $count: true }, 'a\u0001b': 'id' }));
  add('an-unknown-column', ['10.4'], DATA, xml({ people: { $rows: { id: 'id', town: 'town' } } }));
  add('no-saved-shape-of-that-name', ['6.8'], SAVED, xml('Nothing'), key);
});

// ---- level: signed (publisher signatures, spec 6.9) ----

// The vectors of spec/fixtures/publisher, and what a reader must conclude from each: expected.json, which was written
// with the vectors by a verifier of its own (dotnet/scripts/publisher-verify.cs). A case's result must be that one.
const PUBLISHER = 'fixtures/publisher';
const vectors = read('publisher/expected.json');
const SECRET = (name) => ({ $ref: `${PUBLISHER}/expected.json#/secrets/${name}` });
const atTime = (text) => new Date(text).toISOString(); // the suite writes a time with its milliseconds
const online = vectors.statusAnswers[0]; // an answer of the status service about signed-plain.jzm, for a nonce of its own
/** What the reader of expected.json holds: its root, its time and its revocation list. Members given replace them. */
const verifyPublisher = (held = {}) => {
  const action = {
    op: 'verify-publisher', roots: vectors.trustedRoots.map((root) => `${PUBLISHER}/${root}`), arc: vectors.oids.arc, at: atTime(vectors.verifyAt),
    revocationList: `${PUBLISHER}/${vectors.revocationList}`, ...held,
  };
  return Object.fromEntries(Object.entries(action).filter(([, value]) => value !== undefined));
};
const signedFile = (name) => [`publisher/${name}.jzm`];
/** A vector's result in expected.json, in the suite's form: with no key that reads an encrypted file, without its facts. */
function vectorResult(file, withKey) {
  const { result } = vectors.fixtures.find((f) => f.file === file);
  const out = { ...result };
  if (out.factsNeedKey && !withKey) out.facts = null;
  for (const name of ['signedAt', 'timestamp']) if (out[name]) out[name] = atTime(out[name]);
  if (out.statusAnswer?.from) out.statusAnswer = { ...out.statusAnswer, from: atTime(out.statusAnswer.from) };
  return out;
}

group('signed', 'vectors', 'Every publisher signature vector (spec/fixtures/publisher, spec 6.9.8), verified as its expected.json says: '
  + 'trusting the test root alone, at the time given, holding the revocation list. First with no key, then with each key or '
  + 'password of the file, which reads the facts of an encrypted file and changes nothing else.', (add) => {
  for (const fixture of vectors.fixtures) {
    const name = fixture.file.replace(/\.jzm$/, '');
    const sections = ['6.9.8', ...(fixture.result.status === 'none' || fixture.result.reason === 'coverage' || fixture.result.reason === 'block' ? ['6.9.1'] : [])];
    add(name, sections, [`publisher/${fixture.file}`], verifyPublisher(), { vector: vectorResult(fixture.file, false) });
    for (const [kind, secret] of Object.entries(fixture.keys)) {
      assert.equal(secret, vectors.secrets[kind], `${fixture.file}: ${kind}`);
      const open = kind === 'password' ? { password: SECRET(kind) } : { key: SECRET(kind) };
      const label = { password: 'password', key: 'key', ownerKey: 'owner-key', accessKey: 'access-key' }[kind];
      add(`${name}-with-its-${label}`, [...sections, '6.9.3'], [`publisher/${fixture.file}`], verifyPublisher(), { open, vector: vectorResult(fixture.file, true) });
    }
  }
});

group('signed', 'keys', 'A key or a password only reads the facts (spec 6.9.3, 6.9.8 step 6). One that does not open the file leaves the '
  + 'facts unread and is no error: the result is as with no key. Only a key that is not a key at all is an error (key).', (add) => {
  const withKey = (id, file, open) => add(id, ['6.9.3', '6.9.8'], signedFile(file), verifyPublisher(), { open });
  withKey('a-key-for-a-file-that-is-not-encrypted', 'signed-plain', { key: SECRET('key') });
  withKey('a-password-for-a-file-that-is-not-encrypted', 'signed-plain', { password: SECRET('password') });
  withKey('a-wrong-password', 'signed-password', { password: 'not the password' });
  withKey('a-key-for-a-file-with-a-password', 'signed-password', { key: SECRET('key') });
  withKey('another-key', 'signed-cosigned', { key: SECRET('ownerKey') });
  withKey('a-password-for-a-file-with-a-key', 'signed-cosigned', { password: SECRET('password') });
  withKey('an-access-key-for-a-file-with-a-key', 'signed-cosigned', { key: SECRET('accessKey') });
  withKey('a-key-the-shared-file-has-no-slot-for', 'signed-shared', { key: SECRET('key') });
  withKey('an-access-key-of-another-file', 'signed-shared', { key: ACCESS_KEY });
  withKey('a-password-for-a-shared-file', 'signed-shared', { password: SECRET('password') });
  withKey('a-mistyped-key', 'signed-cosigned', { key: 'jzk1-mistyped' });
});

group('signed', 'status', 'What a reader holds about revocation and status (spec 6.9.5): a revocation list, an online status answer for '
  + 'its own nonce, or neither. A statement that does not verify, that is about another file, that answers another nonce or that is '
  + 'another kind of statement is not used, as if it were not held. checkedAt is the time of the newest statement used. '
  + 'A time that is not a whole second (signed_at, a timestamp, the time or from of a statement) keeps its milliseconds in the result.', (add) => {
  const status = (id, file, held) => add(id, ['6.9.5', '6.9.8'], signedFile(file), verifyPublisher(held));
  const answer = { file: `${PUBLISHER}/${online.file}`, nonce: online.nonce };
  const list = `${PUBLISHER}/${vectors.revocationList}`;
  const stored = (name) => `${PUBLISHER}/status/${name}.status.jws`;
  assert.equal(online.for, 'signed-plain.jzm');
  status('an-online-answer', 'signed-plain', { statusAnswer: answer });
  status('an-online-answer-and-no-list', 'signed-plain', { statusAnswer: answer, revocationList: undefined });
  status('an-online-answer-for-another-nonce', 'signed-plain', { statusAnswer: { ...answer, nonce: 'AAAAAAAAAAAAAAAAAAAAAA' } });
  status('an-online-answer-about-another-file', 'signed-paper', { statusAnswer: answer });
  status('the-stored-status-given-as-an-online-answer', 'signed-plain', { statusAnswer: { ...answer, file: stored('signed-plain') } });
  status('another-files-stored-status-given-as-an-online-answer', 'signed-plain', { statusAnswer: { ...answer, file: stored('withdrawn') } });
  status('a-revocation-list-given-as-an-online-answer', 'signed-plain', { statusAnswer: { ...answer, file: list } });
  status('a-confirmation-receipt-given-as-an-online-answer', 'signed-plain', { statusAnswer: { ...answer, file: `${PUBLISHER}/status/signed-plain.confirmation.jws` } });
  status('a-status-answer-given-as-the-revocation-list', 'signed-plain', { revocationList: answer.file });
  status('no-list', 'signed-plain', { revocationList: undefined });
  status('no-list-and-a-certificate-the-list-revokes', 'revoked', { revocationList: undefined });
  status('no-list-and-a-certificate-revoked-later', 'revoked-before', { revocationList: undefined });
  status('no-list-and-a-co-signer', 'signed-cosigned', { revocationList: undefined });
  status('no-list-and-a-withdrawn-document', 'withdrawn', { revocationList: undefined });
  status('no-list-and-a-superseded-document', 'superseded', { revocationList: undefined });
  // Times with milliseconds: with no list, checkedAt is the time of the stored status answer, or of an online one.
  const onlineMs = vectors.statusAnswers.find((a) => a.for === 'signed-milliseconds.jzm');
  assert.notEqual(new Date(onlineMs.time).getUTCMilliseconds(), 0);
  status('no-list-and-times-with-milliseconds', 'signed-milliseconds', { revocationList: undefined });
  status('an-online-answer-with-milliseconds', 'signed-milliseconds', { statusAnswer: { file: `${PUBLISHER}/${onlineMs.file}`, nonce: onlineMs.nonce } });
  status('no-list-and-a-superseded-document-with-milliseconds', 'superseded-milliseconds', { revocationList: undefined });
});

group('signed', 'roots', 'The roots a reader trusts decide between certified and signed (spec 6.9.4, 6.9.8). A file is given a result '
  + 'with roots that are not those of expected.json: none, another root, both. What is checked before the chain (the block, the '
  + 'digest, the algorithms) gives the same result whatever is trusted; a signed result shows no name, code or facts, with a key too.', (add) => {
  const roots = (id, file, list, extra = {}) => add(id, ['6.9.4', '6.9.8'], signedFile(file), verifyPublisher({ roots: list.map((root) => `${PUBLISHER}/pki/${root}.der`), ...extra.held }), extra.open ? { open: extra.open } : {});
  for (const file of ['signed-plain', 'signed-cosigned', 'cross-certified', 'withdrawn', 'revoked', 'timestamp-outside']) roots(`no-roots-${file}`, file, []);
  roots('no-roots-and-the-files-key', 'signed-cosigned', [], { open: { key: SECRET('key') } });
  for (const file of ['stripped-algorithm', 'changed-byte', 'changed-gap', 'invalid-block-crc', 'unsigned', 'changed-trailing-byte']) roots(`no-roots-${file}`, file, []);
  roots('another-root', 'signed-plain', ['untrusted-root']);
  roots('both-roots', 'signed-plain', ['test-root', 'untrusted-root']);
  roots('both-roots-the-other-first', 'signed-plain', ['untrusted-root', 'test-root']);
  roots('an-issuing-certificate-is-not-a-root', 'signed-plain', ['test-issuing']);
  roots('a-self-signed-publisher-certificate-is-not-a-root', 'self-signed', ['self-signed-sable-line-logistics']);
  roots('identifiers-under-another-arc', 'signed-plain', ['test-root'], { held: { arc: '2.999.2' } });
});

// ---- versions: the history a file holds (spec 11.3) ----

group('versions', 'history', 'Files with a version chain (spec 11.3): three versions, each with a note, newest first; '
  + 'and opening the file as of an earlier version. writtenAt is a real time that differs per fixture, so the cases '
  + 'compare only each version\'s number, note and live row count.', (add) => {
  const files = both('versioned');
  add('list', ['11.3'], files, { op: 'versions' });
  add('as-of-the-first-version-count', ['11.3'], files, { op: 'count' }, { open: { asOf: 0 } });
  add('as-of-the-first-version-rows', ['11.3'], files, { op: 'rows', select: ['id'] }, { open: { asOf: 0 } });
  add('as-of-the-middle-version-count', ['11.3'], files, { op: 'count' }, { open: { asOf: 1 } });
  // As of the newest version is the same as opening normally.
  add('as-of-the-newest-version-count', ['11.3'], files, { op: 'count' }, { open: { asOf: 2 } });
  // A version past the newest is a validation error (spec 11.3).
  add('as-of-past-the-newest', ['11.3'], files, { op: 'count' }, { open: { asOf: 9 } });
});

group('versions', 'appended', 'A file written before versions (formats 1.0-1.7.x) holds no version chain, so its versions '
  + 'are found by the backward trailer scan (spec 11.2): two versions, neither with a note.', (add) => {
  add('list', ['11.2', '11.3'], both('appended'), { op: 'versions' });
});

// ---- level: write (each implementation writes the case; then every library reads what each wrote) ----

const writeGroups = [];
/** A group of `write` cases: each gives what to write and the reads that check it, or is refused (`'refused'`). */
function writeGroup(name, about, build) {
  const cases = [];
  build((id, spec, given, checks) => cases.push({ id: `write/${name}/${id}`, spec, write: given, checks }));
  writeGroups.push({ level: 'write', name, about, cases });
}

/**
 * A group of `sequences` cases: a shared file written, then changed step by step by its owner, then read and sent to
 * with its keys. A check may say what it must give (`want`): this library must agree, or the script stops.
 */
function sequenceGroup(name, about, build) {
  const cases = [];
  build((id, spec, given, steps, checks) => cases.push({ id: `sequences/${name}/${id}`, spec, write: given, steps, checks }));
  writeGroups.push({ level: 'sequences', name, about, cases });
}

const DATASET = { columns: { $ref: 'fixtures/dataset.json#/columns' }, rows: { $ref: 'fixtures/dataset.json#/rows' } };
const DATASET_META = { $ref: 'fixtures/dataset.json#/metadata' };
const COUNTRY_COLUMNS = [{ name: 'country', type: 'string', nullable: false }, { name: 'people', type: 'int' }, { name: 'firstId', type: 'int' }];
const COUNTRY_ROWS = [['BW', '100', '2'], ["Côte d’Ivoire", '100', '4'], ['NA', '100', '1'], ['ZA', '99', '5'], ['ZW', '100', '3']]
  .map(([country, people, firstId]) => ({ country, people, firstId }));
const reading = (action, table) => ({ ...(table === undefined ? {} : { table }), do: action });
const READ_BACK = [reading({ op: 'describe' }), reading({ op: 'rows' }), reading({ op: 'verify' })];

writeGroup('basics', 'A table of every type: the fixtures\' dataset (500 rows, nulls, an int beyond 2^53, decimals, binary, json), written with its indexes and metadata, in chunks of the writer\'s size and in small ones without compression, and with no rows.', (add) => {
  add('every-type', ['5.1', '5.3', '6.1', '6.2', '6.4', '8'], { ...DATASET, metadata: DATASET_META }, [
    ...READ_BACK, reading({ op: 'count' }), reading({ op: 'get', row: 499 }),
    reading(ids({ country: 'ZA', score: { gte: 50 } })), reading(ids({ name: { contains: 'son 49' } })), reading(ids({ joined: { gte: '2015-05-01T00:00:00.000Z' } }, { limit: 3 })),
  ]);
  add('small-chunks', ['4.3', '6.3', '6.4'], { ...DATASET, chunkRows: 7, codec: 'none' }, [
    ...READ_BACK, reading({ op: 'get', row: 250 }), reading({ op: 'rows', reverse: true, limit: 3, select: ['id'] }), reading(ids({ id: { in: ['6', '7', '497'] } })),
  ]);
  add('no-rows', ['6.1', '6.3'], { columns: DATASET.columns, rows: [] }, [...READ_BACK, reading({ op: 'count' })]);
  // The upper datetime boundary the format holds (spec 5.1), 9999-12-31T23:59:59.999Z, with the millisecond before
  // the epoch and the epoch, written and read back unchanged by every implementation. (The lower boundary,
  // 0001-01-01, is in each library's own tests: some conformance harnesses render a year below 1000 without the
  // leading zeros the spec's four-digit year needs — a harness quirk, not a library one; see docs/TASKS.md.)
  add('datetime-edges', ['5.1'], {
    columns: [{ name: 'at', type: 'datetime', nullable: false }],
    rows: ['1969-12-31T23:59:59.999Z', '1970-01-01T00:00:00.000Z', '9999-12-31T23:59:59.999Z'].map((at) => ({ at })),
  }, [...READ_BACK, reading({ op: 'find', filter: { at: { gte: '9999-01-01T00:00:00.000Z' } } })]);
  // icontains matches by Unicode simple case folding (spec 9.2): every implementation folds a string the same way.
  // These rows and queries turn on the fold's defining traits — a final sigma unifies with Σ/σ, ẞ folds to ß, İ has no
  // simple fold so it is not ASCII i, the Kelvin sign folds to k, a fullwidth capital folds to the fullwidth small
  // letter (not ASCII), and accents are kept (café does not match cafe). Only row ids come back, so no rendering quirk
  // of a runner can disturb it.
  add('icontains-case-fold', ['9.2'], {
    columns: [{ name: 'id', type: 'int', nullable: false }, { name: 'name', type: 'string', nullable: false }],
    rows: [
      { id: '0', name: '\u03A3x\u03C2' }, { id: '1', name: 'a\u1E9Eb' }, { id: '2', name: 'a\u00DFb' },
      { id: '3', name: '\u0130x' }, { id: '4', name: 'ix' }, { id: '5', name: '1\u212A' },
      { id: '6', name: '\uFF21z' }, { id: '7', name: 'caf\u00E9' }, { id: '8', name: 'CAF\u00C9' },
    ],
  }, [
    ...READ_BACK,
    reading(ids({ name: { icontains: '\u03C2' } })), reading(ids({ name: { icontains: '\u1E9E' } })),
    reading(ids({ name: { icontains: 'i' } })), reading(ids({ name: { icontains: '\u0130' } })),
    reading(ids({ name: { icontains: 'k' } })), reading(ids({ name: { icontains: '\uFF41' } })),
    reading(ids({ name: { icontains: 'cafe' } })), reading(ids({ name: { icontains: 'CAF\u00C9' } })),
  ]);
});

writeGroup('nested', 'Lists and objects to any depth (spec 5.4): the rows of the nested fixture, written again.', (add) => {
  add('lists-and-objects', ['5.4', '12'], { columns: { $ref: 'fixtures/nested.json#/columns' }, rows: { $ref: 'conformance/rows/nested.json' }, chunkRows: 40 }, [
    ...READ_BACK, reading({ op: 'get', row: 37 }), reading({ op: 'rows', select: ['head', 'grid'], offset: 20, limit: 4 }),
  ]);
  add('decimals', ['5.1', '5.2'], { columns: { $ref: 'fixtures/decimals.json#/columns' }, rows: { $ref: 'conformance/rows/decimals.json' } }, READ_BACK);
});

writeGroup('order', 'A declared order (spec 6.7): plain, and with text compared ignoring case and accents and with the numbers inside it by value; nulls first. A row out of the order is refused.', (add) => {
  add('sorted-by', ['6.7'], { columns: COUNTRY_COLUMNS, rows: COUNTRY_ROWS, sortedBy: ['country'] }, [...READ_BACK, reading({ op: 'find', filter: { country: 'NA' } })]);
  const names = ['Émile', 'file1', 'File2', 'file10', 'FILE20', 'item 3', 'Item 20', 'ítem 100', 'Zoë'];
  add('text-order', ['6.7'], { columns: [{ name: 'name', type: 'string' }], rows: [{ name: null }, ...names.map((name) => ({ name }))], sortedBy: [{ column: 'name', nocase: true, natural: true }], chunkRows: 3 }, READ_BACK);
  add('plain-key-then-text', ['6.7'], { columns: [{ name: 'region', type: 'string' }, { name: 'name', type: 'string' }], rows: ['A', 'B'].flatMap((region) => ['x1', 'X2', 'x10'].map((name) => ({ region, name }))), sortedBy: ['region', { column: 'name', natural: true, nocase: true }] }, [...READ_BACK, reading({ op: 'find', filter: { region: 'B' } })]);
  add('out-of-order', ['6.7'], { columns: COUNTRY_COLUMNS, rows: [...COUNTRY_ROWS].reverse(), sortedBy: ['country'] }, 'refused');
  add('out-of-text-order', ['6.7'], { columns: [{ name: 'name', type: 'string' }], rows: [{ name: 'file10' }, { name: 'File2' }], sortedBy: [{ column: 'name', nocase: true, natural: true }] }, 'refused');
});

writeGroup('tables', 'Several tables in one file (spec 6.2), each with its own columns, indexes and order; the metadata is the file\'s.', (add) => {
  add('two-tables', ['6.2', '6.7'], { tables: [{ name: 'people', ...DATASET }, { name: 'countries', columns: COUNTRY_COLUMNS, rows: COUNTRY_ROWS, sortedBy: ['country'] }], metadata: DATASET_META }, [
    reading({ op: 'describe' }, 'people'), reading({ op: 'describe' }, 'countries'), reading({ op: 'rows' }, 'countries'), reading({ op: 'count' }, 'people'),
    reading({ op: 'find', filter: { people: { gte: 100 } } }, 'countries'), reading({ op: 'verify' }),
  ]);
});

writeGroup('refused', 'What a writer must refuse (spec 5.1, 6.1, 6.7, 7.2): nothing is written.', (add) => {
  add('null-where-none-is-allowed', ['5.1'], { columns: [{ name: 'id', type: 'int', nullable: false }], rows: [{ id: '1' }, { id: null }] }, 'refused');
  add('a-column-twice', ['6.1'], { columns: [{ name: 'a', type: 'int' }, { name: 'a', type: 'string' }], rows: [] }, 'refused');
  add('an-order-of-no-column', ['6.7'], { columns: [{ name: 'a', type: 'int' }], rows: [], sortedBy: ['b'] }, 'refused');
  add('natural-on-an-int', ['6.7'], { columns: [{ name: 'a', type: 'int' }], rows: [], sortedBy: [{ column: 'a', natural: true }] }, 'refused');
  // A password's KDF count below the floor (spec 7.2: at least 1,000) and above what the reference implementations write (10,000,000; decision 4).
  add('kdf-iterations-below-1000', ['7.2'], { columns: [{ name: 'a', type: 'int' }], rows: [], password: 'a password', kdfIterations: 999 }, 'refused');
  add('kdf-iterations-above-the-reference-limit', ['7.2'], { columns: [{ name: 'a', type: 'int' }], rows: [], password: 'a password', kdfIterations: 10_000_001 }, 'refused');
  add('a-key-and-a-password', ['7.2'], { columns: [{ name: 'a', type: 'int' }], rows: [], key: KEY, password: PASSWORD }, 'refused');
});

// A check of a `write` case, opened as its `open` says (a key, a password, or nothing), with what it must give (`want`).
const opens = (open, action, want) => ({ ...(open === undefined ? {} : { open }), do: action, ...(want === undefined ? {} : { want }) });
const KEY_FAILS = (OPENED) => [ // keys and passwords that do not open an encrypted file (each `key`)
  ...OPENED, opens(undefined, { op: 'describe' }, { error: 'key' }),
];

// Files stored in a document (spec 6.8): text, three 256 KiB blocks of a repeated unit, the same bytes by another path,
// an empty file, and an SVG a viewer may not save. The same set is written plain, with a key and with a password.
const REPEAT_UNIT = Buffer.from([1, 2, 3, 4, 5, 6, 7]).toString('base64'); // a 7-byte unit, not a block's multiple
const STORED_FILES = [
  { path: 'index.html', type: 'text/html', content: { text: '<!doctype html><h1>Stored</h1>\n' } },
  { path: 'docs/za.bin', content: { repeat: REPEAT_UNIT, size: 600_000 } },
  { path: 'docs/shared.bin', content: { repeat: REPEAT_UNIT, size: 600_000 } }, // the same bytes, stored once
  { path: 'empty.txt', content: { text: '' } },
  { path: 'img/logo.svg', type: 'image/svg+xml', content: { text: '<svg xmlns="http://www.w3.org/2000/svg"/>' }, actions: { save: false } },
];
const FILE_CHECKS = (open) => [
  opens(open, { op: 'files' }),
  ...STORED_FILES.map((f) => opens(open, { op: 'read-file', path: f.path })),
  opens(open, { op: 'read-file-range', path: 'docs/za.bin', start: 262_136, end: 262_152 }), // across a block's end
  opens(open, { op: 'read-file-range', path: 'docs/za.bin', start: 599_990, end: 600_000 }), // to the end
  opens(open, { op: 'read-file-range', path: 'docs/za.bin', start: 599_990, end: 600_050 }), // past the end
  opens(open, { op: 'actions', path: 'img/logo.svg' }),
  opens(open, { op: 'actions', path: 'index.html' }),
];

writeGroup('encrypted', 'A file encrypted with a master key or a password (spec 7.2, 7.3): every section is encrypted, '
  + 'and it opens only with the right key or password. The nonces and salts are random, so each library reads back what it wrote.', (add) => {
  const KEY_CHECKS = (OPENED) => KEY_FAILS([...OPENED, opens({ key: OTHER_KEY }, { op: 'describe' }, { error: 'key' }),
    opens({ password: PASSWORD }, { op: 'describe' }, { error: 'key' }), opens({ key: ACCESS_KEY }, { op: 'describe' }, { error: 'key' })]);
  add('key-every-type', ['5.1', '7.3', '7.4', '7.5'], { ...DATASET, metadata: DATASET_META, key: KEY }, KEY_CHECKS([
    opens({ key: KEY }, { op: 'describe' }, { describe: { encrypted: true } }), opens({ key: KEY }, { op: 'rows' }),
    opens({ key: KEY }, { op: 'count' }), opens({ key: KEY }, { op: 'get', row: 499 }),
    opens({ key: KEY }, ids({ country: 'ZA', score: { gte: 50 } })), opens({ key: KEY }, { op: 'verify' }, { verify: { checkedBy: 'encryption' } }),
  ]));
  add('key-small-chunks-no-compression', ['6.3', '7.3', '7.5'], { ...DATASET, chunkRows: 7, codec: 'none', key: KEY }, KEY_FAILS([
    opens({ key: KEY }, { op: 'rows' }), opens({ key: KEY }, { op: 'get', row: 250 }), opens({ key: KEY }, { op: 'verify' }, { verify: { checkedBy: 'encryption' } }),
  ]));
  add('key-two-tables', ['6.2', '7.3'], { tables: [{ name: 'people', ...DATASET }, { name: 'countries', columns: COUNTRY_COLUMNS, rows: COUNTRY_ROWS, sortedBy: ['country'] }], metadata: DATASET_META, key: KEY }, KEY_FAILS([
    { open: { key: KEY }, table: 'people', do: { op: 'describe' }, want: { describe: { encrypted: true } } },
    { open: { key: KEY }, table: 'countries', do: { op: 'rows' } }, { open: { key: KEY }, table: 'people', do: { op: 'count' } },
    opens({ key: KEY }, { op: 'verify' }, { verify: { checkedBy: 'encryption' } }),
  ]));
  add('key-nested', ['5.4', '7.3'], { columns: { $ref: 'fixtures/nested.json#/columns' }, rows: { $ref: 'conformance/rows/nested.json' }, chunkRows: 40, key: KEY }, KEY_FAILS([
    opens({ key: KEY }, { op: 'rows' }), opens({ key: KEY }, { op: 'get', row: 37 }), opens({ key: KEY }, { op: 'verify' }, { verify: { checkedBy: 'encryption' } }),
  ]));
  add('key-no-rows', ['6.1', '7.3'], { columns: DATASET.columns, rows: [], key: KEY }, KEY_FAILS([
    opens({ key: KEY }, { op: 'describe' }, { describe: { encrypted: true } }), opens({ key: KEY }, { op: 'count' }, { count: 0 }), opens({ key: KEY }, { op: 'verify' }, { verify: { checkedBy: 'encryption' } }),
  ]));
  add('password-every-type', ['7.2', '7.3', '7.5'], { ...DATASET, metadata: DATASET_META, password: PASSWORD, kdfIterations: KDF }, KEY_FAILS([
    opens({ password: PASSWORD }, { op: 'describe' }, { describe: { encrypted: true } }), opens({ password: PASSWORD }, { op: 'rows' }),
    opens({ password: PASSWORD }, { op: 'count' }), opens({ password: PASSWORD }, { op: 'verify' }, { verify: { checkedBy: 'encryption' } }),
    opens({ password: 'not the password' }, { op: 'describe' }, { error: 'key' }), opens({ key: KEY }, { op: 'describe' }, { error: 'key' }),
  ]));
  // The password's own UTF-8 bytes open it (spec 7.2): the same letters with ä and ö as a letter and a combining mark (U+0308) do not.
  const SCRIPTS = 'pässwörd Ζ 日本 👋';
  const COMBINED = 'pa\u0308sswo\u0308rd Ζ 日本 👋';
  add('password-of-several-scripts', ['7.2'], { columns: COUNTRY_COLUMNS, rows: COUNTRY_ROWS, sortedBy: ['country'], password: SCRIPTS, kdfIterations: KDF }, [
    opens({ password: SCRIPTS }, { op: 'describe' }, { describe: { encrypted: true } }), opens({ password: SCRIPTS }, { op: 'rows' }),
    opens({ password: COMBINED }, { op: 'describe' }, { error: 'key' }), opens(undefined, { op: 'describe' }, { error: 'key' }),
  ]);
  add('key-with-stored-files', ['6.8', '7.3'], { columns: COUNTRY_COLUMNS, rows: COUNTRY_ROWS, sortedBy: ['country'], key: KEY, files: STORED_FILES }, [
    ...FILE_CHECKS({ key: KEY }), opens(undefined, { op: 'files' }, { error: 'key' }),
  ]);
  add('password-with-stored-files', ['6.8', '7.2', '7.3'], { columns: COUNTRY_COLUMNS, rows: COUNTRY_ROWS, sortedBy: ['country'], password: PASSWORD, kdfIterations: KDF, files: STORED_FILES }, [
    ...FILE_CHECKS({ password: PASSWORD }), opens(undefined, { op: 'files' }, { error: 'key' }),
  ]);
  add('a-plain-file-with-a-key', ['7.5'], { columns: COUNTRY_COLUMNS, rows: COUNTRY_ROWS, sortedBy: ['country'] }, [
    opens({ key: KEY }, { op: 'describe' }, { error: 'key' }), opens({ password: PASSWORD }, { op: 'describe' }, { error: 'key' }),
  ]);
});

writeGroup('files', 'Files stored in a document (spec 6.8): read back by path, by range, and with their actions.', (add) => {
  add('stored-files', ['6.8'], { columns: COUNTRY_COLUMNS, rows: COUNTRY_ROWS, sortedBy: ['country'], files: STORED_FILES }, FILE_CHECKS(undefined));
});

// ---- write the files ----

const sets = new Map(); // name -> rows written under spec/conformance/rows
const files = new Map(); // path under spec/conformance -> text

for (const g of groups) {
  const cases = g.cases.map(({ id, spec, files: fixtures, table, open, rows: set, ids: expectIds, damaged, vector, omit = [], do: action }) => {
    const results = fixtures.map((file) => run({ file, table, open, do: action }));
    for (const result of results) for (const member of omit) delete result.describe[member];
    for (let i = 1; i < results.length; i++) assert.deepEqual(results[i], results[0], `${id}: ${fixtures[i]} and ${fixtures[0]} differ`);
    // A damaged file whose damage this read does not meet: reading it is allowed, and so is refusing it.
    const expect = damaged && !results[0].error ? { errorIfAny: 'format' } : results[0];
    if (damaged) assert.ok(!results[0].error || results[0].error === 'format', `${id}: ${results[0].error}`);
    // A publisher signature vector: the answer its expected.json gives, member for member.
    if (vector) for (const [name, value] of Object.entries(vector)) assert.deepEqual(expect.publisher?.[name], value, `${id}: ${name} is not what expected.json says`);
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

// ---- level: sequences (a shared file written, changed step by step, then read and sent to with its keys) ----

const ACKS = {
  columns: ['ack', 'ward', 'result', 'ackAction', 'ackNote'].map((name, n) => ({ name, type: 'string', ...(n < 2 ? { nullable: false } : {}) })),
  rows: [['A-1', 'W1', 'K+ 6.9'], ['A-2', 'W1', 'Hb 6.1'], ['A-3', 'W2', 'Na 118']].map(([ack, ward, result]) => ({ ack, ward, result })),
};
const ack = (id, ward) => ({ ack: id, ward, result: 'x' });
const as = (key, action, want) => ({ open: { key }, do: action, ...(want === undefined ? {} : { want }) });
const [SENT, NOT_SENT] = [{}, { error: 'validation' }];
const features = (...names) => as(KEY, { op: 'describe' }, { describe: { writerFeatures: names } });
const count = (key, n) => as(key, { op: 'count' }, { count: n });

sequenceGroup('limits', 'What a key may send back (spec 7.9, 7.9.1), after the owner changes the document\'s settings and the grants. '
  + 'The file is the hospital\'s of spec/fixtures/edit-limits: bob has no limit, sally may only set ackNote, and neither add nor delete. '
  + 'Her limit stays until the owner takes it away: through settings that allow no more than it does, appends, and grants given again.', (add) => {
  const EDIT = { key: ['ack'], columns: ['ward', 'ackAction', 'ackNote'], add: true, delete: true };
  const NOTES = { key: ['ack'], columns: ['ackNote'] };
  const LIMIT = { columns: ['ackNote'], add: false, delete: false };
  const DOCTOR = { key: BOB, label: 'Doctor' };
  const IPC = { key: SALLY, label: 'Infection control' };
  const shared = (grants = [DOCTOR, { ...IPC, edit: LIMIT }], settings = EDIT) => ({ ...ACKS, key: KEY, access: { partitionBy: 'ward', grants }, edit: settings });
  const note = { op: 'send', update: [{ ack: 'A-1', ackNote: 'seen' }] };
  const action = { op: 'send', update: [{ ack: 'A-1', ackAction: 'acknowledged' }] };
  const remove = { op: 'send', delete: [{ ack: 'A-2' }] };
  const added = { op: 'send', add: [{ ack: 'A-9', ward: 'W1', ackNote: 'new' }] };
  // The document allows everything, and sally's limit holds.
  const LIMITED = [
    as(SALLY, note, SENT), as(SALLY, action, NOT_SENT), as(SALLY, remove, NOT_SENT), as(SALLY, added, NOT_SENT),
    as(BOB, action, SENT), as(BOB, remove, SENT), as(BOB, added, SENT), features('edit-limits'),
  ];
  add('as-written', ['7.9.1'], shared(), [], LIMITED);
  add('settings-that-allow-no-more-than-the-limit', ['7.9.1'], shared(), [{ update: { edit: NOTES } }], [
    as(SALLY, note, SENT), as(SALLY, action, NOT_SENT), as(BOB, note, SENT), as(BOB, action, NOT_SENT), as(BOB, remove, NOT_SENT), features('edit-limits'),
  ]);
  add('settings-narrowed-then-widened', ['7.9.1'], shared(), [{ update: { edit: NOTES } }, { update: { edit: EDIT } }], LIMITED);
  add('narrowed-appended-to-and-widened', ['7.9.1', '11.2'], shared(), [
    { update: { edit: NOTES } }, { append: { insert: [ack('A-4', 'W1')] } }, { append: { grants: [DOCTOR] } }, { update: { edit: EDIT } },
  ], LIMITED);
  add('written-narrow-then-widened', ['7.9.1'], shared(undefined, NOTES), [{ update: { edit: EDIT } }], LIMITED);
  add('no-settings-then-settings', ['7.9.1'], shared(), [{ update: { edit: null } }, { update: { edit: EDIT } }], LIMITED);
  add('while-the-document-takes-no-changes', ['7.9', '7.9.1'], shared(), [{ update: { edit: null } }], [as(SALLY, note, NOT_SENT), as(BOB, note, NOT_SENT), features('edit-limits')]);
  add('granted-again-without-a-limit', ['7.9.1'], shared(), [{ update: { grants: [IPC] } }], LIMITED);
  add('granted-again-by-an-append', ['7.9.1', '11.2'], shared(), [{ append: { grants: [IPC] } }], LIMITED);
  add('a-limit-given-by-an-append', ['7.9.1', '11.2'], shared([DOCTOR, IPC]), [{ append: { grants: [{ ...IPC, edit: LIMIT }] } }], LIMITED);
  add('a-limit-taken-away', ['7.9.1'], shared(), [{ update: { grants: [{ ...IPC, edit: {} }] } }], [as(SALLY, action, SENT), as(SALLY, remove, SENT), as(SALLY, added, SENT), features()]);
  add('taken-away-and-given-again', ['7.9.1'], shared(), [{ update: { grants: [{ ...IPC, edit: {} }] } }, { update: { grants: [{ ...IPC, edit: LIMIT }] } }], LIMITED);
});

sequenceGroup('grants', 'The rows each key reads (spec 7.6) after the owner updates the file, appends to it, and gives and takes grants (spec 11.1, 11.2). '
  + 'Bob is granted ward W1 and sally every ward. A key that was revoked opens nothing of the new version.', (add) => {
  const shared = { ...ACKS, key: KEY, access: { partitionBy: 'ward', grants: [{ key: BOB, rows: ['W1'] }, { key: SALLY }] } };
  const NO_KEY = { error: 'key' };
  add('as-written', ['7.6'], shared, [], [count(BOB, 2), count(SALLY, 3), count(KEY, 3), as(ERIN, { op: 'count' }, NO_KEY)]);
  add('revoked', ['7.6', '11.1'], shared, [{ update: { revoke: [BOB] } }], [as(BOB, { op: 'count' }, NO_KEY), count(SALLY, 3)]);
  add('revoked-then-appended-to', ['7.6', '11.2'], shared, [{ update: { revoke: [BOB] } }, { append: { insert: [ack('A-4', 'W1')] } }], [as(BOB, { op: 'count' }, NO_KEY), count(SALLY, 4)]);
  add('revoked-then-granted-another-ward', ['7.6', '11.1'], shared, [{ update: { revoke: [BOB] } }, { update: { grants: [{ key: BOB, rows: ['W2'] }] } }], [
    count(BOB, 1), as(BOB, { op: 'rows', select: ['ack'] }, { rows: [{ ack: 'A-3' }] }),
  ]);
  add('granted-less-by-an-update', ['7.6', '11.1'], shared, [{ update: { grants: [{ key: SALLY, rows: ['W2'] }] } }], [count(SALLY, 1), count(BOB, 2)]);
  add('granted-more-by-an-append', ['7.6', '11.2'], shared, [{ append: { grants: [{ key: BOB, rows: ['W1', 'W2'] }] } }], [count(BOB, 3)]);
  add('a-key-granted-by-an-append', ['7.6', '11.2'], shared, [{ append: { insert: [ack('A-4', 'W2')] } }, { append: { grants: [{ key: ERIN, rows: ['W2'] }] } }], [count(ERIN, 2), count(BOB, 2)]);
  add('rows-of-a-new-ward', ['7.6.2', '11.2'], shared, [{ append: { insert: [ack('A-4', 'W3'), ack('A-5', 'W1')] } }], [count(BOB, 3), count(SALLY, 5)]);
  add('a-new-ward-granted-before-it-has-rows', ['7.6.2', '11.2'], shared, [{ update: { grants: [{ key: BOB, rows: ['W1', 'W3'] }] } }, { append: { insert: [ack('A-4', 'W3')] } }], [count(BOB, 3)]);
  add('updated-then-appended-to', ['11.1', '11.2'], shared, [{ update: { insert: [ack('A-4', 'W1')], delete: { ack: 'A-3' } } }, { append: { insert: [ack('A-5', 'W2')] } }], [
    count(BOB, 3), count(SALLY, 4), as(SALLY, { op: 'rows', select: ['ack'] }),
  ]);
});

sequenceGroup('masks', 'Masks given, changed and taken away by the owner (spec 7.6.8), in a file whose keys have limits (spec 7.9.1). '
  + 'A change of masks changes the column groups a grant names and nothing else: its rows, its label, the time it ends and its limit stay '
  + '(spec 11.1). Bob is granted everything; sally ward W1, the result and a limit (she may only set ackNote); erin every ward and not the result. '
  + 'The lock "pay" opens with a password. No key comes to read what it was not granted, and none loses its limit.', (add) => {
  const EDIT = { key: ['ack'], columns: ['ward', 'ackAction', 'ackNote'], add: true, delete: true };
  const LIMIT = { columns: ['ackNote'], add: false, delete: false };
  const ENDS = '2099-01-01T00:00:00.000Z';
  const PAY = { id: 'pay', password: 'open-pay', iterations: 1000 };
  const OPEN = [{ lock: 'pay', password: 'open-pay' }];
  const NOTHING = { lock: 'pay' };
  const LAST_TWO = { lock: 'pay', show: { last: 2 } };
  const WARD_1 = { lock: 'pay', rows: { ward: 'W1' } };
  const DOCTOR = { key: BOB, label: 'Doctor' };
  const ipc = (columns) => ({ key: SALLY, rows: ['W1'], columns, label: 'Infection control', expires: ENDS, edit: LIMIT });
  const clerk = (columns) => ({ key: ERIN, columns, label: 'Clerk', edit: { delete: false } });
  // The result in the default column group, or in a group of its own ("lab") that erin is not granted.
  const columnsWith = (mask) => ACKS.columns.map((c) => (c.name === 'result' && mask ? { ...c, mask } : c));
  const shared = (mask, grants, columnGroups) => ({
    columns: columnsWith(mask), rows: ACKS.rows, key: KEY, locks: [PAY], access: { partitionBy: 'ward', ...(columnGroups ? { columnGroups } : {}), grants }, edit: EDIT,
  });
  const LAB = { lab: ['result'] };
  const masks = (mask) => ({ update: { masks: { result: mask } } });
  const withLock = (key, action, want) => ({ open: { key, unlock: OPEN }, do: action, ...(want === undefined ? {} : { want }) });
  const note = { op: 'send', update: [{ ack: 'A-1', ackNote: 'seen' }] };
  const action = { op: 'send', update: [{ ack: 'A-1', ackAction: 'acknowledged' }] };
  const remove = { op: 'send', delete: [{ ack: 'A-2' }] };
  const added = { op: 'send', add: [{ ack: 'A-9', ward: 'W1', ackNote: 'new' }] };
  // Sally's limit holds, erin's too, and bob has none. Then: who the owner's list says has what, what each key is
  // told of masks and locks, and the rows each reads with the lock closed and opened.
  const everyone = (...more) => [
    as(SALLY, note, SENT), as(SALLY, action, NOT_SENT), as(SALLY, remove, NOT_SENT), as(SALLY, added, NOT_SENT),
    as(ERIN, action, SENT), as(ERIN, remove, NOT_SENT), as(BOB, action, SENT), as(BOB, remove, SENT), as(BOB, added, SENT),
    as(KEY, { op: 'access' }), as(SALLY, { op: 'access' }), as(ERIN, { op: 'access' }),
    as(KEY, { op: 'masked' }), as(SALLY, { op: 'masked' }), as(ERIN, { op: 'masked' }), as(SALLY, { op: 'locks' }), as(ERIN, { op: 'locks' }),
    as(SALLY, { op: 'rows' }), withLock(SALLY, { op: 'rows' }), as(ERIN, { op: 'rows' }), withLock(ERIN, { op: 'rows' }), withLock(BOB, { op: 'rows' }), as(KEY, { op: 'rows' }),
    as(SALLY, { op: 'merged' }), withLock(SALLY, { op: 'merged' }), as(ERIN, { op: 'merged' }),
    ...more,
  ];
  const limits = features('edit-limits', 'file-locks', 'masked-columns'); // sorted as text, as `describe` gives them

  // The result in the default group: every key with that group has it, and has it masked afterwards.
  add('as-written-with-a-mask', ['7.6.8', '7.9.1'], shared(NOTHING, [DOCTOR, ipc(['*', 'mask.result']), clerk(['*'])]), [], everyone(limits));
  add('a-column-masked', ['7.6.8', '7.9.1', '11.1'], shared(null, [DOCTOR, ipc(['*']), clerk(['*'])]), [masks(NOTHING)], everyone(limits));
  add('a-column-masked-to-show-its-end', ['7.6.8', '7.9.1', '11.1'], shared(null, [DOCTOR, ipc(['*']), clerk(['*'])]), [masks(LAST_TWO)], everyone(limits));
  add('a-column-masked-in-one-ward', ['7.6.8', '7.9.1', '11.1'], shared(null, [DOCTOR, ipc(['*']), clerk(['*'])]), [masks(WARD_1)], everyone(limits));
  // The result in a group of its own, which erin does not have: she reads it neither before nor after.
  add('a-column-of-its-own-group-masked', ['7.6.8', '7.9.1', '11.1'], shared(null, [DOCTOR, ipc(['*', 'lab']), clerk(['*'])], LAB), [masks(NOTHING)], everyone(limits));
  add('a-mask-taken-away', ['7.6.8', '7.9.1', '11.1'], shared(NOTHING, [DOCTOR, ipc(['*', 'mask.result']), clerk(['*'])]), [masks(null)], everyone(features('edit-limits', 'file-locks')));
  add('what-a-mask-shows-changed', ['7.6.8', '7.9.1', '11.1'], shared(NOTHING, [DOCTOR, ipc(['*', 'mask.result']), clerk(['*'])]), [masks(LAST_TWO)], everyone(limits));
  add('a-mask-that-shows-its-end-taken-away', ['7.6.8', '7.9.1', '11.1'], shared(LAST_TWO, [DOCTOR, ipc(['*', 'mask.result']), clerk(['*'])]), [masks(null)], everyone(features('edit-limits', 'file-locks')));
  add('a-mask-that-shows-its-end-changed-to-show-nothing', ['7.6.8', '7.9.1', '11.1'], shared(LAST_TWO, [DOCTOR, ipc(['*', 'mask.result']), clerk(['*'])]), [masks(NOTHING)], everyone(limits));
  add('a-mask-of-one-ward-taken-away', ['7.6.8', '7.9.1', '11.1'], shared(WARD_1, [DOCTOR, ipc(['*', 'mask.result']), clerk(['*'])]), [masks(null)], everyone(features('edit-limits', 'file-locks')));
  add('a-mask-of-one-ward-changed-to-every-ward', ['7.6.8', '7.9.1', '11.1'], shared(WARD_1, [DOCTOR, ipc(['*', 'mask.result']), clerk(['*'])]), [masks(NOTHING)], everyone(limits));
  // More than one change, with appends and grants between them.
  add('masked-unmasked-and-masked-again', ['7.6.8', '7.9.1', '11.1'], shared(null, [DOCTOR, ipc(['*']), clerk(['*'])]), [masks(LAST_TWO), masks(null), masks(WARD_1)], everyone(limits));
  add('masked-then-appended-to-and-granted-again', ['7.6.8', '7.9.1', '11.1', '11.2'], shared(null, [DOCTOR, ipc(['*']), clerk(['*'])]), [
    masks(LAST_TWO), { append: { insert: [{ ack: 'A-4', ward: 'W1', result: 'pH 7.01' }] } }, { append: { grants: [DOCTOR] } },
    { update: { insert: [{ ack: 'A-5', ward: 'W2', result: 'Glu 1.9' }] } },
  ], everyone(limits));
  add('a-limit-taken-away-then-a-column-masked', ['7.6.8', '7.9.1', '11.1'], shared(null, [DOCTOR, ipc(['*']), { key: ERIN, columns: ['*'], label: 'Clerk' }]), [
    { update: { grants: [{ ...ipc(['*']), edit: {} }] } }, masks(NOTHING),
  ], [as(SALLY, action, SENT), as(SALLY, remove, SENT), as(KEY, { op: 'access' }), features('file-locks', 'masked-columns')]);
  add('revoked-then-a-column-masked', ['7.6.8', '11.1'], shared(null, [DOCTOR, ipc(['*']), clerk(['*'])]), [{ update: { revoke: [SALLY] } }, masks(NOTHING)], [
    as(SALLY, { op: 'count' }, { error: 'key' }), as(KEY, { op: 'access' }), as(ERIN, remove, NOT_SENT), withLock(ERIN, { op: 'rows' }),
  ]);
  // A limit that is wider than the settings are now is kept as it is (spec 7.9.1): the change of masks is not refused
  // for it, and it holds when the settings are wide again.
  add('settings-narrowed-then-a-column-masked-then-widened', ['7.6.8', '7.9', '7.9.1', '11.1'], shared(null, [DOCTOR, ipc(['*']), clerk(['*'])]), [
    { update: { edit: { key: ['ack'], columns: ['ackAction'] } } }, masks(NOTHING), { update: { edit: EDIT } },
  ], everyone(limits));
  // A change file made before the mask and applied after it is judged by the file as it is then.
  add('a-change-file-made-before-the-mask-and-applied-after', ['7.6.8', '7.9', '7.9.1', '11.1'], shared(null, [DOCTOR, ipc(['*']), clerk(['*'])]), [
    { change: { id: 'note', key: SALLY, update: [{ ack: 'A-1', ackNote: 'seen' }] } },
    { change: { id: 'action', key: BOB, update: [{ ack: 'A-2', ackAction: 'acknowledged' }] } },
    masks(NOTHING),
    { apply: { change: 'note', want: { updated: 1, refused: 0 } } }, { apply: { change: 'action', want: { updated: 1, refused: 0 } } },
  ], everyone(limits));
});

sequenceGroup('changes', 'Change files (spec 7.9) made with a key and applied by the owner, some of them after the owner changed the file, '
  + 'its settings or the sender\'s grant: a change file is judged by the file as it is when it is applied. Bob is granted ward W1 and sally every ward.', (add) => {
  const EDIT = { key: ['ack'], columns: ['ward', 'ackAction', 'ackNote'], add: true, delete: true };
  const NOTES = { key: ['ack'], columns: ['ackNote'] };
  const LIMIT = { columns: ['ackNote'], add: false, delete: false };
  const shared = { ...ACKS, key: KEY, access: { partitionBy: 'ward', grants: [{ key: BOB, rows: ['W1'] }, { key: SALLY }] }, edit: EDIT };
  const change = (id, key, changes) => ({ change: { id, key, ...changes } });
  const apply = (id, want, overwrite) => ({ apply: { change: id, ...(overwrite ? { overwrite: true } : {}), want } });
  const DONE = { conflicts: 0, refused: 0 };
  const NOT_APPLIED = { error: 'validation' };
  const note = (id, text = 'seen') => ({ update: [{ ack: id, ackNote: text }] });
  const acks = as(KEY, { op: 'rows', select: ['ack', 'ward', 'ackAction', 'ackNote'] });
  const bobs = as(BOB, { op: 'rows', select: ['ack', 'ackNote'] });

  // Applied as sent.
  add('an-update', ['7.9'], shared, [change('c1', BOB, note('A-1')), apply('c1', { updated: 1, ...DONE })], [acks, bobs, count(SALLY, 3)]);
  add('an-added-row-and-a-deleted-row', ['7.9', '7.6'], shared, [
    change('c1', BOB, { add: [{ ack: 'A-9', ward: 'W1', ackNote: 'new' }], delete: [{ ack: 'A-2' }] }), apply('c1', { added: 1, deleted: 1, ...DONE }),
  ], [acks, count(BOB, 2), count(SALLY, 3)]);
  add('two-keys-one-after-the-other', ['7.9'], shared, [
    change('c1', BOB, note('A-1')), apply('c1', { updated: 1, ...DONE }), change('c2', SALLY, { update: [{ ack: 'A-1', ackAction: 'acknowledged' }, { ack: 'A-3', ackNote: 'called' }] }),
    apply('c2', { updated: 2, ...DONE }),
  ], [acks]);
  add('after-an-append', ['7.9', '11.2'], shared, [change('c1', BOB, note('A-1')), { append: { insert: [ack('A-4', 'W1')] } }, apply('c1', { updated: 1, ...DONE })], [acks, count(BOB, 3)]);
  add('after-an-update-that-leaves-its-rows-alone', ['7.9', '11.1'], shared, [
    change('c1', BOB, note('A-1')), { update: { insert: [ack('A-4', 'W2')], delete: { ack: 'A-3' } } }, apply('c1', { updated: 1, ...DONE }),
  ], [acks]);

  // Rows that changed since the sender's copy are held, unless the owner says to overwrite.
  const TWICE = [change('c1', BOB, note('A-1')), change('c2', SALLY, note('A-1', 'called')), apply('c1', { updated: 1, ...DONE })];
  add('a-row-changed-since-the-senders-copy', ['7.9'], shared, [...TWICE, apply('c2', { updated: 0, conflicts: 1, refused: 0 })], [acks]);
  add('a-row-changed-since-overwritten', ['7.9'], shared, [...TWICE, apply('c2', { updated: 1, ...DONE }, true)], [acks]);
  add('a-change-file-applied-twice', ['7.9'], shared, [change('c1', BOB, note('A-1')), apply('c1', { updated: 1, ...DONE }), apply('c1', {})], [acks]);
  add('an-added-row-that-is-there', ['7.9'], shared, [
    change('c1', BOB, { add: [{ ack: 'A-9', ward: 'W1' }] }), change('c2', SALLY, { add: [{ ack: 'A-9', ward: 'W2' }] }), apply('c1', { added: 1, ...DONE }),
    apply('c2', { added: 0, conflicts: 1, refused: 0 }),
  ], [acks]);
  add('a-row-that-is-gone', ['7.9'], shared, [
    change('c1', BOB, { delete: [{ ack: 'A-2' }] }), change('c2', SALLY, note('A-2')), change('c3', SALLY, { delete: [{ ack: 'A-2' }] }), apply('c1', { deleted: 1, ...DONE }),
    apply('c2', { updated: 0, conflicts: 1, refused: 0 }), apply('c3', {}),
  ], [acks]);

  // The grant as it is when the change file is applied.
  add('revoked-since', ['7.9', '7.6'], shared, [change('c1', BOB, note('A-1')), { update: { revoke: [BOB] } }, apply('c1', NOT_APPLIED)], [acks]);
  add('revoked-and-granted-again-since', ['7.9', '7.6'], shared, [
    change('c1', BOB, note('A-1')), { update: { revoke: [BOB] } }, { update: { grants: [{ key: BOB, rows: ['W1'] }] } }, apply('c1', {}),
  ], [acks]);
  add('granted-another-ward-since', ['7.9', '7.6'], shared, [
    change('c1', BOB, note('A-1')), { update: { grants: [{ key: BOB, rows: ['W2'] }] } }, apply('c1', { updated: 0, refused: 1 }),
  ], [acks]);
  add('a-limit-given-since', ['7.9.1'], shared, [
    change('c1', SALLY, { update: [{ ack: 'A-1', ackAction: 'acknowledged' }, { ack: 'A-3', ackNote: 'called' }] }), { update: { grants: [{ key: SALLY, edit: LIMIT }] } },
    apply('c1', {}),
  ], [acks, features('edit-limits')]);
  add('a-limit-taken-away-since', ['7.9.1'], { ...shared, access: { partitionBy: 'ward', grants: [{ key: BOB, rows: ['W1'] }, { key: SALLY, edit: LIMIT }] } }, [
    change('c1', SALLY, note('A-3')), { update: { grants: [{ key: SALLY, edit: {} }] } }, apply('c1', { updated: 1, ...DONE }),
  ], [acks, features()]);
  add('a-row-moved-to-a-ward-not-granted', ['7.9', '7.6'], shared, [change('c1', BOB, { update: [{ ack: 'A-1', ward: 'W2' }] }), apply('c1', { updated: 0, refused: 1 })], [acks]);
  add('a-row-added-to-a-ward-not-granted', ['7.9', '7.6'], shared, [change('c1', BOB, { add: [{ ack: 'A-9', ward: 'W2' }] }), apply('c1', { added: 0, refused: 1 })], [acks]);
  add('a-row-moved-by-a-key-granted-both-wards', ['7.9', '7.6'], shared, [change('c1', SALLY, { update: [{ ack: 'A-1', ward: 'W2' }] }), apply('c1', { updated: 1, ...DONE })], [acks, count(BOB, 1)]);

  // The document's settings as they are when the change file is applied.
  add('settings-narrowed-since', ['7.9'], shared, [
    change('c1', BOB, { update: [{ ack: 'A-1', ackAction: 'acknowledged' }] }), change('c2', BOB, note('A-2')), { update: { edit: NOTES } }, apply('c1', {}), apply('c2', { updated: 1, ...DONE }),
  ], [acks]);
  add('no-settings-since', ['7.9'], shared, [change('c1', BOB, note('A-1')), { update: { edit: null } }, apply('c1', NOT_APPLIED)], [acks]);
  add('another-key-column-since', ['7.9'], shared, [change('c1', BOB, note('A-1')), { update: { edit: { ...EDIT, key: ['ack', 'ward'], columns: ['ackAction', 'ackNote'] } } }, apply('c1', {})], [acks]);

  // The partition column as a column of the row's key: the row names its partition there, and is in no other.
  const BY_WARD = { ...shared, edit: { key: ['ack', 'ward'], columns: ['ackAction', 'ackNote'], add: true, delete: true } };
  add('the-ward-in-the-key-a-row-added-to-a-ward-not-granted', ['7.9', '7.6'], BY_WARD, [change('c1', BOB, { add: [{ ack: 'A-9', ward: 'W2', ackNote: 'new' }] }), apply('c1', { added: 0, refused: 1 })], [acks]);
  add('the-ward-in-the-key-a-row-added-under-a-key-of-a-ward-not-granted', ['7.9', '7.6'], BY_WARD, [change('c1', BOB, { add: [{ ack: 'A-1', ward: 'W2', ackNote: 'new' }] }), apply('c1', { added: 0, refused: 1 })], [acks, count(BOB, 2)]);
  add('the-ward-in-the-key-a-row-added-to-the-ward-granted', ['7.9', '7.6'], BY_WARD, [change('c1', BOB, { add: [{ ack: 'A-9', ward: 'W1', ackNote: 'new' }] }), apply('c1', { added: 1, ...DONE })], [acks]);
  add('the-ward-in-the-key-a-row-added-by-a-key-granted-every-ward', ['7.9', '7.6'], BY_WARD, [change('c1', SALLY, { add: [{ ack: 'A-9', ward: 'W2', ackNote: 'new' }] }), apply('c1', { added: 1, ...DONE })], [acks]);
  add('the-ward-in-the-key-an-update-and-a-delete', ['7.9', '7.6'], BY_WARD, [
    change('c1', BOB, { update: [{ ack: 'A-1', ward: 'W1', ackNote: 'seen' }], delete: [{ ack: 'A-2', ward: 'W1' }] }), apply('c1', { updated: 1, deleted: 1, ...DONE }),
  ], [acks]);

  // A row with no ward is in the partition named by the empty text (spec 7.6.2), not the one named "null".
  const WARDS = {
    columns: ['ack', 'ward', 'ackNote'].map((name, n) => ({ name, type: 'string', ...(n < 1 ? { nullable: false } : {}) })),
    rows: [{ ack: 'A-1', ward: null }, { ack: 'A-2', ward: 'W1' }, { ack: 'A-3', ward: 'null' }],
    key: KEY, access: { partitionBy: 'ward', grants: [{ key: BOB, rows: [''] }, { key: SALLY, rows: ['null'] }, { key: ERIN, rows: ['W1'] }] },
    edit: { key: ['ack'], columns: ['ward', 'ackNote'], add: true },
  };
  const wards = as(KEY, { op: 'rows' });
  add('no-ward-changed-by-the-key-granted-the-empty-text', ['7.6.2', '7.9'], WARDS, [change('c1', BOB, note('A-1')), apply('c1', { updated: 1, ...DONE })], [wards, count(BOB, 1), count(SALLY, 1)]);
  add('no-ward-a-row-moved-there-by-the-key-granted-the-text-null', ['7.6.2', '7.9'], WARDS, [change('c1', SALLY, { update: [{ ack: 'A-3', ward: null }] }), apply('c1', { updated: 0, refused: 1 })], [wards]);
  add('no-ward-a-row-added-there-by-the-key-granted-the-text-null', ['7.6.2', '7.9'], WARDS, [change('c1', SALLY, { add: [{ ack: 'A-9', ward: null }] }), apply('c1', { added: 0, refused: 1 })], [wards]);
  add('no-ward-a-row-added-there-by-the-key-granted-the-empty-text', ['7.6.2', '7.9'], WARDS, [change('c1', BOB, { add: [{ ack: 'A-9', ward: null }] }), apply('c1', { added: 1, ...DONE })], [wards, count(BOB, 2)]);
  add('no-ward-a-row-moved-to-the-ward-named-null', ['7.6.2', '7.9'], WARDS, [change('c1', BOB, { update: [{ ack: 'A-1', ward: 'null' }] }), apply('c1', { updated: 0, refused: 1 })], [wards]);
});

sequenceGroup('files', 'Stored files (spec 6.8) in a shared file (spec 7.6), carried through the owner\'s changes (spec 11.1, 11.2). The '
  + 'hospital\'s acknowledgements are partitioned by ward, with index.html and img/logo.svg for every key, staff/rota.txt and pay/slip.txt '
  + '(behind the password lock "pay") in the file group "staff", and w1/notes.txt in the partition W1. Bob is granted ward W1 and the files '
  + 'of staff, sally every ward, erin ward W2. A key lists and reads the files it is granted and no others, and appends and updates keep them.', (add) => {
  const PAY = { id: 'pay', password: 'open-pay', iterations: 1000 };
  const UNLOCK = [{ lock: 'pay', password: 'open-pay' }];
  const file = (path, type, text, extra = {}) => ({ path, type, content: { text }, ...extra });
  const FILES = [
    file('index.html', 'text/html', '<!doctype html><h1>Ward board</h1>\n'),
    file('img/logo.svg', 'image/svg+xml', '<svg xmlns="http://www.w3.org/2000/svg"/>', { actions: { save: false } }),
    file('staff/rota.txt', 'text/plain', 'Mon Bob; Tue Sally\n', { groups: ['staff'] }),
    file('w1/notes.txt', 'text/plain', 'W1: isolation in bay 3\n', { groups: ['W1'] }),
    file('pay/slip.txt', 'text/plain', 'net 12345\n', { groups: ['staff'], lock: 'pay' }),
  ];
  const DOCTOR = { key: BOB, rows: ['W1'], files: ['staff'], label: 'Doctor' };
  const MATRON = { key: SALLY, label: 'Matron' }; // every ward (no rows named)
  const CLERK = { key: ERIN, rows: ['W2'], label: 'Clerk' };
  const shared = (grants = [DOCTOR, MATRON, CLERK], files = FILES) => ({
    columns: ACKS.columns, rows: ACKS.rows, key: KEY, locks: [PAY], access: { partitionBy: 'ward', grants }, files,
  });
  // What a key lists (`files`), reads (`read-file`, with a lock opened or not), is refused as not granted (`validation`),
  // and the locks and actions it is told.
  const sees = (key) => ({ open: { key }, do: { op: 'files' } });
  const reads = (key, path, unlock) => ({ open: { key, ...(unlock ? { unlock } : {}) }, do: { op: 'read-file', path } });
  const hidden = (key, path) => ({ open: { key }, do: { op: 'read-file', path }, want: { error: 'validation' } });
  const locksOf = (key) => ({ open: { key }, do: { op: 'locks' } });
  const actionsOf = (key, path) => ({ open: { key }, do: { op: 'actions', path } });
  const AS_WRITTEN = [
    sees(KEY), sees(BOB), sees(SALLY), sees(ERIN),
    reads(BOB, 'index.html'), reads(BOB, 'staff/rota.txt'), reads(BOB, 'w1/notes.txt'),
    reads(SALLY, 'index.html'), reads(SALLY, 'w1/notes.txt'), reads(ERIN, 'index.html'),
    hidden(ERIN, 'staff/rota.txt'), hidden(ERIN, 'w1/notes.txt'), hidden(SALLY, 'staff/rota.txt'),
  ];
  const row = (ward) => ({ update: { insert: [ack('A-4', ward)] } });
  add('as-written', ['6.8'], shared(), [], AS_WRITTEN);
  add('carried-by-an-update', ['6.8', '11.1'], shared(), [row('W1')], AS_WRITTEN);
  add('carried-by-an-append', ['6.8', '11.2'], shared(), [{ append: { insert: [ack('A-4', 'W1')] } }], AS_WRITTEN);
  add('added-by-an-append', ['6.8', '11.2'], shared(), [{ append: { addFiles: [file('staff/new.txt', 'text/plain', 'new rota\n', { groups: ['staff'] })] } }],
    [sees(BOB), reads(BOB, 'staff/new.txt'), hidden(ERIN, 'staff/new.txt')]);
  add('replaced-by-an-append', ['6.8', '11.2'], shared(), [{ append: { addFiles: [file('staff/rota.txt', 'text/plain', 'Mon Sally; Tue Bob (revised)\n', { groups: ['staff'] })] } }],
    [sees(BOB), reads(BOB, 'staff/rota.txt')]);
  add('removed-by-an-append', ['6.8', '11.2'], shared(), [{ append: { removeFiles: ['staff/rota.txt'] } }], [sees(BOB), hidden(BOB, 'staff/rota.txt')]);
  add('added-replaced-and-removed-by-an-update', ['6.8', '11.1'], shared(), [{ update: {
    addFiles: [file('staff/new.txt', 'text/plain', 'added\n', { groups: ['staff'] }), file('staff/rota.txt', 'text/plain', 'replaced\n', { groups: ['staff'] })], removeFiles: ['w1/notes.txt'],
  } }], [sees(BOB), reads(BOB, 'staff/new.txt'), reads(BOB, 'staff/rota.txt'), hidden(SALLY, 'w1/notes.txt')]);
  add('the-first-file-of-a-group', ['6.8', '11.2'], shared([DOCTOR, MATRON, { ...CLERK, files: ['audit'] }]),
    [{ append: { addFiles: [file('audit/log.txt', 'text/plain', 'admitted A-4\n', { groups: ['audit'] })] } }], [sees(ERIN), reads(ERIN, 'audit/log.txt')]);
  add('a-partition-group-before-its-rows', ['6.8', '11.2'], shared(), [{ append: { addFiles: [file('w3/notes.txt', 'text/plain', 'W3 opening\n', { groups: ['W3'] })] } }],
    [hidden(SALLY, 'w3/notes.txt'), reads(KEY, 'w3/notes.txt')]);
  add('a-partition-group-once-it-has-rows', ['6.8', '11.2'], shared(),
    [{ append: { addFiles: [file('w3/notes.txt', 'text/plain', 'W3 opening\n', { groups: ['W3'] })] } }, { append: { insert: [ack('A-4', 'W3')] } }], [reads(SALLY, 'w3/notes.txt')]);
  add('file-groups-widened-by-an-append', ['6.8', '11.2'], shared(), [{ append: { grants: [{ ...CLERK, files: ['staff'] }] } }], [sees(ERIN), reads(ERIN, 'staff/rota.txt')]);
  add('file-groups-narrowed-in-an-append', ['11.2'], shared(), [{ append: { grants: [{ key: ERIN, rows: ['W2'], files: ['staff'] }, { key: BOB, rows: ['W1'] }], expect: { error: 'validation' } } }],
    [sees(BOB), reads(BOB, 'staff/rota.txt')]);
  add('file-groups-narrowed-by-an-update', ['6.8', '11.1'], shared(), [{ update: { grants: [{ key: BOB, rows: ['W1'] }] } }], [sees(BOB), reads(BOB, 'w1/notes.txt'), hidden(BOB, 'staff/rota.txt')]);
  add('actions-kept', ['6.8', '11.1'], shared(), [row('W1'), { append: { insert: [ack('A-5', 'W2')] } }], [actionsOf(BOB, 'img/logo.svg'), actionsOf(SALLY, 'img/logo.svg'), actionsOf(ERIN, 'img/logo.svg')]);
  add('a-locked-file-carried-by-an-update', ['6.8.1', '11.1'], shared(), [row('W1')],
    [locksOf(BOB), { open: { key: BOB }, do: { op: 'read-file', path: 'pay/slip.txt' }, want: { error: 'file-locked' } }, reads(BOB, 'pay/slip.txt', UNLOCK)]);
  add('a-lock-given-a-new-password', ['6.8.1', '11.1'], shared(), [{ update: { locks: [{ id: 'pay', password: 'new-pay' }] } }], [
    { open: { key: BOB, unlock: [{ lock: 'pay', password: 'open-pay' }] }, do: { op: 'read-file', path: 'pay/slip.txt' }, want: { error: 'key' } },
    reads(BOB, 'pay/slip.txt', [{ lock: 'pay', password: 'new-pay' }]),
  ]);
  add('a-locked-file-added-by-an-append', ['6.8.1', '11.2'], shared(), [{ append: { addFiles: [file('pay/second.txt', 'text/plain', 'net 67890\n', { groups: ['staff'], lock: 'pay' })] } }],
    [{ open: { key: BOB }, do: { op: 'read-file', path: 'pay/second.txt' }, want: { error: 'file-locked' } }, reads(BOB, 'pay/second.txt', UNLOCK)]);
});

sequenceGroup('files-with-a-key', 'Stored files (spec 6.8) in a file that is not shared: written with a master key (spec 7.3), a password (7.2) or '
  + 'neither, and given files by an append or an update. The first file makes the keyring\'s file-encryption secret, which the key or '
  + 'password reads; an update that inserts a row keeps the password\'s KDF count, so the password still opens the file (7.2).', (add) => {
  const file = (path, text) => ({ path, type: 'text/plain', content: { text } });
  const TINY = { columns: [{ name: 'id', type: 'int', nullable: false }, { name: 'note', type: 'string' }], rows: [{ id: '1', note: 'a' }, { id: '2', note: 'b' }] };
  const A = file('docs/a.txt', 'first\n');
  const B = file('docs/b.txt', 'second\n');
  const read = (open, path) => ({ open, do: { op: 'read-file', path } });
  add('a-key-file-gets-its-first-file-by-an-append', ['6.8', '7.3', '11.2'], { ...TINY, key: KEY }, [{ append: { addFiles: [A, B] } }],
    [{ open: { key: KEY }, do: { op: 'files' } }, read({ key: KEY }, 'docs/a.txt'), read({ key: KEY }, 'docs/b.txt'), { do: { op: 'files' }, want: { error: 'key' } }]);
  add('a-password-file-gets-its-first-file-by-an-append', ['6.8', '7.2', '7.3', '11.2'], { ...TINY, password: PASSWORD, kdfIterations: KDF }, [{ append: { addFiles: [A, B] } }],
    [{ open: { password: PASSWORD }, do: { op: 'files' } }, read({ password: PASSWORD }, 'docs/a.txt'), read({ password: PASSWORD }, 'docs/b.txt')]);
  add('a-key-file-files-replaced-and-removed', ['6.8', '11.1'], { ...TINY, key: KEY, files: [A, B] },
    [{ update: { addFiles: [file('docs/a.txt', 'replaced\n'), file('docs/c.txt', 'third\n')], removeFiles: ['docs/b.txt'] } }],
    [{ open: { key: KEY }, do: { op: 'files' } }, read({ key: KEY }, 'docs/a.txt'), read({ key: KEY }, 'docs/c.txt'), { open: { key: KEY }, do: { op: 'read-file', path: 'docs/b.txt' }, want: { error: 'validation' } }]);
  add('a-plain-file-gets-files', ['6.8', '11.1', '11.2'], { ...TINY }, [{ append: { addFiles: [A] } }, { update: { addFiles: [B] } }],
    [{ do: { op: 'files' } }, read(undefined, 'docs/a.txt'), read(undefined, 'docs/b.txt')]);
  // `describe` reports the KDF count of a password file (spec 7.2): the update keeps the count it was written with, so
  // the file still opens with its password and `describe` still gives `kdfIterations: 1000` (decision 3a).
  add('a-password-file-updated-keeps-its-iterations', ['7.2', '11.1'], { ...TINY, password: PASSWORD, kdfIterations: KDF }, [{ update: { insert: [{ id: '3', note: 'c' }] } }], [
    { open: { password: PASSWORD }, do: { op: 'describe' }, want: { describe: { encrypted: true, kdfIterations: 1000 } } },
    { open: { password: PASSWORD }, do: { op: 'count' }, want: { count: 3 } },
    { open: { password: 'not the password' }, do: { op: 'describe' }, want: { error: 'key' } },
  ]);
});

sequenceGroup('one-writer', 'A writer that finds another at work (spec 11.2): one writer at a time, kept by a lock file "<file>.lock" beside '
  + 'the file. The runner itself makes the lock file, as another writer on another computer would; then a step is refused, the file left as '
  + 'it was, nothing of a writer\'s own beside it, and the lock file kept with the bytes it was given; once the runner takes the lock file '
  + 'back, the same step is done. Readers are never blocked. The hospital file of the "files" group, and for the last case a file not shared.', (add) => {
  const PAY = { id: 'pay', password: 'open-pay', iterations: 1000 };
  const file = (path, type, text, extra = {}) => ({ path, type, content: { text }, ...extra });
  const FILES = [
    file('index.html', 'text/html', '<!doctype html><h1>Ward board</h1>\n'),
    file('staff/rota.txt', 'text/plain', 'Mon Bob; Tue Sally\n', { groups: ['staff'] }),
    file('w1/notes.txt', 'text/plain', 'W1: isolation in bay 3\n', { groups: ['W1'] }),
  ];
  const GRANTS = [{ key: BOB, rows: ['W1'], files: ['staff'] }, { key: SALLY }, { key: ERIN, rows: ['W2'] }];
  const shared = () => ({
    columns: ACKS.columns, rows: ACKS.rows, key: KEY, locks: [PAY], files: FILES,
    access: { partitionBy: 'ward', grants: GRANTS }, edit: { key: ['ack'], columns: ['ackNote'] },
  });
  // A `hold` step: the runner makes `<file>.lock` with this text, as another writer would. `release`: it takes the lock
  // file back (it must be there still, holding the bytes `hold` gave it). A step's `refused: another-writer` passes on
  // any error, the file byte for byte as before and the lock file kept (decision 2).
  const hold = (text = 'another writer is changing this file\n') => ({ hold: { text } });
  const release = { release: {} };
  const insert = { insert: [ack('A-4', 'W1')] };
  const refused = { refused: 'another-writer' };

  add('an-append-finds-another-writer', ['11.2'], shared(),
    [hold(), { append: { ...insert, expect: refused } }, release, { append: insert }], [count(KEY, 4)]);
  add('an-update-finds-another-writer', ['11.1', '11.2'], shared(),
    [hold(), { update: { ...insert, expect: refused } }, release, { update: insert }], [count(KEY, 4)]);
  add('applying-a-change-file-finds-another-writer', ['7.9', '11.2'], shared(), [
    hold(), { change: { id: 'c1', key: BOB, update: [{ ack: 'A-1', ackNote: 'seen' }] } },
    { apply: { change: 'c1', expect: refused } }, release, { apply: { change: 'c1', want: { updated: 1 } } },
  ], [as(KEY, { op: 'rows', select: ['ack', 'ackNote'] }), count(KEY, 3)]);
  add('readers-are-not-blocked', ['11.2'], shared(), [hold()],
    [as(KEY, { op: 'rows' }), count(BOB, 2), as(SALLY, { op: 'access' }), { open: { key: BOB }, do: { op: 'files' } }]);
  add('a-refused-append-leaves-no-lock', ['11.2'], shared(),
    [{ append: { grants: [{ key: SALLY, rows: ['W1'] }], expect: { error: 'validation' } } }, { append: insert }], [count(KEY, 4)]);
  add('a-refused-update-leaves-no-lock', ['11', '11.2'], shared(),
    [{ update: { insert: [{ ward: 'W1', result: 'x' }], expect: { error: 'validation' } } }, { update: insert }], [count(KEY, 4)]);
  add('a-lock-file-with-text-in-it', ['11.2'], shared(),
    [hold('another writer, on another computer'), { append: { ...insert, expect: refused } }, release], [count(KEY, 3)]);
  add('a-file-that-is-not-shared', ['11.2'], { columns: ACKS.columns, rows: ACKS.rows, key: KEY },
    [hold(), { append: { ...insert, expect: refused } }, release, { append: insert }], [count(KEY, 4)]);
});

// A `write` case's checks are what this library reads from the file it wrote; a refused case, the error.
const writeDir = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-conformance-write-'));
try {
  for (const g of writeGroups) {
    const cases = g.cases.map(({ id, spec, write: given, steps, checks }) => {
      const file = path.join(writeDir, writtenName(id));
      // An `apply` step may say what it must give (`want`, in part): what this library gave becomes its `expect`.
      const applied = [];
      const plain = steps?.map((step) => (step.apply ? { apply: { ...step.apply, want: undefined } } : step));
      const written = writeCase({ id, write: given, steps: plain }, file, applied);
      if (steps) {
        assert.deepEqual(written, {}, `${id}: refused`);
        const done = steps.map((step) => {
          if (!step.apply) return step;
          const { want, expect: refusal, ...rest } = step.apply;
          const got = applied.shift();
          // A refusal kept verbatim (`refused: another-writer`, a lock another writer holds): the library's error is
          // discarded and the case's own expect is baked. Otherwise the baked expect is what the library did, checked against `want`.
          if (refusal !== undefined) return { apply: { ...rest, expect: refusal } };
          assert.deepEqual(Object.fromEntries(Object.keys(want).map((name) => [name, got[name]])), want, `${id}: applying ${rest.change} gave ${JSON.stringify(got)}`);
          return { apply: { ...rest, expect: got } };
        });
        return {
          id, spec, write: given, steps: done,
          checks: checks.map(({ open, do: action, want }) => {
            const expect = run({ file, open, do: action });
            // A description is compared by the members a case gives: here only those the check asks for.
            if (want?.describe && expect.describe) expect.describe = Object.fromEntries(Object.keys(want.describe).map((name) => [name, expect.describe[name]]));
            if (want !== undefined) assert.deepEqual(expect, want, `${id}: ${JSON.stringify(open)} ${JSON.stringify(action)}`);
            return { ...(open ? { open } : {}), do: action, expect };
          }),
        };
      }
      if (checks === 'refused') {
        assert.deepEqual(written, { error: 'validation' }, `${id}: not refused`);
        return { id, spec, write: given, expect: written };
      }
      assert.deepEqual(written, {}, `${id}: refused`);
      return {
        id, spec, write: given,
        checks: checks.map(({ open, table, do: action, want }) => {
          const expect = run({ file, open, table, do: action });
          // A check that says what it must give (`want`): a key or password that opens, or one that does not (`{ error: 'key' }`).
          if (want?.describe && expect.describe) expect.describe = Object.fromEntries(Object.keys(want.describe).map((name) => [name, expect.describe[name]]));
          if (want !== undefined) {
            assert.deepEqual(expect, want, `${id}: ${JSON.stringify(open)} ${JSON.stringify(action)}`);
          } else {
            assert.ok(!expect.error, `${id}: ${JSON.stringify(action)} gives ${expect.error}`);
            // Rows read back whole that are the rows written: named as they were given.
            const source = given.tables ? given.tables.find((t) => t.name === table) : given;
            const plainRows = action.op === 'rows' && Object.keys(action).length === 1;
            if (plainRows && source?.rows?.$ref && JSON.stringify(expect.rows) === JSON.stringify(resolve(source.rows))) expect.rows = source.rows;
          }
          return { ...(open ? { open } : {}), ...(table === undefined ? {} : { table }), do: action, expect };
        }),
      };
    });
    files.set(`cases/${g.level}/${g.name}.json`, { level: g.level, about: g.about, cases });
  }
} finally {
  fs.rmSync(writeDir, { recursive: true, force: true });
}
for (const [name, rows] of sets) files.set(`rows/${name}.json`, rows);

/** One case, or one row, per line: small files that still show what changed in a diff. */
function text(value) {
  if (Array.isArray(value)) return `[\n${value.map((v) => JSON.stringify(v)).join(',\n')}\n]\n`;
  const { cases, ...head } = value;
  const lines = cases.map((c) => `    ${JSON.stringify(c)}`).join(',\n');
  return `${JSON.stringify(head, null, 2).replace(/\n}$/, '')},\n  "cases": [\n${lines}\n  ]\n}\n`;
}

let changed = tokensChanged;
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
// Every case file must match case.schema.json, so the schema never lags the cases it describes (issue #574).
const schema = JSON.parse(fs.readFileSync(path.join(SUITE, 'case.schema.json'), 'utf8'));
const validateCase = new Ajv2020({ allErrors: true, strict: false }).compile(schema);
let invalid = 0;
for (const [name, value] of files) {
  if (!name.startsWith('cases/') || validateCase(value)) continue;
  invalid++;
  console.error(`schema: spec/conformance/${name} does not match case.schema.json`);
  for (const e of validateCase.errors) console.error(`  ${e.instancePath || '/'} ${e.message}`);
}

const total = [...groups, ...writeGroups].reduce((n, g) => n + g.cases.length, 0);
console.log(`${total} cases in ${groups.length + writeGroups.length} files, ${sets.size} row sets; ${changed} file(s) ${check ? 'differ' : 'written or removed'}${invalid ? `; ${invalid} not matching case.schema.json` : ''}`);
if (invalid || (check && changed)) process.exit(1);
