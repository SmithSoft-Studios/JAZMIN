// Runs the cases of the conformance suite (spec/conformance) with this library. conformance.test.js compares each
// result with the case's `expect`; scripts/make-conformance.mjs uses the same code to write what this library gives.
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  JazminAccessExpiredError, JazminAccessKey, JazminError, JazminFileLockedError, JazminFormatError, JazminKey, JazminKeyError,
  JazminSubmissionRejectedError, JazminUnlockRequiredError, JazminValidationError, append, applyChanges, maskedView, open, toJSON, toXML, update, write,
  writeChanges,
} from '../src/index.js';
import { verifyPublisher } from '../src/publisher.js'; // the one that takes the roots to trust: the public one has them built in

export const SPEC = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../spec');
export const SUITE = path.join(SPEC, 'conformance');
export const FIXTURES = path.join(SPEC, 'fixtures');

/** Every case file of the suite: `{ path, level, about, cases }`, by path. */
export function loadSuite(dir = path.join(SUITE, 'cases')) {
  const out = [];
  for (const level of fs.readdirSync(dir).sort()) {
    const folder = path.join(dir, level);
    if (!fs.statSync(folder).isDirectory()) continue;
    for (const name of fs.readdirSync(folder).filter((f) => f.endsWith('.json')).sort()) {
      out.push({ path: `${level}/${name}`, ...JSON.parse(fs.readFileSync(path.join(folder, name), 'utf8')) });
    }
  }
  return out;
}

const documents = new Map();

/** The value a `{ "$ref": "fixtures/keys.json#/key" }` names: a file under spec/, and a JSON Pointer into it. */
export function resolve(value) {
  if (!value || typeof value !== 'object' || Array.isArray(value) || typeof value.$ref !== 'string') return value;
  const [file, pointer = ''] = value.$ref.split('#');
  if (!documents.has(file)) documents.set(file, JSON.parse(fs.readFileSync(path.join(SPEC, file), 'utf8')));
  let at = documents.get(file);
  for (const part of pointer.split('/').slice(1)) {
    at = at?.[part.replaceAll('~1', '/').replaceAll('~0', '~')];
    if (at === undefined) throw new Error(`${value.$ref}: nothing at ${part}`);
  }
  return at;
}

/** A value in the form cases use (spec/conformance/README.md, "Values"). */
export function canonical(column, value) {
  if (value === null || value === undefined) return null;
  switch (column.type) {
    case 'int': return String(value);
    case 'float': return Number.isFinite(value) ? value : String(value);
    case 'datetime': return value.toISOString();
    case 'binary': return Buffer.from(value).toString('base64');
    case 'list': return value.map((item) => canonical(column.item, item));
    case 'object': return Object.fromEntries(column.fields.map((f) => [f.name, canonical(f, value[f.name])]));
    default: return value; // bool, string, decimal (its text), json
  }
}

const rowOf = (columns, row) => Object.fromEntries(columns.filter((c) => c.name in row).map((c) => [c.name, canonical(c, row[c.name])]));

function columnOf(c) {
  const out = { name: c.name, type: c.type, nullable: c.nullable };
  if (c.item) out.item = columnOf(c.item);
  if (c.fields) out.fields = c.fields.map(columnOf);
  return out;
}

function describe(reader) {
  return {
    tables: reader.tables,
    table: reader.table,
    columns: reader.columns.map(columnOf),
    indexes: reader.indexes.map((i) => `${i.column}:${i.kind}`).sort(),
    sortedBy: reader.sortedBy ?? [],
    // The whole order, only when a key compares text another way (spec 6.7).
    ...(reader.sort ? { sort: reader.sort.map((k) => ({ column: k.column, nocase: !!k.nocase, natural: !!k.natural })) } : {}),
    rowCount: reader.rowCount,
    metadata: reader.metadata,
    readerFeatures: [...reader.readerFeatures].sort(),
    writerFeatures: [...reader.writerFeatures].sort(),
    encrypted: reader.encrypted,
    // The PBKDF2 rounds of a password file (spec 7.2); left out for any other file.
    ...(reader.kdfIterations == null ? {} : { kdfIterations: reader.kdfIterations }),
  };
}

const KINDS = [ // the most specific class first
  [JazminAccessExpiredError, 'access-expired'], [JazminUnlockRequiredError, 'unlock-required'], [JazminFileLockedError, 'file-locked'],
  [JazminSubmissionRejectedError, 'submission-rejected'], [JazminFormatError, 'format'], [JazminKeyError, 'key'], [JazminValidationError, 'validation'],
];

/** The kind of a library error, as cases name it; any other error is passed on (a case never expects one). */
export function errorKind(error) {
  if (!(error instanceof JazminError)) throw error;
  return KINDS.find(([type]) => error instanceof type)?.[1] ?? 'other';
}

function openOptions(given = {}) {
  const options = {};
  const key = resolve(given.key);
  if (key !== undefined) options.key = key.startsWith('jza1-') ? JazminAccessKey.parse(key) : JazminKey.parse(key);
  if (given.password !== undefined) options.password = resolve(given.password);
  if (given.unlockToken !== undefined) options.unlockToken = resolve(given.unlockToken);
  if (given.now !== undefined) options.now = given.now; // the time the reader takes as the current time (spec 7.7)
  if (given.asOf !== undefined) options.asOf = given.asOf; // open the file as of an earlier version (spec 11.3)
  // A key that expires keeps a record of when it was last used (spec 7.7). The suite reads files only: it keeps none.
  options.accessState = false;
  return options;
}

/**
 * JSON text in the form cases compare (README, "The text of a shape"): no whitespace between tokens, every string
 * written one way (as JSON.stringify writes it), and everything else, numbers above all, as it was written.
 */
/**
 * XML text in the form cases compare (README, "The XML of a shape"): the declaration and the whitespace between
 * elements are dropped, an empty element is a start tag and an end tag, and text and attribute values are written
 * with `&`, `<`, `>` and `"` escaped and no other character reference.
 */
export function comparableXml(text) {
  const named = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" };
  const decode = (s) => s.replace(/&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);/g,
    (_, e) => (e[0] !== '#' ? named[e] : String.fromCodePoint(e[1] === 'x' ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10))));
  const escape = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
  // The text as an XML reader gives it (XML 1.0, 2.11 and 3.3.3): a line end as written is a line feed, and in an
  // attribute's value a tab and a line end as written are each a space. A character reference is not text as
  // written: a carriage return that is to come back is written as one.
  const encode = (s) => escape(decode(s.replace(/\r\n?/g, '\n')));
  const encodeAttribute = (s) => escape(decode(s.replace(/\r\n|[\t\r\n]/g, ' ')));
  let out = '';
  for (const token of text.match(/<\?[^>]*\?>|<[^>"]*(?:"[^"]*"[^>"]*)*>|[^<]+/g) ?? []) {
    if (token.startsWith('<?')) continue;
    if (token[0] !== '<') {
      if (!/^[ \t\r\n]*$/.test(token)) out += encode(token);
    } else if (token[1] === '/') {
      out += `</${token.slice(2, -1).trim()}>`;
    } else {
      const empty = token.endsWith('/>');
      const inner = token.slice(1, empty ? -2 : -1);
      const name = inner.match(/^[^ \t\r\n]+/)[0];
      const attributes = [...inner.matchAll(/[ \t\r\n]([^ \t\r\n=]+)[ \t\r\n]*=[ \t\r\n]*"([^"]*)"/g)].map(([, n, v]) => ` ${n}="${encodeAttribute(v)}"`).join('');
      out += `<${name}${attributes}>${empty ? `</${name}>` : ''}`;
    }
  }
  return out;
}

export function comparableJson(text) {
  return text.replace(/"(?:[^"\\]|\\.)*"|\s+/g, (token) => (token[0] === '"' ? JSON.stringify(JSON.parse(token)) : ''));
}

const queryOptions = ({ select, offset, limit, reverse }) => Object.fromEntries(Object.entries({ select, offset, limit, reverse }).filter(([, v]) => v !== undefined));

function perform(reader, action) {
  const columns = reader.columns;
  switch (action.op) {
    case 'open': return {};
    case 'describe': return { describe: describe(reader) };
    case 'rows': return { rows: [...reader.rows(queryOptions(action))].map((r) => rowOf(columns, r)) };
    case 'find': return { rows: [...reader.find(action.filter, queryOptions(action))].map((r) => rowOf(columns, r)) };
    case 'count': return { count: reader.count(action.filter ?? null) };
    case 'get': return { row: rowOf(columns, reader.get(action.row)) };
    case 'verify': return { verify: { checkedBy: reader.verify().checkedBy } };
    // The file's versions, newest first (spec 11.3). writtenAt is left out: it is a real time that differs per fixture
    // and is a number here but a string through the C interface, so the cases compare only version, note and rows.
    case 'versions': return { versions: reader.versions().map((v) => ({ version: v.version, note: v.note ?? null, rows: v.rows.map((t) => ({ table: t.table, rows: t.rows })) })) };
    case 'files': {
      const files = reader.files.map((f) => ({ path: f.path, type: f.type, size: f.size, sha256: f.sha256, ...(f.lock ? { lock: f.lock.id } : {}) }));
      return { files: files.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0)) };
    }
    case 'shapes': {
      // The groups a shape is for are the owner's to read, and are not part of this level.
      return { shapes: reader.shapes.map(({ name, description, default: first, table, shape }) => ({
        name, ...(description === undefined ? {} : { description }), ...(first ? { default: true } : {}), ...(table === undefined ? {} : { table }), shape,
      })) };
    }
    case 'access': {
      // Who the file is shared with (spec 7.6.5), without any key. The partitions in the order of their names as
      // text; a time as text.
      const info = reader.access;
      if (!info) return { access: null };
      const names = [...info.visiblePartitions].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
      return { access: JSON.parse(JSON.stringify({ ...info, visiblePartitions: names })) };
    }
    case 'locks': return { locks: reader.locks.map(({ id, kind, unlocked, keyService }) => ({ id, kind, unlocked, ...(keyService === undefined ? {} : { keyService }) })) };
    case 'masked': {
      // How the owner masked a column (its rule, its rows) is the owner's to read, and is not part of this level.
      const lockOf = ({ id, kind, unlocked, keyService }) => ({ id, kind, unlocked, ...(keyService === undefined ? {} : { keyService }) });
      return { masked: reader.masked.map(({ column, type, group, lock, shown, unmasked, at }) => ({
        column, type, group, lock: lockOf(lock), ...(shown === undefined ? {} : { shown }), ...(unmasked === undefined ? {} : { unmasked }), at,
      })) };
    }
    case 'merged': {
      // Each masked column as one column (spec 7.6.8), as exports give it; a table with none, as it is.
      const { select, ...paging } = queryOptions(action);
      const view = maskedView(reader, select ?? null, action.reveal ?? true);
      const named = (name) => columns.find((c) => c.name === name) ?? { name }; // one the table does not have: find() refuses it
      const shown = view ? view.columns : select ? select.map(named) : columns;
      const rows = [...reader.find(action.filter, { ...paging, ...(view ? (view.select ? { select: view.select } : {}) : select ? { select } : {}) })];
      return { merged: { columns: shown.map((c) => ({ name: c.name, type: c.type })), rows: rows.map((r) => rowOf(shown, view ? view.row(r) : r)) } };
    }
    case 'package': return { package: reader.package ?? null };
    case 'shape': {
      const options = Object.fromEntries(Object.entries({ shape: action.shape, filter: action.filter, pretty: action.pretty }).filter(([, v]) => v !== undefined));
      if (action.format === 'xml') return { xml: comparableXml(toXML(reader, { ...options, ...(action.root === undefined ? {} : { root: action.root }) })) };
      return { json: comparableJson(toJSON(reader, options)) };
    }
    case 'actions': {
      const file = reader.files.find((f) => f.path === action.path);
      if (!file) throw new JazminValidationError(`No file '${action.path}' is visible with this key`);
      return { actions: file.actions ?? {} };
    }
    case 'read-file': {
      // What was read, not what the file says of it: the bytes' own length and SHA-256.
      const bytes = reader.readFile(action.path);
      return { file: { size: bytes.length, sha256: crypto.createHash('sha256').update(bytes).digest('hex') } };
    }
    case 'read-file-range': return { bytes: Buffer.from(reader.readFileRange(action.path, action.start, action.end)).toString('base64') };
    case 'send': {
      // A change file made with this key (spec 7.9): `{}` when the key may send these changes, else the refusal.
      changeFile(reader, action);
      return {};
    }
    case 'read-all': {
      // Everything a reader can be asked of a file: each table's description and rows, then the whole-file check.
      for (const name of reader.tables) {
        const table = reader.tables.length > 1 ? reader.openTable(name) : reader;
        describe(table);
        for (const row of table.rows()) rowOf(table.columns, row);
      }
      reader.verify();
      return {};
    }
    default: throw new Error(`Unknown op ${action.op}`);
  }
}

/** The change file (its bytes) that `reader`'s key makes of the rows `given` updates, adds and deletes (spec 7.9). */
function changeFile(reader, given) {
  const rows = (list = []) => list.map((row) => Object.fromEntries(Object.entries(row).map(([name, value]) => {
    const column = reader.columns.find((c) => c.name === name);
    return [name, column ? native(column, value) : value];
  })));
  return writeChanges(reader, { update: rows(given.update), add: rows(given.add), delete: rows(given.delete) });
}

/**
 * `verify-publisher` (README, "Publisher signatures"): the file is not opened as a reader. The case gives all that a
 * reader holds: the roots it trusts, the arc of the certifier's identifiers, the time, a revocation list, an online
 * status answer, and in `open` the file's key or password, which only reads the facts.
 */
function publisher(testCase) {
  const { roots, arc, at, revocationList, statusAnswer } = testCase.do;
  const text = (file) => fs.readFileSync(path.join(SPEC, file), 'utf8').trim();
  const options = {};
  if (testCase.open?.key !== undefined) options.key = resolve(testCase.open.key);
  if (testCase.open?.password !== undefined) options.password = resolve(testCase.open.password);
  if (revocationList !== undefined) options.revocationList = text(revocationList);
  if (statusAnswer !== undefined) options.statusAnswer = { answer: text(statusAnswer.file), nonce: statusAnswer.nonce };
  const trust = { roots: roots.map((file) => fs.readFileSync(path.join(SPEC, file))), arc, at: new Date(at) };
  const r = verifyPublisher(path.join(FIXTURES, testCase.file), options, trust);
  const time = (value) => (value === null ? null : new Date(value).toISOString()); // the library gives times as text
  const who = ({ name, organization, registration, country, domain, kind }) => ({ name, organization, registration, country, domain, kind });
  return { publisher: {
    status: r.status, reason: r.reason, ...who(r), code: r.code, documentKind: r.documentKind, credential: r.credential,
    signedAt: time(r.signedAt), timestamp: time(r.timestamp), cosigners: r.cosigners.map(who), facts: r.facts, factsNeedKey: r.factsNeedKey,
    statusAnswer: r.statusAnswer && { status: r.statusAnswer.status, from: time(r.statusAnswer.from) }, checkedAt: time(r.checkedAt),
  } };
}

/** What this library gives for a case: its result in the form of `expect`, or `{ error: kind }`. */
export function run(testCase) {
  let reader;
  try {
    if (testCase.do.op === 'verify-publisher') return publisher(testCase);
    // A fixture, or a file a `write` case wrote, by its full path.
    reader = open(path.resolve(FIXTURES, testCase.file), openOptions(testCase.open));
    // Locks of stored files (spec 6.8.1) are opened once the file is, in the order given.
    for (const { lock, password, unlockToken } of testCase.open?.unlock ?? []) {
      reader.unlock(lock, { ...(password === undefined ? {} : { password: resolve(password) }), ...(unlockToken === undefined ? {} : { unlockToken: resolve(unlockToken) }) });
    }
    const table = testCase.table === undefined ? reader : reader.openTable(testCase.table);
    return perform(table, testCase.do);
  } catch (error) {
    return { error: errorKind(error) };
  } finally {
    reader?.close();
  }
}

/** A value in the form cases use, as this library takes it to write: the inverse of canonical(). */
export function native(column, value) {
  if (value === null || value === undefined) return null;
  switch (column.type) {
    case 'int': {
      const n = BigInt(value);
      return Number.isSafeInteger(Number(n)) ? Number(n) : n;
    }
    case 'float': return typeof value === 'string' ? Number(value) : value;
    case 'datetime': return new Date(value);
    case 'binary': return Buffer.from(value, 'base64');
    case 'list': return value.map((item) => native(column.item, item));
    case 'object': return Object.fromEntries(column.fields.map((f) => [f.name, native(f, value[f.name])]));
    default: return value; // bool, string, decimal (its text), json
  }
}

/** The name of the file a `write` case is written to: its id, with each / as --. */
export const writtenName = (id) => `${id.replaceAll('/', '--')}.jzm`;

/** A stored file's bytes (spec 6.8): its text as UTF-8, its base64, or a unit repeated to `size` bytes. */
function storedBytes(content) {
  if ('text' in content) return Buffer.from(content.text, 'utf8');
  if ('base64' in content) return Buffer.from(content.base64, 'base64');
  const unit = Buffer.from(content.repeat, 'base64');
  const out = Buffer.alloc(content.size);
  for (let i = 0; i < out.length; i++) out[i] = unit[i % unit.length];
  return out;
}

/** A stored file as the writer takes it: its path and bytes, with its type, groups, actions and lock as the case gives them. */
const storedFile = ({ path, type, content, groups, actions, lock }) => ({
  path, content: storedBytes(content),
  ...(type === undefined ? {} : { type }), ...(groups === undefined ? {} : { groups }),
  ...(actions === undefined ? {} : { actions }), ...(lock === undefined ? {} : { lock }),
});

/**
 * Writes a `write` case (spec/conformance/README.md, "Writing") to `target` with this library: `{}` when it was
 * written, or `{ error: kind }` when the writer refused it. What each `apply` step gave is added to `applied`, and is
 * compared with the step's `expect` when it has one.
 */
export function writeCase(testCase, target, applied = []) {
  const given = testCase.write;
  const tables = (given.tables ?? [{ name: '', columns: given.columns, rows: given.rows, sortedBy: given.sortedBy }]).map((t) => {
    const columns = resolve(t.columns);
    return { name: t.name, columns, sortedBy: t.sortedBy, rows: resolve(t.rows).map((row) => Object.fromEntries(columns.filter((c) => c.name in row).map((c) => [c.name, native(c, row[c.name])]))) };
  });
  // A shared file (README, "Sequences"): its owner key, its grants, and what its document lets keys send back.
  const key = given.key === undefined ? undefined : JazminKey.parse(resolve(given.key));
  // The password a non-shared file was written with: a step opens and rewrites the file with it, keeping its KDF count.
  const password = given.password === undefined ? undefined : resolve(given.password);
  const grantOf = ({ key: accessKey, rows = '*', columns = '*', files, label, expires, edit }) => ({
    key: JazminAccessKey.parse(resolve(accessKey)), rows, columns, ...(files === undefined ? {} : { files }), ...(label === undefined ? {} : { label }), ...(expires === undefined ? {} : { expires }),
    ...(edit === undefined ? {} : { edit: Object.keys(edit).length ? edit : null }), // {}: no limit
  });
  // The stored files a step adds or replaces (spec 6.8), the paths it removes, and the locks it adds, changes or removes
  // (6.8.1), as append() and update() take them: a lock as a map of its id to { password, iterations } (null removes it).
  const stepFiles = (s) => ({
    ...(s.addFiles ? { addFiles: s.addFiles.map(storedFile) } : {}),
    ...(s.removeFiles ? { removeFiles: s.removeFiles } : {}),
    ...(s.locks ? { locks: Object.fromEntries(s.locks.map(({ id, ...lock }) => [id, Object.keys(lock).length ? lock : null])) } : {}),
  });
  const settings = (edit) => (edit ? { edit } : {});
  const access = given.access && { ...given.access, grants: given.access.grants.map(grantOf) };
  const options = Object.fromEntries(Object.entries({
    chunkRows: given.chunkRows, codec: given.codec, metadata: resolve(given.metadata), key, access, package: given.edit && settings(given.edit),
    // A file written with a password, and the KDF count it is written with (spec 7.3): resolved from the fixtures or given.
    password: given.password === undefined ? undefined : resolve(given.password),
    kdfIterations: given.kdfIterations === undefined ? undefined : resolve(given.kdfIterations),
    // Files stored in the document (spec 6.8): each given as text, base64 or a repeated unit, with its type, groups, actions and lock.
    files: given.files && given.files.map(storedFile),
    // The locks of masked columns (README, "Sequences"); a column's own `mask` goes to the writer as the case gives it.
    locks: given.locks && Object.fromEntries(given.locks.map(({ id, ...lock }) => [id, lock])),
  }).filter(([, v]) => v !== undefined));
  const rowsOf = (columns, rows) => resolve(rows).map((row) => Object.fromEntries(columns.filter((c) => c.name in row).map((c) => [c.name, native(c, row[c.name])])));
  // A stale lock from an earlier run of the same case (a `hold` with no `release`, e.g. readers-are-not-blocked): the
  // runner owns the file, so it clears its own leftover before writing the file afresh.
  fs.rmSync(`${target}.lock`, { force: true });
  try {
    if (given.tables) {
      const declared = tables.map(({ name, columns, sortedBy }) => ({ name, columns, ...(sortedBy ? { sortedBy } : {}) }));
      write(target, Object.fromEntries(tables.map((t) => [t.name, t.rows])), { ...options, tables: declared });
    } else {
      const [{ columns, sortedBy, rows }] = tables;
      write(target, rows, { ...options, columns, ...(sortedBy ? { sortedBy } : {}) });
    }
    // The steps of a `sequences` case, one after another, each by the file's owner.
    const changeFiles = new Map();
    let held = null; // the UTF-8 a `hold` step wrote into `<target>.lock`, as another writer would; null when none
    const lockPath = `${target}.lock`;
    // A step the writer must refuse leaves the file as it was and nothing of its own beside it (spec 11, 11.2): the
    // bytes unchanged, no half-written `.tmp`, and a lock file only if a `hold` made it, holding the bytes given it.
    const refusalKept = (before, label) => {
      assert.ok(before.equals(fs.readFileSync(target)), `${testCase.id}: ${label} changed the file`);
      const base = path.basename(target);
      const stray = fs.readdirSync(path.dirname(target)).filter((n) => n !== base && n !== `${base}.lock` && n.startsWith(base));
      assert.deepEqual(stray, [], `${testCase.id}: ${label} left ${stray.join(', ')} beside the file`);
      if (held === null) assert.ok(!fs.existsSync(lockPath), `${testCase.id}: ${label} left a lock file`);
      else assert.equal(fs.readFileSync(lockPath, 'utf8'), held, `${testCase.id}: ${label} changed the lock file`);
    };
    // `{ refused: 'another-writer' }`: a `hold` is in force and any error passes (decision 2). `{ error: <kind> }`:
    // that kind. Either way the file is kept, and a held lock with its bytes.
    const judgeRefusal = (expect, error, before, label) => {
      if (expect.refused === 'another-writer') assert.ok(error, `${testCase.id}: ${label} was not refused`);
      else assert.deepEqual({ error: errorKind(error) }, expect, `${testCase.id}: ${label} refused`);
      refusalKept(before, label);
    };
    for (const step of testCase.steps ?? []) {
      const [[kind, s]] = Object.entries(step);
      if (kind === 'hold') {
        // The runner itself makes `<target>.lock`, failing if it is there, as another writer on another computer would.
        fs.writeFileSync(lockPath, s.text, { flag: 'wx' });
        held = s.text;
        continue;
      }
      if (kind === 'release') {
        // The runner takes its own lock file back; it must still be there with the bytes it wrote (no library touched it).
        assert.equal(fs.readFileSync(lockPath, 'utf8'), held, `${testCase.id}: the lock file changed before release`);
        fs.rmSync(lockPath);
        held = null;
        continue;
      }
      if (kind === 'change') {
        // A change file made with a key, from the file as it is now. It is kept until a later step applies it.
        const reader = open(target, openOptions({ key: s.key }));
        try {
          changeFiles.set(s.id, changeFile(reader, s));
        } finally {
          reader.close();
        }
        continue;
      }
      if (kind === 'apply') {
        // The owner applies a change file made earlier: what was done, or the refusal, and the steps go on. A lock
        // another writer holds refuses it too (`refused: 'another-writer'`); making the change file only reads.
        const refusedAnother = s.expect?.refused === 'another-writer';
        const before = s.expect ? fs.readFileSync(target) : null;
        let got;
        try {
          const r = applyChanges(target, changeFiles.get(s.change), { key, ...(s.overwrite ? { overwrite: true } : {}) });
          got = { updated: r.updated, added: r.added, deleted: r.deleted, conflicts: r.conflicts.length, refused: r.refused.length };
        } catch (error) {
          got = { error: errorKind(error) };
        }
        applied.push(got);
        if (refusedAnother) {
          assert.ok('error' in got, `${testCase.id}: applying ${s.change} was not refused`);
          refusalKept(before, `applying ${s.change}`);
        } else if (s.expect) assert.deepEqual(got, s.expect, `${testCase.id}: applying ${s.change}`);
        continue;
      }
      const changes = {
        ...(key ? { key } : {}), ...(password === undefined ? {} : { password }),
        ...(s.insert ? { insert: rowsOf(tables[0].columns, s.insert) } : {}), ...(s.grants ? { grant: s.grants.map(grantOf) } : {}),
        ...stepFiles(s),
      };
      const before = s.expect ? fs.readFileSync(target) : null;
      try {
        if (kind === 'append') append(target, changes);
        else {
          update(target, {
            ...changes, ...(s.delete ? { delete: s.delete } : {}), ...(s.revoke ? { revoke: s.revoke.map((k) => JazminAccessKey.parse(resolve(k))) } : {}),
            ...('edit' in s ? { package: settings(s.edit) } : {}), ...(s.masks ? { masks: s.masks } : {}),
          });
        }
      } catch (error) {
        // A step the writer must refuse (narrowing file groups by an append, a lock file another writer holds): the
        // step gives its `expect`, and the file is left as it was (the library changes nothing on a refusal). An
        // error with no `expect` is a fault that stops the case.
        if (!s.expect) throw error;
        judgeRefusal(s.expect, error, before, kind);
        continue;
      }
      if (s.expect) assert.fail(`${testCase.id}: ${kind} was not refused, expected ${JSON.stringify(s.expect)}`);
    }
    return {};
  } catch (error) {
    fs.rmSync(target, { force: true });
    return { error: errorKind(error) };
  }
}

/** A case's `expect` with its references resolved, for comparing with run(). */
export function expected(testCase) {
  const out = { ...testCase.expect };
  if ('rows' in out) out.rows = resolve(out.rows);
  return out;
}
