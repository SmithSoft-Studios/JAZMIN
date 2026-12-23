// TypeScript quick start - type-checked by `npm run typecheck`, and run by CI (`node examples/typescript/quickstart.ts`).
// What this shows: the library's types in use (columns, filters, links, storage and update results) on the JavaScript
// examples: write, query, append, compact, update and export (USER-GUIDE 5, the TypeScript guide).
import { JAZMIN, JazminKey, JazminKeyError, JazminReaderCache, type JazminReaderLease, accessKeyOf, append, compact, importJSONFile, open, toCSV, update, write, type Filter, type JazminColumnInput, type JazminLink, type LinkCheck, type StorageReport, type UpdateResult } from '@smithsoft-studios/jazmin';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

process.chdir(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-ts-'))); // the files below are written to a scratch folder

interface Customer {
  id: number;
  name: string;
  country: string | null;
  joined: Date;
}

const customers: Customer[] = [
  { id: 1, name: 'Ann Johnson', country: 'ZA', joined: new Date('2024-01-02') },
  { id: 2, name: 'Bob Smith', country: null, joined: new Date('2024-03-04') },
];

const columns: JazminColumnInput[] = [
  { name: 'id', type: 'int', nullable: false, index: 'sorted', description: 'Customer number' },
  { name: 'name', type: 'string', index: ['sorted', 'trigram'] },
  { name: 'country', type: 'string', index: 'sorted' },
  { name: 'joined', type: 'datetime' },
];

// 1. Write an encrypted file with indexes.
const key = JazminKey.generate();
write('customers.jzm', customers as unknown as Record<string, unknown>[], { columns, key, metadata: { source: 'crm' } });

// 2. Query it - only matching chunks are decrypted and decoded.
const reader = open('customers.jzm', { key: key.export() });
const where: Filter = { country: 'ZA', name: { icontains: 'john' } };
for (const row of reader.find(where, { select: ['id', 'name'] })) {
  const id = row.id as number;
  console.log(id, row.name);
}
console.log(reader.explain(where)); // { strategy: 'index', candidateRows: 1 }
const { values } = reader.columnArrays(null, { select: ['joined'] }); // arrays for charts
const joined = values.joined as Float64Array; // milliseconds since 1970
console.log(joined.length);

// 3. Export to CSV, then read back with the JSON-like API.
console.log(toCSV(reader, { filter: { id: { gte: 1 } } }));
reader.close();

const bytes: Buffer = JAZMIN.stringify([{ a: 1 }, { a: 2 }]);
const rows = JAZMIN.parse(bytes);
console.log(rows.length);

try {
  open('customers.jzm', { key: JazminKey.generate() });
} catch (e) {
  if (e instanceof JazminKeyError) console.log('wrong key rejected');
}

// 4. Convert a large JSON file without loading it, then read one section.
fs.writeFileSync('lines.json', JSON.stringify([{ section: 'A', amount: 1 }, { section: 'B', amount: 2 }]));
importJSONFile('lines.json', 'lines.jzm', { indexes: { section: 'sorted' } });
const lines = open('lines.jzm');
console.log([...lines.find({ section: 'B' })]);
lines.close();

// 5. One file, many keys: Bob sees only section B, and never the amount column.
const owner = JazminKey.generate();
const bob = owner.createAccessKey();
write('shared.jzm', [{ section: 'A', amount: 1 }, { section: 'B', amount: 2 }], {
  key: owner,
  sortedBy: ['section'],
  access: { partitionBy: 'section', columnGroups: { money: ['amount'] }, grants: [{ key: bob, rows: ['B'], columns: ['*'], label: 'Bob' }] },
});
const bobView = open('shared.jzm', { key: bob.export() });
console.log([...bobView.rows()], bobView.hiddenRowCount); // [ { section: 'B' } ] 1
bobView.close();

// Bob sends records back, locked with the submission key he gets by opening the shared file; the owner derives it too.
const bobsView = open('shared.jzm', { key: bob.export() });
const bobsKey = bobsView.submissionKey!;
bobsView.close();
write('bob-records.jzm', [{ section: 'B', amount: 4 }], { columns: [{ name: 'section', type: 'string' }, { name: 'amount', type: 'int' }], key: bobsKey });
accessKeyOf('shared.jzm', owner, bob.id); // the owner checks Bob still has a grant
const received = open('bob-records.jzm', { key: owner.submissionKey(bob.id) });
console.log([...received.rows()]); // [ { section: 'B', amount: 4 } ]
received.close();

// 6. Owner-only update: rows are merged in sorted order and Bob's grant carries over.
const result = update('shared.jzm', { key: owner, insert: [{ section: 'B', amount: 3 }] });
console.log(result); // { rowCount: 3, inserted: 1, updated: 0, deleted: 0 }

// 6b. Frequent small changes: append (cost depends on the change, not the file), compact when you choose.
const appended = append('shared.jzm', { key: owner, insert: [{ section: 'C', amount: 4 }], delete: { section: 'A' } });
console.log(appended.appendCount, appended.deletedRowCount); // 1 1
const { bytesBefore, bytesAfter } = compact('shared.jzm', { key: owner });
console.log(bytesBefore, '->', bytesAfter);

// 7. Time-limited access: offline (enforced by the library) or online (needs your key service).
import { JazminUnlockRequiredError, issueUnlockToken } from '@smithsoft-studios/jazmin';
const shortTerm = owner.createAccessKey();
const viaService = owner.createAccessKey();
write('timed.jzm', [{ section: 'A', amount: 1 }], {
  key: owner,
  access: {
    grants: [
      { key: shortTerm, rows: '*', columns: '*', expiresIn: '2h', label: 'user1' },
      { key: viaService, rows: '*', columns: '*', expiresIn: '14d', mode: 'online', label: 'user2' },
    ],
  },
});
try {
  open('timed.jzm', { key: viaService });
} catch (e) {
  if (e instanceof JazminUnlockRequiredError) {
    const token = issueUnlockToken('timed.jzm', owner, e.keyId); // normally done by your key service
    const timed = open('timed.jzm', { key: viaService, unlockToken: token });
    console.log(timed.access?.expires, [...timed.rows()].length);
    timed.close();
  }
}

// 8. Export shapes: nested output from flat rows, validated against the file's columns.
import { shapeSchema, toJSON, type ExportShape } from '@smithsoft-studios/jazmin';
const shape: ExportShape = {
  sections: { $rows: { section: 'section', total: { $sum: 'amount' }, lines: { $rows: 'amount', $sort: ['-amount'] } }, $groupBy: 'section' },
  count: { $count: true },
};
const shaped = open('shared.jzm', { key: owner });
console.log(toJSON(shaped, { shape, pretty: true }), shapeSchema(shaped, shape));
shaped.close();
// Saved in the file under a name, for the keys of the groups given: each must see every column the shape uses, so this
// one is for section A's keys, not for everyone (Bob can't see amount; saving it for him would be refused).
import type { SavedShape } from '@smithsoft-studios/jazmin';
update('shared.jzm', { key: owner, addShapes: [{ name: 'Sections', shape, description: 'Totals per section', default: true, groups: ['A'] }] });
const saved = open('shared.jzm', { key: owner });
const offered: SavedShape[] = saved.shapes;
console.log(offered.map((s) => s.name), toJSON(saved, { shape: 'Sections' }));
// Queries with arrow functions (USER-GUIDE 8.4): the where function is read as { amount: { gte: 2 } }.
import { from } from '@smithsoft-studios/jazmin';
const sections: { section: unknown; total: number }[] = from(saved)
  .where((r) => (r.amount as number) >= 2)
  .groupBy((r) => r.section, (section, rows) => ({ section, total: rows.sum((r) => r.amount) }))
  .toArray();
console.log(sections, from(saved).where((r) => r.section === 'B').explain().filter);
saved.close();

// 9. Async: non-blocking reads (a server keeps serving other requests during long scans) and async row sources.
import { openAsync, writeAsync } from '@smithsoft-studios/jazmin';
async function asyncExample(): Promise<void> {
  async function* cursor() {
    for (let i = 0; i < 1000; i++) yield { id: i, amount: i / 4 }; // e.g. rows from a database cursor
  }
  await writeAsync('async.jzm', cursor(), { columns: [{ name: 'id', type: 'int', nullable: false }, { name: 'amount', type: 'float' }], sortedBy: ['id'] });
  const r = await openAsync('async.jzm');
  let total = 0;
  for await (const rows of r.findBatchesAsync({ id: { gte: 500 } })) for (const row of rows) total += row.amount as number;
  for await (const row of r.findAsync({ id: 7 })) console.log(row);
  console.log(total);
  r.close();
}
await asyncExample();

// 10. Several tables in one file: declared up front, written one after another, read by name.
import { JazminWriter, type TableDefinition } from '@smithsoft-studios/jazmin';
const tables: TableDefinition[] = [
  { name: 'clients', columns: [{ name: 'clientId', type: 'string' }, { name: 'name', type: 'string' }], sortedBy: ['clientId'], chunkRows: 256 },
  { name: 'transactions', columns: [{ name: 'clientId', type: 'string' }, { name: 'amount', type: 'float' }], sortedBy: ['clientId'] },
];
const tablesWriter = new JazminWriter('tables.jzm', { tables });
tablesWriter.writeRow({ clientId: 'C1', name: 'Acme' });
tablesWriter.startTable('transactions');
tablesWriter.writeRow({ clientId: 'C1', amount: 10 });
tablesWriter.finish();
const clientsOnly = open('tables.jzm');
const tableLines = clientsOnly.openTable('transactions');
console.log(clientsOnly.tables, tableLines.table, tableLines.rowCount);
tableLines.close();
clientsOnly.close();

// Changes to a file you have, typed: links checked, tables changed in one rewrite, storage().
const link: JazminLink = { name: 'client', from: { table: 'transactions', columns: ['clientId'] }, to: { table: 'clients', columns: ['clientId'] } };
const changed: UpdateResult = update('tables.jzm', { links: [link], tables: { transactions: { set: { amount: 12 }, where: { clientId: 'C1' } } } });
const perTable = changed.tables?.transactions?.updated;
compact('tables.jzm', { renameTables: { transactions: 'payments' } });
const linked = open('tables.jzm');
const checks: LinkCheck[] = linked.checkLinks({ limit: 3, links: [{ ...link, from: { table: 'payments', columns: ['clientId'] } }] });
const used: StorageReport = linked.storage();
console.log(perTable, checks[0].missing, used.unusedBytes, linked.readerFeatures);
linked.close();

// Batch writes: one transaction is one append (all or none); the group writer merges callers into few appends.
import { beginAppend, openWriter, type AppendResult, type JazminAppendWriter, type JazminTransaction } from '@smithsoft-studios/jazmin';
const tx: JazminTransaction = beginAppend('tables.jzm', { table: 'clients', keyColumns: ['clientId'] });
tx.upsert([{ clientId: 'C1', name: 'Acme Ltd' }]);
const committed: AppendResult = tx.commit();
const groupWriter: JazminAppendWriter = openWriter('tables.jzm', { table: 'clients', maxDelay: 5 });
const batched: AppendResult[] = await Promise.all([groupWriter.insert([{ clientId: 'C8', name: 'Bolt' }]), groupWriter.insert([{ clientId: 'C9', name: 'Cog' }])]);
await groupWriter.close();
console.log(committed.updated, batched[0] === batched[1]);

// Readers kept open (USER-GUIDE 20.10): refresh() after an append, and a cache of leased readers.
let board = open('tables.jzm', { table: 'payments' });
const isStale: boolean = board.changed();
const latest = board.refresh();
if (latest !== board) board.close();
board = latest;
const readers = new JazminReaderCache({ max: 100 });
const lease: JazminReaderLease = readers.open('tables.jzm', { table: 'payments' });
try {
  console.log(isStale, lease.reader.rowCount, readers.size);
} finally {
  lease.release(); // or `using lease = ...` where the runtime has it (Node 24)
}
readers.close();
board.close();
