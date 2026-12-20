// Editable documents (docs/design/editable-documents.md): package.edit checked by writers; change files made from an
// open file (writeChanges) and applied to it (applyChanges): changes, additions and deletions, typed values; rows
// changed since the sender's copy held as conflicts unless overwritten; a shared file's senders limited to their
// grant's rows and columns, found by their submission key.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { JazminKey, JazminWriter, applyChanges, compact, open, update, write, writeChanges } from '../src/index.js';
import '../browser/jazmin-browser.js';

const { JazminBrowser } = globalThis;

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-changes-'));
const doc = { path: 'index.html', content: '<p>claims</p>' };
const columns = [
  { name: 'claim', type: 'string', nullable: false },
  { name: 'region', type: 'string', nullable: false },
  { name: 'status', type: 'string' },
  { name: 'amount', type: 'decimal' },
  { name: 'due', type: 'datetime' },
  { name: 'note', type: 'string' },
  { name: 'internal', type: 'string' },
];
const claims = [
  { claim: 'C-1', region: 'A', status: 'open', amount: '100.50', due: new Date(Date.UTC(2026, 9, 1)), note: null, internal: 'x' },
  { claim: 'C-2', region: 'A', status: 'open', amount: '20.00', due: null, note: 'call back', internal: 'y' },
  { claim: 'C-3', region: 'B', status: 'closed', amount: '7.25', due: null, note: null, internal: 'z' },
];
const EDIT = { key: ['claim'], columns: ['region', 'status', 'amount', 'due', 'note'], add: true, delete: true };
const rowsOf = (file, options) => {
  const r = open(file, options);
  try {
    return Object.fromEntries([...r.rows()].map((row) => [row.claim, row]));
  } finally {
    r.close();
  }
};

test('package.edit: checked by writers against the table, read back as written', () => {
  const withEdit = (edit, cols = columns) => write(null, claims, { columns: cols, files: [doc], package: { entry: 'index.html', edit } });
  assert.deepEqual(open(withEdit(EDIT)).package.edit, EDIT);
  assert.deepEqual(open(withEdit({ key: ['claim'], columns: ['note'] })).package.edit, { key: ['claim'], columns: ['note'] });
  assert.throws(() => withEdit({ ...EDIT, keys: ['claim'] }), /package\.edit: unknown setting 'keys'/);
  assert.throws(() => withEdit({ key: [], columns: ['note'] }), /give the column \(or columns\) that identify a row/);
  assert.throws(() => withEdit({ key: ['claim'], columns: ['claim'] }), /'claim' is a key column/);
  assert.throws(() => withEdit({ key: ['claim'] }), /allows nothing/);
  assert.throws(() => withEdit({ key: ['nope'], columns: ['note'] }), /package\.edit\.key: no column 'nope'/);
  assert.throws(() => withEdit({ key: ['claim'], columns: ['nope'] }), /package\.edit\.columns: no column 'nope'/);
  assert.throws(() => withEdit({ key: ['claim'], columns: ['note'], table: 'other' }), /no table 'other'/);
  assert.throws(() => withEdit({ key: ['claim'], columns: ['note'], add: 'yes' }), /package\.edit\.add must be true or false/);
  // Added rows must be able to fill every column that can't be empty.
  assert.throws(() => withEdit({ key: ['claim'], columns: ['note'], add: true }), /column 'region' can't be empty, so added rows must set it/);
  const withJsonKey = [{ name: 'k', type: 'json' }, { name: 'v', type: 'string' }];
  assert.throws(() => write(null, [{ k: [1], v: 'a' }], { columns: withJsonKey, files: [doc], package: { entry: 'index.html', edit: { key: ['k'], columns: ['v'] } } }), /'k' is a json column; keys are/);
});

test("a file of one's own: changes, additions and deletions written into it, with their types; a dry run writes nothing", () => {
  const dir = tmp();
  const file = path.join(dir, 'claims.jzm');
  const key = JazminKey.generate();
  write(file, claims, { columns, key, files: [doc], package: { entry: 'index.html', edit: EDIT } });
  const source = open(file, { key });
  assert.equal(source.encrypted, true);
  assert.throws(() => writeChanges(source, { update: [{ claim: 'C-1', status: 'paid' }] }), /Give the key or password/);
  const change = writeChanges(source, {
    update: [{ claim: 'C-1', status: 'paid', amount: '99.95', due: new Date(Date.UTC(2026, 10, 1)) }],
    add: [{ claim: 'C-9', region: 'B', status: 'new', note: 'from the document' }],
    delete: [{ claim: 'C-2' }],
  }, { key });
  source.close();
  assert.throws(() => open(change), /key/i); // sealed with the file's key

  const dry = applyChanges(file, change, { key, dryRun: true });
  assert.deepEqual(dry, { sender: null, fileChanged: false, updated: 1, added: 1, deleted: 1, conflicts: [], refused: [] });
  assert.equal(rowsOf(file, { key })['C-1'].status, 'open');

  assert.deepEqual(applyChanges(file, change, { key }), dry);
  const after = rowsOf(file, { key });
  assert.deepEqual(Object.keys(after).sort(), ['C-1', 'C-3', 'C-9']);
  assert.deepEqual(after['C-1'], { ...claims[0], status: 'paid', amount: '99.95', due: new Date(Date.UTC(2026, 10, 1)) });
  assert.deepEqual(after['C-9'], { claim: 'C-9', region: 'B', status: 'new', amount: null, due: null, note: 'from the document', internal: null });
  assert.deepEqual(after['C-3'], claims[2]);

  // The same change file again: its rows are no longer as the sender saw them.
  const again = applyChanges(file, change, { key });
  assert.deepEqual(again.conflicts.map((c) => [c.op, c.key.claim, c.kind]), [['add', 'C-9', 'exists'], ['update', 'C-1', 'changed'], ['delete', 'C-2', 'missing']]);
  assert.deepEqual(again.conflicts[1].columns.map((c) => c.name), ['status', 'amount', 'due']);
  assert.deepEqual(again.refused, []);
  assert.equal(again.updated + again.added + again.deleted, 0);
});

test('conflicts: rows changed since the sender\'s copy are held, reported, and applied only with overwrite', () => {
  const dir = tmp();
  const file = path.join(dir, 'claims.jzm');
  write(file, claims, { columns, files: [doc], package: { entry: 'index.html', edit: EDIT } });
  const source = open(file);
  const change = writeChanges(source, { update: [{ claim: 'C-1', status: 'approved' }, { claim: 'C-2', note: 'done' }], delete: [{ claim: 'C-3' }] });
  source.close();
  // Meanwhile someone else changes C-1's status and C-3's note; C-2's status (not what the sender changes) too.
  update(file, { upsert: [{ ...claims[0], status: 'rejected' }, { ...claims[1], status: 'paid' }, { ...claims[2], note: 'disputed' }], keyColumns: ['claim'] });

  const held = applyChanges(file, change);
  assert.equal(held.updated, 1); // C-2: its note is as the sender saw it
  assert.deepEqual(held.conflicts, [
    { op: 'update', key: { claim: 'C-1' }, kind: 'changed', columns: [{ name: 'status', before: 'open', wanted: 'approved', now: 'rejected' }] },
    { op: 'delete', key: { claim: 'C-3' }, kind: 'changed', columns: [{ name: 'note', before: null, wanted: undefined, now: 'disputed' }] },
  ]);
  let now = rowsOf(file);
  assert.equal(now['C-1'].status, 'rejected');
  assert.deepEqual([now['C-2'].status, now['C-2'].note], ['paid', 'done']);
  assert.ok(now['C-3']);

  const forced = applyChanges(file, change, { overwrite: true });
  assert.deepEqual([forced.updated, forced.deleted, forced.conflicts.length], [2, 1, 0]);
  now = rowsOf(file);
  assert.equal(now['C-1'].status, 'approved');
  assert.equal(now['C-3'], undefined);

  // A rewrite gives the file a new id: the change file still applies, and the result says so.
  const later = open(file);
  const next = writeChanges(later, { update: [{ claim: 'C-2', note: 'closed' }] });
  later.close();
  compact(file);
  assert.equal(applyChanges(file, next).fileChanged, true);
});

test('the sender\'s side: only what the document allows, rows the key sees, one change per row', () => {
  const file = write(null, claims, { columns, files: [doc], package: { entry: 'index.html', edit: { key: ['claim'], columns: ['status'] } } });
  const source = open(file);
  assert.throws(() => writeChanges(source, { update: [{ claim: 'C-1', note: 'x' }] }), /Column 'note' can't be changed through this document/);
  assert.throws(() => writeChanges(source, { add: [{ claim: 'C-9', status: 'new' }] }), /doesn't allow adding rows/);
  assert.throws(() => writeChanges(source, { delete: [{ claim: 'C-1' }] }), /doesn't allow deleting rows/);
  assert.throws(() => writeChanges(source, { update: [{ claim: 'C-1', status: 'a' }, { claim: 'C-1', status: 'b' }] }), /appears twice/);
  assert.throws(() => writeChanges(source, { update: [{ claim: 'C-7', status: 'a' }] }), /No row with claim C-7 is visible/);
  assert.throws(() => writeChanges(source, { update: [{ status: 'a' }] }), /without its key column 'claim'/);
  assert.throws(() => writeChanges(source, { update: [{ claim: 'C-1' }] }), /changes nothing/);
  assert.throws(() => writeChanges(source, { upsert: [] }), /unknown 'upsert'/);
  assert.throws(() => writeChanges(source, {}), /No changes to save/);
  assert.throws(() => writeChanges(open(write(null, claims, { columns })), { update: [] }), /has no package\.edit/);
  // Not encrypted: neither is its change file.
  assert.equal(open(writeChanges(source, { update: [{ claim: 'C-1', status: 'a' }] })).metadata['jazmin.changes'].sender, null);
});

test('a shared file: the sender found by submission key, limited to its grant\'s partitions and columns', () => {
  const dir = tmp();
  const file = path.join(dir, 'shared.jzm');
  const owner = JazminKey.generate();
  const bob = owner.createAccessKey();
  const sally = owner.createAccessKey();
  const revoked = owner.createAccessKey();
  write(file, claims, {
    columns,
    key: owner,
    files: [doc],
    package: { entry: 'index.html', edit: EDIT },
    access: {
      partitionBy: 'region',
      columnGroups: { private: ['internal', 'note'] },
      grants: [
        { key: bob, rows: ['A'], columns: '*' },
        { key: sally, rows: ['B'], columns: ['*'] }, // the default group, not the private one: no note, no internal
      ],
    },
  });

  // Bob sees region A: he changes C-1, adds a claim (it goes to A, his one partition) and deletes C-2.
  const asBob = open(file, { key: bob.export(), accessState: false });
  assert.equal(asBob.access.keyId, bob.id);
  const change = writeChanges(asBob, { update: [{ claim: 'C-1', status: 'paid', note: 'ok' }], add: [{ claim: 'C-8', status: 'new' }], delete: [{ claim: 'C-2' }] });
  assert.throws(() => writeChanges(asBob, { update: [{ claim: 'C-3', status: 'x' }] }), /No row with claim C-3 is visible/);
  asBob.close();
  assert.throws(() => open(change, { key: owner }), /key/i); // only the submission key opens it

  assert.throws(() => applyChanges(file, change, { key: bob.export() }), /applied with its owner key/);
  const result = applyChanges(file, change, { key: owner });
  assert.deepEqual(result, { sender: bob.id, fileChanged: false, updated: 1, added: 1, deleted: 1, conflicts: [], refused: [] });
  const rows = rowsOf(file, { key: owner });
  assert.deepEqual([rows['C-1'].status, rows['C-1'].note], ['paid', 'ok']);
  assert.deepEqual([rows['C-8'].region, rows['C-8'].status], ['A', 'new']);
  assert.equal(rows['C-2'], undefined);
  assert.equal(applyChanges(file, change, { key: owner, keyId: bob.id, dryRun: true }).sender, bob.id);
  assert.throws(() => applyChanges(file, change, { key: owner, keyId: sally.id }), /doesn't open with the submission key/);
  assert.throws(() => applyChanges(file, change, { key: owner, keyId: revoked.id }), /has no grant in this file/);

  // Sally's view has no note column: her change file can't set it. A change file made by hand with her submission key
  // (a sender bypassing the viewer) is checked as strictly.
  const asSally = open(file, { key: sally.export(), accessState: false });
  assert.throws(() => writeChanges(asSally, { update: [{ claim: 'C-3', note: 'x' }] }), /Column 'note' can't be changed/);
  const forged = write(null, [
    { 'jazmin.op': 'update', 'jazmin.set': ['status'], claim: 'C-1', status: 'mine', amount: null, due: null, 'jazmin.before.status': 'paid', 'jazmin.before.amount': null, 'jazmin.before.due': null },
    { 'jazmin.op': 'add', 'jazmin.set': ['status'], claim: 'C-4', status: 'new', amount: null, due: null, 'jazmin.before.status': null, 'jazmin.before.amount': null, 'jazmin.before.due': null },
    { 'jazmin.op': 'update', 'jazmin.set': ['note'], claim: 'C-3', status: null, amount: null, due: null, 'jazmin.before.status': null, 'jazmin.before.amount': null, 'jazmin.before.due': null, note: 'mine', 'jazmin.before.note': null },
  ], {
    columns: [
      { name: 'jazmin.op', type: 'string', nullable: false }, { name: 'jazmin.set', type: 'json' }, { name: 'claim', type: 'string', nullable: false },
      { name: 'status', type: 'string' }, { name: 'amount', type: 'decimal' }, { name: 'due', type: 'datetime' },
      { name: 'jazmin.before.status', type: 'string' }, { name: 'jazmin.before.amount', type: 'decimal' }, { name: 'jazmin.before.due', type: 'datetime' },
      { name: 'note', type: 'string' }, { name: 'jazmin.before.note', type: 'string' },
    ],
    metadata: { 'jazmin.changes': { version: 1, file: 'x', table: asSally.table, key: ['claim'], columns: ['status', 'amount', 'due'], sender: sally.id } },
    key: asSally.submissionKey,
  });
  asSally.close();
  const checked = applyChanges(file, forged, { key: owner });
  assert.equal(checked.sender, sally.id);
  assert.deepEqual(checked.refused, [
    { op: 'update', key: { claim: 'C-1' }, reason: "the row is in partition 'A', which this sender isn't granted" },
    { op: 'update', key: { claim: 'C-3' }, reason: "column 'note' can't be changed by this sender" },
  ]);
  assert.equal(checked.added, 1); // C-4 goes to B, Sally's one partition
  assert.equal(rowsOf(file, { key: owner })['C-4'].region, 'B');

  // Not a change file of this file's senders at all.
  assert.throws(() => applyChanges(file, write(null, [{ a: 1 }], { key: JazminKey.generate() }), { key: owner }), /doesn't open with the submission key of any key granted/);
});

test("a shared file of several tables: the sender is checked against the document's table, not the file's first", () => {
  const dir = tmp();
  const file = path.join(dir, 'customers.jzm');
  const owner = JazminKey.generate();
  const bob = owner.createAccessKey();
  const sally = owner.createAccessKey();
  // The first table is partitioned by customer_id and has no groups; the editable one by customer, with a group.
  const writer = new JazminWriter(file, {
    key: owner,
    tables: [
      { name: 'catalogue', columns: [{ name: 'customer_id', type: 'string', nullable: false }, { name: 'sku', type: 'string' }], partitionBy: 'customer_id' },
      {
        name: 'requests',
        columns: [{ name: 'request_id', type: 'string', nullable: false }, { name: 'customer', type: 'string' }, { name: 'kind', type: 'string' }, { name: 'note', type: 'string' }, { name: 'staff_note', type: 'string' }],
        partitionBy: 'customer', columnGroups: { staff: ['staff_note'] },
      },
    ],
    files: [doc],
    package: { entry: 'index.html', edit: { table: 'requests', key: ['request_id'], columns: ['kind', 'note', 'staff_note'], add: true, delete: false } },
    access: { grants: [{ key: bob, rows: ['C1'], columns: ['*'] }, { key: sally, rows: ['C2'], columns: '*' }] },
  });
  writer.writeRows([{ customer_id: 'C1', sku: 'A' }, { customer_id: 'C2', sku: 'B' }]);
  writer.startTable('requests');
  writer.writeRows([{ request_id: 'R-1', customer: 'C1', kind: 'order', note: null, staff_note: 'x' }, { request_id: 'R-2', customer: 'C2', kind: 'order', note: null, staff_note: 'y' }]);
  writer.finish();

  // Bob (customer C1, the default group only) changes his request and adds one: it goes into C1, his partition.
  const asBob = open(file, { key: bob.export(), accessState: false });
  const change = writeChanges(asBob, { update: [{ request_id: 'R-1', note: 'urgent' }], add: [{ request_id: 'R-9', kind: 'dispute', note: 'wrong price' }] });
  asBob.close();
  assert.deepEqual(applyChanges(file, change, { key: owner }), { sender: bob.id, fileChanged: false, updated: 1, added: 1, deleted: 0, conflicts: [], refused: [] });
  const reader = open(file, { key: owner, table: 'requests' });
  const rows = Object.fromEntries([...reader.rows()].map((r) => [r.request_id, r]));
  reader.close();
  assert.equal(rows['R-1'].note, 'urgent');
  assert.deepEqual([rows['R-9'].customer, rows['R-9'].kind], ['C1', 'dispute']);

  // Still limited by his grant on that table: not another customer's request, not the staff group's column.
  const forged = write(null, [
    { 'jazmin.op': 'update', 'jazmin.set': ['note'], request_id: 'R-2', kind: null, note: 'mine', 'jazmin.before.kind': null, 'jazmin.before.note': null, staff_note: null, 'jazmin.before.staff_note': null },
    { 'jazmin.op': 'update', 'jazmin.set': ['staff_note'], request_id: 'R-1', kind: null, note: null, 'jazmin.before.kind': null, 'jazmin.before.note': null, staff_note: 'z', 'jazmin.before.staff_note': 'x' },
  ], {
    columns: [
      { name: 'jazmin.op', type: 'string', nullable: false }, { name: 'jazmin.set', type: 'json' }, { name: 'request_id', type: 'string', nullable: false },
      { name: 'kind', type: 'string' }, { name: 'note', type: 'string' }, { name: 'jazmin.before.kind', type: 'string' }, { name: 'jazmin.before.note', type: 'string' },
      { name: 'staff_note', type: 'string' }, { name: 'jazmin.before.staff_note', type: 'string' },
    ],
    metadata: { 'jazmin.changes': { version: 1, file: 'x', table: 'requests', key: ['request_id'], columns: ['kind', 'note'], sender: bob.id } },
    key: open(file, { key: bob.export(), accessState: false }).submissionKey,
  });
  assert.deepEqual(applyChanges(file, forged, { key: owner }).refused, [
    { op: 'update', key: { request_id: 'R-2' }, reason: "the row is in partition 'C2', which this sender isn't granted" },
    { op: 'update', key: { request_id: 'R-1' }, reason: "column 'staff_note' can't be changed by this sender" },
  ]);
});

test("the browser reader makes the same change files (a viewer's), and the library applies them", async () => {
  const dir = tmp();
  const owner = JazminKey.generate();
  const bob = owner.createAccessKey();
  const shared = path.join(dir, 'shared.jzm');
  write(shared, claims, {
    columns, key: owner, files: [doc], package: { entry: 'index.html', edit: EDIT },
    access: { partitionBy: 'region', grants: [{ key: bob, rows: ['A'], columns: '*' }] },
  });
  const inBrowser = await JazminBrowser.open(new Blob([fs.readFileSync(shared)]), { key: bob.export() });
  assert.equal(inBrowser.access.keyId, bob.id);
  assert.equal(inBrowser.fileId, open(shared, { key: owner }).fileId);
  const blob = await JazminBrowser.writeChanges(inBrowser, { update: [{ claim: 'C-2', status: 'paid', due: new Date(Date.UTC(2026, 11, 24)) }], add: [{ claim: 'C-5', status: 'new' }] });
  await assert.rejects(JazminBrowser.writeChanges(inBrowser, { update: [{ claim: 'C-3', status: 'x' }] }), /No row with claim C-3 is visible/);
  const result = applyChanges(shared, Buffer.from(await blob.arrayBuffer()), { key: owner });
  assert.deepEqual(result, { sender: bob.id, fileChanged: false, updated: 1, added: 1, deleted: 0, conflicts: [], refused: [] });
  const rows = rowsOf(shared, { key: owner });
  assert.deepEqual([rows['C-2'].status, rows['C-2'].due], ['paid', new Date(Date.UTC(2026, 11, 24))]);
  assert.equal(rows['C-5'].region, 'A');

  // A file of one's own, opened with its key: its change file is sealed with that key.
  const own = path.join(dir, 'own.jzm');
  const key = JazminKey.generate();
  write(own, claims, { columns, key, files: [doc], package: { entry: 'index.html', edit: EDIT } });
  const mine = await JazminBrowser.open(new Blob([fs.readFileSync(own)]), { key: key.export() });
  await assert.rejects(JazminBrowser.writeChanges(mine, { delete: [{ claim: 'C-3' }] }), /Give the key or password/);
  const sealed = Buffer.from(await (await JazminBrowser.writeChanges(mine, { delete: [{ claim: 'C-3' }] }, { key: key.export() })).arrayBuffer());
  assert.equal(applyChanges(own, sealed, { key }).deleted, 1);
  assert.equal(rowsOf(own, { key })['C-3'], undefined);
});

test('a shared file of many keys: the sender is found among them without a keyId, and an unknown change file is refused', () => {
  const dir = tmp();
  const owner = JazminKey.generate();
  const keys = Array.from({ length: 60 }, () => owner.createAccessKey());
  const file = path.join(dir, 'many.jzm');
  write(file, claims, {
    columns, key: owner, files: [doc], package: { entry: 'index.html', edit: EDIT },
    access: { partitionBy: 'region', grants: keys.map((key) => ({ key, rows: ['A', 'B'] })) },
  });
  for (const sender of [keys[0], keys[37], keys[59]]) {
    const r = open(file, { key: sender.export(), accessState: false });
    const change = writeChanges(r, { update: [{ claim: 'C-3', note: `from ${sender.id}` }] });
    r.close();
    const result = applyChanges(file, change, { key: owner, dryRun: true });
    assert.deepEqual([result.sender, result.updated, result.refused], [sender.id, 1, []]);
  }
  const stranger = write(null, [{ a: 1 }], { key: JazminKey.generate() });
  assert.throws(() => applyChanges(file, stranger, { key: owner }), /doesn't open with the submission key of any key granted/);
  assert.throws(() => applyChanges(file, Buffer.from('not a jazmin file at all, long enough to be read as one'), { key: owner }), /JAZMIN/);
});

test('submission keys made many at a time are the same keys as one at a time', () => {
  const owner = JazminKey.generate();
  const ids = Array.from({ length: 20 }, () => owner.createAccessKey().id);
  assert.deepEqual(owner.submissionKeyBytes(ids).map((b) => Buffer.from(b).toString('hex')), ids.map((id) => owner.submissionKey(id).bytes.toString('hex')));
});

// Issue #310: a table with sortedBy can't take an edited row at its end; applyChanges then rewrites the file in order
// (append stays the way for changes that keep the order), with everything else of the file kept.
const sortedColumns = [{ name: 'id', type: 'int' }, { name: 'notes', type: 'string' }];
const sortedRows = Array.from({ length: 12 }, (_, i) => ({ id: i + 1, notes: '' }));
const sortedEdit = { key: ['id'], columns: ['notes'], add: true, delete: true };
const sortedFile = (file, options = {}) => write(file, sortedRows, {
  columns: sortedColumns, sortedBy: ['id'], files: [doc], package: { entry: 'index.html', edit: sortedEdit }, ...options,
});
const idsOf = (file, options) => {
  const r = open(file, options);
  try {
    return { rows: [...r.rows()], sortedBy: r.sortedBy, appendCount: r.appendCount };
  } finally {
    r.close();
  }
};
const changeFor = (file, edits, options) => {
  const r = open(file, options);
  try {
    return writeChanges(r, edits, options);
  } finally {
    r.close();
  }
};

test('sortedBy and package.edit: an edit to an earlier row is applied, the table stays sorted, nothing else is lost', () => {
  const file = path.join(tmp(), 'sorted.jzm');
  sortedFile(file, { metadata: { owner: 'kept' } });
  const result = applyChanges(file, changeFor(file, { update: [{ id: 1, notes: 'Field inspection' }, { id: 7, notes: 'Second' }] }));
  assert.equal(result.updated, 2);
  const { rows, sortedBy } = idsOf(file);
  assert.deepEqual(rows.map((r) => r.id), sortedRows.map((r) => r.id));
  assert.deepEqual(rows.filter((r) => r.notes).map((r) => [r.id, r.notes]), [[1, 'Field inspection'], [7, 'Second']]);
  assert.deepEqual(sortedBy, ['id']);
  const r = open(file);
  assert.deepEqual(r.package.edit, sortedEdit);
  assert.equal(r.metadata.owner, 'kept');
  assert.equal(r.files.length, 1);
  r.close();
  // Applied again on the rewritten file: a further edit, and a deletion, still work.
  applyChanges(file, changeFor(file, { update: [{ id: 3, notes: 'Third' }], delete: [{ id: 12 }] }));
  assert.deepEqual(idsOf(file).rows.map((r) => r.id), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
});

test('sortedBy and package.edit: a row that sorts after the last still appends; a conflict is refused before anything is written', () => {
  const file = path.join(tmp(), 'sorted.jzm');
  sortedFile(file);
  applyChanges(file, changeFor(file, { add: [{ id: 13, notes: 'new' }] }));
  assert.equal(idsOf(file).appendCount, 1); // appended, not rewritten
  assert.deepEqual(idsOf(file).rows.at(-1), { id: 13, notes: 'new' });
  const mine = changeFor(file, { update: [{ id: 2, notes: 'mine' }] });
  applyChanges(file, changeFor(file, { update: [{ id: 2, notes: 'theirs' }] })); // the rewrite: appendCount is back to 0
  const before = fs.readFileSync(file);
  const result = applyChanges(file, mine);
  assert.equal(result.conflicts.length, 1);
  assert.ok(fs.readFileSync(file).equals(before)); // the conflict is held, the file is not touched
  assert.equal(idsOf(file).appendCount, 0);
});

test('sortedBy and package.edit: an encrypted file stays encrypted with its key after the rewrite', () => {
  const key = JazminKey.generate();
  const file = path.join(tmp(), 'sorted.jzm');
  sortedFile(file, { key });
  applyChanges(file, changeFor(file, { update: [{ id: 1, notes: 'secret' }] }, { key }), { key });
  assert.equal(idsOf(file, { key }).rows[0].notes, 'secret');
  assert.throws(() => open(file), /key|password|encrypted/i);
});

test('sortedBy and package.edit: another table of the file is kept, and the edit goes to the document table', () => {
  const file = path.join(tmp(), 'tables.jzm');
  write(file, { main: sortedRows, other: [{ x: 1 }, { x: 2 }] }, {
    tables: [{ name: 'main', columns: sortedColumns, sortedBy: ['id'] }, { name: 'other', columns: [{ name: 'x', type: 'int' }] }],
    files: [doc], package: { entry: 'index.html', edit: { ...sortedEdit, table: 'main' } },
  });
  applyChanges(file, changeFor(file, { update: [{ id: 1, notes: 'edited' }] }));
  const main = open(file, { table: 'main' });
  const other = open(file, { table: 'other' });
  assert.equal([...main.rows()][0].notes, 'edited');
  assert.deepEqual([...main.rows()].map((r) => r.id), sortedRows.map((r) => r.id));
  assert.deepEqual([...other.rows()], [{ x: 1 }, { x: 2 }]);
  main.close();
  other.close();
});

test('applying takes the lock before it reads the file: another writer at work refuses it; a dry run needs none (TASKS H-65)', () => {
  const file = path.join(tmp(), 'claims.jzm');
  write(file, claims, { columns, files: [doc], package: { entry: 'index.html', edit: EDIT } });
  const source = open(file);
  const change = writeChanges(source, { update: [{ claim: 'C-1', status: 'paid' }] });
  source.close();
  const lock = `${file}.lock`;
  fs.writeFileSync(lock, '');
  // Refused before the file or the change file is looked at: rows compared now could change before the write.
  assert.throws(() => applyChanges(file, change), /^JazminError: Another writer is changing/);
  assert.throws(() => applyChanges(file, Buffer.from('not a change file')), /^JazminError: Another writer is changing/);
  assert.equal(applyChanges(file, change, { dryRun: true }).updated, 1);
  assert.ok(fs.existsSync(lock), "another writer's lock stays");
  fs.rmSync(lock);
  // The lock is given back, also when applying fails.
  assert.throws(() => applyChanges(file, Buffer.from('not a change file')));
  assert.equal(applyChanges(file, change).updated, 1);
  assert.deepEqual(fs.readdirSync(path.dirname(file)), ['claims.jzm']);
});

test('a null partition value is the partition named by the empty text when changes are applied (spec 7.6.2, 7.9; TASKS H-51)', () => {
  const dir = tmp();
  const file = path.join(dir, 'wards.jzm');
  const owner = JazminKey.generate();
  const [empty, w1, named] = [owner.createAccessKey(), owner.createAccessKey(), owner.createAccessKey()];
  const wards = [{ ack: 'A-1', ward: null, note: null }, { ack: 'A-2', ward: 'W1', note: null }, { ack: 'A-3', ward: 'null', note: null }];
  write(file, wards, {
    columns: [{ name: 'ack', type: 'string', nullable: false }, { name: 'ward', type: 'string' }, { name: 'note', type: 'string' }],
    key: owner,
    package: { edit: { key: ['ack'], columns: ['ward', 'note'], add: true } },
    // A ward that is null, and a ward whose name is the text "null": two partitions, "" and "null".
    access: { partitionBy: 'ward', grants: [{ key: empty, rows: [''] }, { key: w1, rows: ['W1'] }, { key: named, rows: ['null'] }] },
  });
  const send = (key, changes) => {
    const reader = open(file, { key: key.export(), accessState: false });
    try {
      return writeChanges(reader, changes);
    } finally {
      reader.close();
    }
  };
  const wardOf = (ack) => acks(file, { key: owner })[ack]?.ward;
  const acks = (target, options) => {
    const reader = open(target, options);
    try {
      return Object.fromEntries([...reader.rows()].map((row) => [row.ack, row]));
    } finally {
      reader.close();
    }
  };

  // The key granted the text "null" is not granted the null ward: it can neither move a row there nor add one.
  const moved = applyChanges(file, send(named, { update: [{ ack: 'A-3', ward: null }] }), { key: owner });
  assert.deepEqual(moved.refused.map((r) => r.reason), ["partition '' isn't granted to this sender"]);
  assert.equal(wardOf('A-3'), 'null');
  const added = applyChanges(file, send(named, { add: [{ ack: 'A-9', ward: null }] }), { key: owner });
  assert.deepEqual(added.refused.map((r) => r.reason), ["partition '' isn't granted to this sender"]);
  assert.equal(wardOf('A-9'), undefined);

  // The key granted the empty text is granted the null ward: its change to A-1 is applied.
  const done = applyChanges(file, send(empty, { update: [{ ack: 'A-1', note: 'seen' }] }), { key: owner });
  assert.deepEqual([done.updated, done.refused], [1, []]);
  assert.equal(acks(file, { key: owner })['A-1'].note, 'seen');
  // And it may not move the row to the ward named "null".
  const out = applyChanges(file, send(empty, { update: [{ ack: 'A-1', ward: 'null' }] }), { key: owner });
  assert.deepEqual(out.refused.map((r) => r.reason), ["partition 'null' isn't granted to this sender"]);
  fs.rmSync(dir, { recursive: true, force: true });
});
