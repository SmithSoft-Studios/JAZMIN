import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { JazminKey, JazminKeyError, JazminValidationError, append, applyChanges, compact, issueFileUnlockToken, maskedView, open, toCSV, toJSON, toXML, update, write, writeChanges } from '../src/index.js';
import { maskGroupName, openGroupName, rowMasker, shownCodePoints, shownText, tableMasks } from '../src/masks.js';

// Masked columns (spec 7.6.8): a column shown masked until its lock opens, with a shown column made by a rule and,
// for masked rows only, an unmasked column.

const ITERATIONS = 1000;
const tmpDir = () => fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-masks-'));
const rows = [
  { id: 1, dept: 'A', name: 'Ann', account: '4821 0393 7712 4821', email: 'thandi@example.com', salary: '52000.00' },
  { id: 2, dept: 'A', name: 'Ben', account: '1111 2222 3333 4444', email: 'ben@example.org', salary: '61000.50' },
  { id: 3, dept: 'B', name: 'Cas', account: '9', email: null, salary: null },
];
const columns = [
  { name: 'id', type: 'int' }, { name: 'dept', type: 'string' }, { name: 'name', type: 'string' },
  { name: 'account', type: 'string', mask: { lock: 'pay', show: { keepFormat: true, last: 4 } } },
  { name: 'email', type: 'string', mask: { lock: 'pay', show: { keepFormat: true } } },
  { name: 'salary', type: 'decimal', mask: { lock: 'hr', rows: { id: { gte: 2 } } } },
];

function staffFile(file = path.join(tmpDir(), 'staff.jzm')) {
  const owner = JazminKey.generate();
  const keys = { staff: owner.createAccessKey(), deptB: owner.createAccessKey(), noMask: owner.createAccessKey() };
  write(file, rows, {
    columns, key: owner, access: {
      partitionBy: 'dept',
      grants: [{ key: keys.staff, rows: '*' }, { key: keys.deptB, rows: ['B'] }, { key: keys.noMask, rows: '*', columns: ['*'] }],
    },
    locks: { pay: { password: 'pw', iterations: ITERATIONS }, hr: { online: true } },
  });
  return { owner, keys, file };
}

const asKey = (file, key) => open(fs.readFileSync(file), { key: key.toString(), accessState: false });

test('the group of a masked column whose name is no group name is named from a hash, by every library the same', () => {
  // The .NET library named the group of a column that ends with a line feed "mask.<name>" with the line feed in it
  // (TASKS H-90). These are the names its tests and the core's hold too.
  assert.equal(maskGroupName('account\n'), 'mask.b4c43717363e9ee6');
  assert.equal(maskGroupName(`${'c'.repeat(58)}\n`), 'mask.c6ac47d6c54d865f');
  assert.equal(openGroupName(maskGroupName('account\n')), 'mask.b4c43717363e9ee6.open');
  assert.equal(openGroupName('pii\n'), 'mask.589cc8587a9193c6.open');
  assert.equal(maskGroupName('card'), 'mask.card');
  assert.equal(openGroupName('mask.card'), 'mask.card.open');
  assert.equal(maskGroupName('c'.repeat(59)), `mask.${'c'.repeat(59)}`);
  assert.equal(openGroupName(maskGroupName('c'.repeat(59))), 'mask.b6d04f3a8ef970c9.open');
  const owner = JazminKey.generate();
  const grants = [{ key: owner.createAccessKey().toString(), rows: '*', columns: '*' }];
  for (const name of ['pii\n', '\n', 'pii\r\n', 'a\nb', 'pii\n\n']) {
    assert.throws(() => write(path.join(tmpDir(), 'g.jzm'), [{ id: 1, note: 'n' }], { key: owner.toString(), access: { columnGroups: { [name]: ['note'] }, grants } }),
      (e) => e instanceof JazminValidationError && e.message === `Invalid column group name '${name}'`, JSON.stringify(name));
  }
});

test('what a masked value shows, by each rule', () => {
  assert.equal(shownText({ kind: 'last', last: 4 }, '4821 0393 7712 4821'), '••••4821');
  assert.equal(shownText({ kind: 'last', last: 4 }, '482'), '••••', 'too short to show any of it');
  assert.equal(shownText({ kind: 'firstLast', first: 2, last: 2 }, '8501015009087'), '85••••87');
  assert.equal(shownText({ kind: 'keepFormat', last: 4 }, '4821 0393-7712 4821'), '•••• ••••-•••• 4821');
  assert.equal(shownText({ kind: 'keepFormat', last: 4 }, 'thandi@example.com'), 't•••••@example.com', 'an email keeps its domain');
  assert.equal(shownText({ kind: 'last', last: 2 }, '61000.50'), '••••50');
  assert.equal(shownText({ kind: 'last', last: 4 }, null), null);
});

test('the fast shown text is the same as by code points, for every rule', () => {
  const pieces = ['4821', ' ', '-', '.', '@', 'é', 'ß', 'Ж', '٣', '½', 'x', 'Z', '0', '/', '••', '名'];
  let seed = 7;
  const next = (n) => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return seed % n;
  };
  const rules = [{ kind: 'last', last: 0 }, { kind: 'last', last: 4 }, { kind: 'firstLast', first: 2, last: 3 }, { kind: 'keepFormat', last: 0 },
    { kind: 'keepFormat', last: 4 }, { kind: 'keepFormat', last: 64 }];
  for (let i = 0; i < 3000; i++) {
    let text = '';
    for (let k = next(12); k > 0; k--) text += pieces[next(pieces.length)];
    for (const rule of rules) assert.equal(shownText(rule, text), shownCodePoints(rule, text), JSON.stringify([rule, text]));
  }
});

test('a key granted a masked column sees it masked, with its shown and unmasked columns, until it unlocks', () => {
  const { keys, file, owner } = staffFile();
  const r = asKey(file, keys.staff);
  assert.deepEqual(r.columns.map((c) => c.name), ['id', 'dept', 'name', 'account_shown', 'email_shown', 'salary_unmasked']);
  assert.deepEqual(r.masked.map((m) => m.at), [3, 3, 3], 'account, email and salary come after id, dept and name');
  assert.deepEqual(r.masked.map((m) => [m.column, m.type, m.group, m.lock.id, m.lock.kind, m.lock.unlocked, m.shown ?? null, m.unmasked ?? null]), [
    ['account', 'string', 'mask.account', 'pay', 'password', false, 'account_shown', null],
    ['email', 'string', 'mask.email', 'pay', 'password', false, 'email_shown', null],
    ['salary', 'decimal', 'mask.salary', 'hr', 'online', false, null, 'salary_unmasked'],
  ]);
  assert.deepEqual([...r.rows()].map((x) => [x.account_shown, x.email_shown, x.salary_unmasked]), [
    ['•••• •••• •••• 4821', 't•••••@example.com', '52000.00'], ['•••• •••• •••• 4444', 'b••@example.org', null], ['9', null, null],
  ]);
  assert.throws(() => [...r.find({ account: '9' })], /account/, 'a filter on a masked column fails as for a hidden one');
  assert.throws(() => r.unlock('pay', { password: 'nope' }), JazminKeyError);
  r.unlock('pay', { password: 'pw' });
  assert.deepEqual([...r.find({ account: '9' })].map((x) => x.id), [3], 'unlocked, it is a column like any other');
  assert.deepEqual(r.masked.map((m) => m.lock.unlocked), [true, true, false]);
  assert.ok(!r.columns.some((c) => c.name === 'salary'), 'its own lock still shuts salary');
  r.unlock('hr', { unlockToken: issueFileUnlockToken(file, owner, 'hr') });
  assert.deepEqual([...r.rows()].map((x) => [x.salary, x.salary_unmasked]), [[null, '52000.00'], ['61000.50', null], [null, null]]);
  // Another table reader of the same file is built again too.
  r.close();
});

test("a key not granted a masked column sees nothing of it: not its shown column, nor the unmasked rows' values", () => {
  const { keys, file, owner } = staffFile();
  const general = ['id', 'dept', 'name'];
  const sees = (when) => {
    const r = asKey(file, keys.noMask); // granted the general group only
    assert.deepEqual([r.columns.map((c) => c.name), r.masked], [general, []], when);
    r.close();
    const s = asKey(file, keys.staff); // granted every group: the masked ones and theirs (a mask given again moves its shown column last)
    assert.deepEqual(s.columns.map((c) => c.name).sort(), [...general, 'account_shown', 'email_shown', 'salary_unmasked'].sort(), when);
    s.close();
  };
  sees('written');
  compact(file, { key: owner });
  sees('compacted');
  append(file, { key: owner, insert: [{ id: 9, dept: 'B', name: 'Eve', account: '1234 5678', salary: '2.00' }] });
  sees('appended');
  update(file, { key: owner, masks: { account: { lock: 'pay', show: { last: 2 } } } });
  sees('masked again');
  // Unmasked: its shown column goes, and the column goes to the keys that had it, as before.
  update(file, { key: owner, masks: { salary: null } });
  const r = asKey(file, keys.noMask);
  assert.deepEqual(r.columns.map((c) => c.name), general);
  r.close();
  const s = asKey(file, keys.staff);
  assert.deepEqual(s.columns.map((c) => c.name).sort(), [...general, 'salary', 'account_shown', 'email_shown'].sort());
  s.close();
});

test('masks are per grant and per partition; a grant without the masked group never sees it', () => {
  const { keys, file } = staffFile();
  const b = asKey(file, keys.deptB);
  assert.deepEqual([...b.rows()].map((x) => x.id), [3]);
  b.unlock('pay', { password: 'pw' });
  assert.deepEqual([...b.rows()].map((x) => x.account), ['9']);
  b.close();
  const owner = JazminKey.generate();
  const reader = owner.createAccessKey();
  const narrow = write(null, rows, {
    columns, key: owner, access: { columnGroups: { contact: ['name'] }, grants: [{ key: reader, columns: ['contact'] }] },
    locks: { pay: { password: 'pw', iterations: ITERATIONS }, hr: { online: true } },
  });
  const n = open(narrow, { key: reader.toString(), accessState: false });
  assert.deepEqual(n.masked, [], 'not granted the masked groups');
  n.close();
});

test('the owner sees everything; rewrites and appends keep the masks; new rows follow the rows filter', () => {
  const { keys, file, owner } = staffFile();
  const o = open(file, { key: owner });
  assert.deepEqual(o.masked.map((m) => [m.column, m.lock.unlocked]), [['account', true], ['email', true], ['salary', true]]);
  // The owner sees how each is masked, and every lock, also those only masked columns use.
  assert.deepEqual(o.masked.map((m) => [m.show, m.rows ?? null]), [[{ keepFormat: true, last: 4 }, null], [{ keepFormat: true, last: 4 }, null], ['none', { id: { gte: 2 } }]]);
  assert.deepEqual(o.locks.map((l) => [l.id, l.kind, l.unlocked]), [['hr', 'online', true], ['pay', 'password', true]]);
  // The grants as the owner lists them: every group for staff (masked ones too), and only the general group for noMask.
  assert.deepEqual(o.access.grants.map((g) => g.columns), ['*', '*', ['*']]);
  assert.equal([...o.rows()][1].salary, '61000.50');
  assert.deepEqual(o.writerFeatures.sort(), ['file-locks', 'masked-columns']);
  assert.deepEqual(o.readerFeatures, [], 'no reader feature: older readers read the file, the masked columns hidden');
  o.close();
  const check = (when, expected) => {
    const r = asKey(file, keys.staff);
    assert.equal(r.masked.length, 3, when);
    r.unlock('pay', { password: 'pw' });
    assert.deepEqual([...r.rows()].map((x) => [x.id, x.account, x.account_shown, x.salary_unmasked]), expected, when);
    r.close();
  };
  const before = [[1, '4821 0393 7712 4821', '•••• •••• •••• 4821', '52000.00'], [2, '1111 2222 3333 4444', '•••• •••• •••• 4444', null], [3, '9', '9', null]];
  check('written', before);
  compact(file, { key: owner });
  check('compacted', before);
  update(file, { key: owner, insert: [{ id: 0, dept: 'A', name: 'Dee', account: '7777 8888', salary: '1.00' }] });
  check('updated', [...before, [0, '7777 8888', '•••• 8888', '1.00']]);
  append(file, { key: owner, insert: [{ id: 9, dept: 'B', name: 'Eve', account: '1234 5678', salary: '2.00' }] });
  check('appended', [...before, [0, '7777 8888', '•••• 8888', '1.00'], [9, '1234 5678', '•••• 5678', null]]);
});

test("a row's value goes where the rows filter says, each time it is written", () => {
  const { columns: all, masks } = tableMasks(columns);
  const masker = rowMasker(masks, all);
  const written = (row) => {
    const out = masker(row);
    return [out.salary ?? null, out.salary_unmasked ?? null];
  };
  assert.deepEqual(written({ id: 2, salary: '5.00' }), ['5.00', null], 'matches: masked');
  assert.deepEqual(written({ id: 1, salary: '5.00' }), [null, '5.00'], "doesn't: unmasked");
  assert.deepEqual(written({ id: 2, salary: null, salary_unmasked: '5.00' }), ['5.00', null], 'only an unmasked value, in a row that matches: masked');
  assert.deepEqual(written({ id: 1, salary: null, salary_unmasked: '5.00' }), [null, '5.00'], "in a row that doesn't: kept");
  assert.deepEqual(written({ id: 2, salary: '5.00', salary_unmasked: 'old' }), ['5.00', null], 'a masked value wins');
});

test('a rows filter sees the whole row: the masked column itself, and the other masked columns', () => {
  const { columns: all, masks } = tableMasks([
    { name: 'pay', type: 'int', mask: { lock: 'a', rows: { pay: { gte: 100 } } } },
    { name: 'bonus', type: 'int', mask: { lock: 'a', rows: { pay: { gte: 100 } } } },
  ]);
  const masker = rowMasker(masks, all);
  const written = (row) => {
    const out = masker(row);
    return ['pay', 'pay_unmasked', 'bonus', 'bonus_unmasked'].map((c) => out[c] ?? null);
  };
  for (const [pay, expected] of [[200, [200, null, 7, null]], [50, [null, 50, null, 7]]]) {
    assert.deepEqual(written({ pay, bonus: 7 }), expected, 'as given');
    assert.deepEqual(written({ pay: null, pay_unmasked: pay, bonus: null, bonus_unmasked: 7 }), expected, 'as stored unmasked');
  }
  // A mask with an unmasked column and no filter (another writer's): which rows it masks isn't known, so they stay.
  const [{ rows: _, ...noFilter }] = masks;
  const plain = rowMasker([noFilter], all);
  for (const [pay, unmasked, expected] of [[null, 5, [null, 5]], [5, 6, [5, null]]]) {
    const kept = plain({ pay, pay_unmasked: unmasked });
    assert.deepEqual([kept.pay, kept.pay_unmasked], expected);
  }
  // The first mask moves a value the second one's filter names: it is matched before the move.
  const low = rowMasker([masks[0], { ...masks[1], rows: { pay: { lt: 100 } } }], all)({ pay: 50, bonus: 7 });
  assert.deepEqual([low.pay, low.pay_unmasked, low.bonus, low.bonus_unmasked], [null, 50, 7, null]);
});

// Cards masked in the rows marked secret, as rust/jazmin/tests/update.rs and the .NET MasksTests have them.
function cardsFile(sortedBy) {
  const owner = JazminKey.generate();
  const bob = owner.createAccessKey();
  const file = path.join(tmpDir(), 'cards.jzm');
  write(file, [{ id: 1, card: 'x1111', kind: 'secret' }, { id: 2, card: 'x2222', kind: 'open' }], {
    columns: [
      { name: 'id', type: 'int' }, { name: 'card', type: 'string', mask: { lock: 'cards', show: { last: 2 }, rows: { kind: 'secret' } } }, { name: 'kind', type: 'string' },
    ],
    key: owner, access: { grants: [{ key: bob }] }, locks: { cards: { password: 'pw', iterations: ITERATIONS } }, ...(sortedBy ? { sortedBy } : {}),
    package: { edit: { key: ['id'], columns: ['card', 'kind'], add: true } },
  });
  const card = (id) => {
    const reader = open(file, { key: owner });
    try {
      const row = [...reader.rows()].find((r) => Number(r.id) === id);
      return [row.card, row.card_shown, row.card_unmasked].map((v) => v ?? '-').join(' ');
    } finally {
      reader.close();
    }
  };
  return { owner, bob, file, card };
}

const CARD_CHANGES = [
  ['a masked value', { set: { card: 'y3333' }, where: { id: 1 } }, 1, 'y3333 ••••33 -'],
  ['a value not masked', { set: { card: 'y3333' }, where: { id: 2 } }, 2, '- - y3333'],
  ['no value, masked', { set: { card: null }, where: { id: 1 } }, 1, '- - -'],
  ['no value, not masked', { set: { card: null }, where: { id: 2 } }, 2, '- - -'],
  ['now masked', { set: { kind: 'secret' }, where: { id: 2 } }, 2, 'x2222 ••••22 -'],
  ['no longer masked', { set: { kind: 'open' }, where: { id: 1 } }, 1, '- - x1111'],
  ['a new value, now masked', { set: { kind: 'secret', card: 'y3333' }, where: { id: 2 } }, 2, 'y3333 ••••33 -'],
  ['moved and masked', { set: { id: 8, kind: 'secret' }, where: { id: 2 } }, 8, 'x2222 ••••22 -'],
  ['moved and emptied', { set: { id: 8, card: null }, where: { id: 2 } }, 8, '- - -'],
  ['added in the other column', { insert: [{ id: 3, card: null, kind: 'secret', card_unmasked: 'z4444' }] }, 3, 'z4444 ••••44 -'],
  ['given again, now masked', { upsert: [{ id: 2, card: null, kind: 'secret', card_unmasked: 'x2222' }], keyColumns: ['id'] }, 2, 'x2222 ••••22 -'],
  ['emptied with a new mask', { set: { card: null }, where: { id: 2 }, masks: { card: { lock: 'cards', rows: { kind: 'secret' } } } }, 2, '- - -'],
];

test("an update masks a changed row by the mask's rows, and an empty value leaves no old one", () => {
  for (const sortedBy of [undefined, ['id']]) {
    for (const [what, changes, id, expected] of CARD_CHANGES) {
      const { owner, file, card } = cardsFile(sortedBy);
      update(file, { key: owner, ...changes });
      assert.equal(card(id), expected, `${what}${sortedBy ? ', sorted' : ''}`);
    }
  }
});

test("an append and a change file mask rows by the mask's rows too", () => {
  const { owner, bob, file, card } = cardsFile();
  append(file, { key: owner, upsert: [{ id: 2, card: null, kind: 'secret', card_unmasked: 'x2222' }], keyColumns: ['id'] });
  assert.equal(card(2), 'x2222 ••••22 -');
  const send = (update) => {
    const reader = asKey(file, bob);
    reader.unlock('cards', { password: 'pw' });
    const change = writeChanges(reader, { update: [update] });
    reader.close();
    const done = applyChanges(file, change, { key: owner });
    assert.deepEqual([done.updated, done.conflicts, done.refused], [1, [], []]);
  };
  send({ id: 2, kind: 'open' });
  assert.equal(card(2), '- - x2222');
  send({ id: 2, kind: 'secret' });
  assert.equal(card(2), 'x2222 ••••22 -');
  send({ id: 2, kind: 'open' });
  send({ id: 2, card: null });
  assert.equal(card(2), '- - -');
});

test('a column masked in some rows only does not identify a row', () => {
  const { owner, file } = cardsFile();
  const before = fs.readFileSync(file);
  for (const name of ['card', 'card_unmasked']) {
    const given = { key: owner, upsert: [{ id: 9, card: 'x2222', kind: 'open' }], keyColumns: [name] };
    assert.throws(() => update(file, given), /masked in some rows only/);
    assert.throws(() => append(file, given), /masked in some rows only/);
  }
  assert.ok(fs.readFileSync(file).equals(before));
  // Unmasked in the same update, it does, and filters find its values.
  update(file, { key: owner, upsert: [{ id: 9, card: 'x2222', kind: 'open' }], keyColumns: ['card'], delete: { card: 'x1111' }, masks: { card: null } });
  const reader = open(file, { key: owner });
  assert.deepEqual([...reader.rows()].map((r) => [Number(r.id), r.card]), [[9, 'x2222']]);
  reader.close();
});

test('an update unmasks a column for the keys that had it masked, folding its shown and unmasked columns back', () => {
  const { keys, file, owner } = staffFile();
  update(file, { key: owner, masks: { account: null, salary: null } });
  const r = asKey(file, keys.staff);
  assert.deepEqual(r.columns.map((c) => c.name), ['id', 'dept', 'name', 'account', 'salary', 'email_shown']);
  assert.deepEqual(r.masked.map((m) => m.column), ['email']);
  assert.deepEqual([...r.rows()].map((x) => [x.account, x.salary]), [['4821 0393 7712 4821', '52000.00'], ['1111 2222 3333 4444', '61000.50'], ['9', null]]);
  r.close();
  const noMask = asKey(file, keys.noMask);
  assert.ok(!noMask.columns.some((c) => ['account', 'salary'].includes(c.name)), 'a key that never had the columns still has not');
  noMask.close();
  const o = open(file, { key: owner });
  assert.deepEqual(o.masked.map((m) => m.column), ['email']);
  assert.deepEqual(o.writerFeatures.sort(), ['file-locks', 'masked-columns']);
  o.close();
  assert.throws(() => update(file, { key: owner, masks: { account: null } }), /column 'account' isn't masked/);
});

test('an update masks a column anew for the keys that saw it, in a named group or the default one', () => {
  const owner = JazminKey.generate();
  const [contact, other] = [owner.createAccessKey(), owner.createAccessKey()];
  const file = path.join(tmpDir(), 'people.jzm');
  write(file, [{ id: 1, name: 'Ann', phone: '082 555 1234', email: 'ann@example.com' }, { id: 2, name: 'Ben', phone: '083 555 9876', email: 'ben@example.org' }], {
    columns: [{ name: 'id', type: 'int' }, { name: 'name', type: 'string' }, { name: 'phone', type: 'string' }, { name: 'email', type: 'string' }],
    key: owner, access: { columnGroups: { contact: ['phone'] }, grants: [{ key: contact, columns: ['*', 'contact'] }, { key: other, columns: ['*'] }] },
  });
  update(file, {
    key: owner, locks: { pay: { password: 'pw', iterations: ITERATIONS } },
    masks: { phone: { lock: 'pay', show: { last: 4 } }, email: { lock: 'pay', show: { keepFormat: true } } },
  });
  const a = asKey(file, contact);
  assert.deepEqual(a.masked.map((m) => m.column), ['phone', 'email']);
  assert.deepEqual([...a.rows()].map((x) => [x.phone_shown, x.email_shown]), [['••••1234', 'a••@example.com'], ['••••9876', 'b••@example.org']]);
  a.unlock('pay', { password: 'pw' });
  assert.deepEqual([...a.rows()].map((x) => x.phone), ['082 555 1234', '083 555 9876']);
  a.close();
  const b = asKey(file, other);
  assert.deepEqual(b.masked.map((m) => m.column), ['email'], 'phone stays out of reach of a key without its group; email was in the default group');
  b.close();
  // Given again with another rule: the shown values follow it.
  update(file, { key: owner, masks: { phone: { lock: 'pay', show: { first: 3, last: 2 } } } });
  const again = asKey(file, contact);
  assert.deepEqual([...again.rows()].map((x) => x.phone_shown), ['082••••34', '083••••76']);
  again.close();
  assert.throws(() => update(file, { key: owner, masks: { nope: { lock: 'pay' } } }), /masks: no column 'nope'/);
  const plain = path.join(tmpDir(), 'plain.jzm');
  write(plain, [{ id: 1 }], { columns: [{ name: 'id', type: 'int' }] });
  assert.throws(() => update(plain, { masks: {} }), /masks need a shared file/);
});

// What a key sees of each table: its columns, then its masked ones, marked.
function seen(file, key) {
  const reader = asKey(file, key);
  try {
    return Object.fromEntries(reader.tables.map((table) => {
      const r = reader.openTable(table);
      return [table, [...r.columns.map((c) => c.name), ...r.masked.map((m) => `${m.column}*`)].join(' ')];
    }));
  } finally {
    reader.close();
  }
}

// Two tables with cards, for a key with the given column groups.
function twoTables(groups, granted) {
  const owner = JazminKey.generate();
  const bob = owner.createAccessKey();
  const file = path.join(tmpDir(), 'two.jzm');
  const cols = [{ name: 'id', type: 'int' }, { name: 'card', type: 'string' }, { name: 'note', type: 'string' }];
  const row = { id: 1, card: 'x1111', note: 'n' };
  write(file, { t: [row], u: [row] }, {
    tables: ['t', 'u'].map((name) => ({ name, columns: cols, columnGroups: groups[name] })),
    key: owner, access: { grants: [{ key: bob, columns: granted }] }, locks: { cards: { password: 'pw', iterations: ITERATIONS } },
  });
  return { owner, bob, file };
}

test('a column masked, unmasked and masked again stays with the keys that had it', () => {
  const { owner, bob, file } = twoTables({}, ['*']);
  const mask = { lock: 'cards', show: { last: 2 } };
  const plain = 'id card note';
  const masked = 'id note card_shown card*'; // until its lock opens, the column is listed as masked only
  const steps = [[mask, masked], [null, plain], [mask, masked], [{ lock: 'cards' }, 'id note card*'], [null, plain], [mask, masked]];
  for (const [card, t] of steps) {
    update(file, { key: owner, tables: { t: { masks: { card } } } });
    const now = seen(file, bob);
    assert.deepEqual([now.t, now.u], [t, plain], JSON.stringify(card));
  }
});

test('masking every column of a group in one table leaves the group of the other table to its keys', () => {
  const mask = { lock: 'cards', show: { last: 2 } };
  const { owner, bob, file } = twoTables({ t: { priv: ['card'] }, u: { priv: ['card', 'note'] } }, ['*', 'priv']);
  update(file, { key: owner, tables: { t: { masks: { card: mask } } } });
  assert.deepEqual(seen(file, bob).u, 'id card note');
  assert.match(seen(file, bob).t, /card\*/);
  // Gone from the only table that has it, it is no longer named.
  const { owner: own, bob: key, file: last } = twoTables({ t: { priv: ['card'] } }, ['*', 'priv']);
  update(last, { key: own, tables: { t: { masks: { card: mask } } } });
  const reader = open(last, { key: own });
  assert.deepEqual(reader.access.grants[0].columns.includes('priv'), false);
  reader.close();
  assert.match(seen(last, key).t, /card\*/);
  // A table added in the same update that has the group keeps it named.
  const added = twoTables({ t: { priv: ['card'] } }, ['*', 'priv']);
  update(added.file, {
    key: added.owner, tables: { t: { masks: { card: mask } } },
    addTables: [{ name: 'v', columns: [{ name: 'id', type: 'int' }, { name: 'pin', type: 'string' }], columnGroups: { priv: ['pin'] }, rows: [{ id: 1, pin: '1' }] }],
  });
  assert.equal(seen(added.file, added.bob).v, 'id pin');
});

test('an update that unmasks a column sets a sort column by its values, masked or not', () => {
  for (const sortRunRows of [undefined, 1]) {
    for (const [where, ids] of [[{ card: 'x1111' }, [2, 9]], [{ card: 'x2222' }, [1, 9]], [{ card: { in: ['x1111', 'x2222'] } }, [9, 9]], [{ card: 'none' }, [1, 2]]]) {
      for (const card of [null, { lock: 'cards', show: { last: 2 } }]) {
        const { owner, file } = cardsFile(['id']);
        const stages = new Set();
        const done = update(file, { key: owner, set: { id: 9 }, where, masks: { card }, sortRunRows, onProgress: (p) => stages.add(p.stage) });
        const reader = open(file, { key: owner });
        const what = JSON.stringify([where, card, sortRunRows]);
        assert.deepEqual([...reader.rows()].map((r) => Number(r.id)), ids, what);
        assert.deepEqual([...reader.rows()].map((r) => r.card).sort(), ['x1111', 'x2222'], what);
        const moved = ids.filter((id) => id === 9).length;
        assert.equal(done.updated, moved, what);
        assert.equal(stages.has('sort'), moved > (sortRunRows ?? 2), `more rows than are held in memory are sorted: ${what}`);
        reader.close();
      }
    }
  }
  // A new sort order in the same update, for a mask that goes, is given again or is new; in memory and in runs on disk.
  const mask = { lock: 'cards', show: { last: 2 } };
  for (const [masks, sortRunRows] of [{ card: null }, { card: mask }, { kind: mask }].flatMap((m) => [[m], [m, 1]])) {
    const { owner, file } = cardsFile();
    update(file, { key: owner, sortedBy: ['id'], insert: [{ id: 0, card: 'x3333', kind: 'open' }], masks, sortRunRows });
    const reader = open(file, { key: owner });
    const card = masks.kind ? 'card_unmasked' : 'card'; // a mask of the file that stays keeps its columns
    assert.deepEqual([...reader.rows()].map((r) => [Number(r.id), r[card], r.kind]), [[0, 'x3333', 'open'], [1, masks.kind ? null : 'x1111', 'secret'], [2, 'x2222', 'open']]);
    reader.close();
  }
  // A row that matches and is deleted or given again in the same update is not moved.
  const { owner, file } = cardsFile(['id']);
  const both = { card: { in: ['x1111', 'x2222'] } };
  update(file, { key: owner, set: { id: 9 }, where: both, delete: { card: 'x2222' }, upsert: [{ id: 1, card: 'x5555', kind: 'open' }], keyColumns: ['id'], masks: { card: null } });
  const reader = open(file, { key: owner });
  assert.deepEqual([...reader.rows()].map((r) => [Number(r.id), r.card]), [[1, 'x5555']]);
  reader.close();
});

test('exports give each masked column as one column: what it shows until unlocked and revealed, then its values', () => {
  const { keys, file } = staffFile();
  const r = asKey(file, keys.staff);
  const csv = (options) => toCSV(r, options).trim().split(/\r?\n/);
  assert.deepEqual(csv(), [
    'id,dept,name,account,email,salary',
    '1,A,Ann,•••• •••• •••• 4821,t•••••@example.com,52000.00',
    '2,A,Ben,•••• •••• •••• 4444,b••@example.org,••••',
    '3,B,Cas,9,,••••',
  ]);
  assert.deepEqual(JSON.parse(toJSON(r))[1], { id: 2, dept: 'A', name: 'Ben', account: '•••• •••• •••• 4444', email: 'b••@example.org', salary: '••••' });
  r.unlock('pay', { password: 'pw' });
  assert.deepEqual(csv().slice(1), [
    '1,A,Ann,4821 0393 7712 4821,thandi@example.com,52000.00', '2,A,Ben,1111 2222 3333 4444,ben@example.org,••••', '3,B,Cas,9,,••••',
  ], 'unlocked: account and email; salary has its own lock');
  assert.deepEqual(csv({ revealMasked: false }).slice(1, 2), ['1,A,Ann,•••• •••• •••• 4821,t•••••@example.com,52000.00'], 'not revealed: as before');
  assert.deepEqual(csv({ revealMasked: ['email'] }).slice(1, 2), ['1,A,Ann,•••• •••• •••• 4821,thandi@example.com,52000.00'], 'only the columns asked for');
  assert.deepEqual(csv({ select: ['name', 'account'] }), ['name,account', 'Ann,4821 0393 7712 4821', 'Ben,1111 2222 3333 4444', 'Cas,9']);
  // The columns come in the order asked, in every format, merged or as stored.
  assert.deepEqual(csv({ select: ['account', 'id', 'name'] }), ['account,id,name', '4821 0393 7712 4821,1,Ann', '1111 2222 3333 4444,2,Ben', '9,3,Cas']);
  assert.deepEqual(csv({ select: ['name', 'id'], masked: 'raw' }), ['name,id', 'Ann,1', 'Ben,2', 'Cas,3']);
  assert.deepEqual(Object.keys(JSON.parse(toJSON(r, { select: ['salary', 'name', 'id'] }))[0]), ['salary', 'name', 'id']);
  assert.match(toXML(r, { select: ['name', 'id'] }), /<row><name>Ann<\/name><id>1<\/id><\/row>/);
  assert.deepEqual(maskedView(r, ['salary', 'id']).columns.map((c) => c.name), ['salary', 'id']);
  // A name the view does not have is refused: an unknown one, and a shown or an unmasked column.
  for (const name of ['nope', 'account_shown', 'salary_unmasked']) {
    const refused = (e) => e instanceof JazminValidationError && e.message === `Unknown column '${name}'`;
    assert.throws(() => toCSV(r, { select: ['id', name] }), refused, name);
    assert.throws(() => maskedView(r, [name]), refused, name);
  }
  assert.throws(() => toCSV(r, { select: ['id', 'nope'], masked: 'raw' }), /Unknown column 'nope'/);
  assert.match(toXML(r), /<row><id>2<\/id><dept>A<\/dept><name>Ben<\/name><account>1111 2222 3333 4444<\/account><email>ben@example.org<\/email><salary>••••<\/salary><\/row>/);
  assert.deepEqual(csv({ masked: 'raw' })[0], 'id,dept,name,account,email,account_shown,email_shown,salary_unmasked', 'as stored');
  assert.throws(() => toCSV(r, { masked: 'hide' }), /masked is 'merge'/);
  r.close();
});

test('masks are checked', () => {
  const owner = JazminKey.generate();
  const access = { grants: [{ key: owner.createAccessKey() }] };
  const base = { key: owner, access, locks: { pay: { password: 'pw', iterations: ITERATIONS } } };
  const col = (mask) => [{ name: 'id', type: 'int' }, { name: 'account', type: 'string', mask }];
  assert.throws(() => write(null, [], { columns: col({ lock: 'pay' }), key: owner }), /masked columns need an access-controlled file/);
  assert.throws(() => write(null, [], { ...base, columns: col({ lock: 'nope' }) }), /Column 'account': mask: no lock 'nope' \(locks: pay\)/);
  assert.throws(() => write(null, [], { ...base, columns: col({}) }), /needs the lock that opens it/);
  assert.throws(() => write(null, [], { ...base, columns: col({ lock: 'pay', show: { last: 99 } }) }), /show.last must be a whole number from 0 to 64/);
  assert.throws(() => write(null, [], { ...base, columns: col({ lock: 'pay', show: { column: 'label' } }) }), /show.column 'label' is not a column/);
  assert.throws(() => write(null, [], { ...base, columns: col({ lock: 'pay', hide: true }) }), /unknown option 'hide'/);
  assert.throws(() => write(null, [], { ...base, columns: [...col({ lock: 'pay', show: { last: 4 } }), { name: 'account_shown', type: 'string' }] }),
    /a column 'account_shown' is there already/);
  assert.throws(() => write(null, [], { ...base, access: { ...access, columnGroups: { money: ['account'] } }, columns: col({ lock: 'pay' }) }), /in two column groups/);
  assert.throws(() => write(null, [], { ...base, columns: col({ lock: 'pay' }), locks: { pay: null } }), /no lock 'pay' to remove|no lock 'pay'/);
  // A shown column the owner fills: no rule, the values as given.
  const own = write(null, [{ id: 1, account: '12345', label: 'Savings ending 45' }], {
    ...base, columns: [...col({ lock: 'pay', show: { column: 'label' } }), { name: 'label', type: 'string' }],
  });
  const r = open(own, { key: access.grants[0].key.toString(), accessState: false });
  assert.deepEqual([...r.rows()], [{ id: 1, label: 'Savings ending 45' }]);
  assert.equal(r.masked[0].shown, 'label');
  r.close();
});

// A mask's groups with other columns in them gave keys those columns (releases 1.7.0 to 1.8.7): refused, in any table.
const clashes = [
  ['mask.card', { t: { 'mask.card': ['note'] } }, { last: 2 }],
  ['mask.card.open', { t: { 'mask.card.open': ['note'] } }, { last: 2 }],
  ['mask.card.open', { t: { 'mask.card.open': ['note'] } }, undefined],
  ['mask.card', { u: { 'mask.card': ['note'] } }, { last: 2 }],
  ['mask.card', { u: { 'mask.card': ['card'] } }, { last: 2 }],
  ['mask.card.open', { u: { 'mask.card.open': ['note'] } }, { last: 2 }],
  ['mask.card.open', { u: { 'mask.card.open': ['note'] } }, undefined],
];
const cardColumns = (mask, name = 'card') => [{ name: 'id', type: 'int' }, { name, type: 'string', ...(mask ? { mask } : {}) }, { name: 'note', type: 'string' }];
const cardRow = { id: 1, card: 'x1111', note: 'private' };

test('a mask is refused when its column groups have other columns: no key is given those with it', () => {
  const owner = JazminKey.generate();
  const bob = owner.createAccessKey();
  const file = path.join(tmpDir(), 'clash.jzm');
  const base = { key: owner, access: { grants: [{ key: bob, columns: ['*'] }] }, locks: { pay: { password: 'pw', iterations: ITERATIONS } } };
  const tables = (groups, mask) => ['t', 'u'].map((name) => ({ name, columns: cardColumns(name === 't' ? mask : undefined), columnGroups: groups[name] }));
  const sees = (table) => {
    const r = open(fs.readFileSync(file), { key: bob.toString(), table, accessState: false });
    try {
      return [...r.rows()];
    } finally {
      r.close();
    }
  };
  const given = { t: [cardRow], u: [cardRow] };
  for (const [group, groups, show] of clashes) {
    const mask = { lock: 'pay', ...(show ? { show } : {}) };
    const [where] = Object.keys(groups);
    const refused = { name: 'JazminValidationError', message: `Column 'card': mask: the column group '${group}' that it needs has other columns, in table '${where}': give that group another name` };
    assert.throws(() => write(null, given, { ...base, tables: tables(groups, mask) }), refused);
    // In an update the file stays as it was, also when the group comes with a table added beside a masked column.
    write(file, given, { ...base, tables: tables(groups) });
    const before = fs.readFileSync(file);
    assert.throws(() => update(file, { key: owner, tables: { t: { masks: { card: mask } } } }), refused);
    assert.deepEqual(fs.readFileSync(file), before);
    if (where === 'u') {
      write(file, { t: [cardRow] }, { ...base, tables: tables(groups, mask).slice(0, 1) });
      assert.throws(() => update(file, { key: owner, addTables: [{ ...tables(groups)[1], rows: [cardRow] }] }), refused);
    }
  }
  // A file of one table, which has no name.
  assert.throws(() => write(null, [cardRow], { ...base, columns: cardColumns({ lock: 'pay' }), access: { ...base.access, columnGroups: { 'mask.card': ['note'] } } }),
    /the column group 'mask.card' that it needs has other columns: give/);
  // Another mask's group: the column 'card.open' would share that of what 'card' shows.
  for (const show of [{ last: 2 }, 'none']) {
    const both = [...cardColumns({ lock: 'pay', show }), { name: 'card.open', type: 'string', mask: { lock: 'pay' } }];
    assert.throws(() => write(null, [], { ...base, columns: both }), /the column group 'mask.card.open' that it needs has other columns/);
    assert.throws(() => write(null, { t: [], u: [] }, { ...base, tables: [{ name: 't', columns: cardColumns({ lock: 'pay', show }) }, { name: 'u', columns: cardColumns({ lock: 'pay' }, 'card.open') }] }),
      /the column group 'mask.card.open' that it needs has other columns, in table/);
  }
  // Other names are no matter, nor a masked group given with only the masked column in it.
  write(file, given, { ...base, tables: tables({ t: { 'mask.card': ['card'], cards: ['note'] }, u: { 'mask.note': ['note'] } }, { lock: 'pay', show: { last: 2 } }) });
  assert.deepEqual([sees('t'), sees('u')], [[{ id: 1 }], [{ id: 1, card: 'x1111' }]]);
});

test('a file of an earlier release whose mask shares a column group is still updated and appended to', () => {
  const keys = JSON.parse(fs.readFileSync(new URL('../../spec/fixtures/keys.json', import.meta.url), 'utf8'));
  const file = path.join(tmpDir(), 'old.jzm');
  fs.copyFileSync(new URL('../../spec/fixtures/updates/js-1.8.7-mask-group-clash.jzm', import.meta.url), file);
  const sees = (table) => {
    const r = open(fs.readFileSync(file), { key: keys.bob, table, accessState: false });
    try {
      return [...r.rows()].map((x) => Object.values(x).join(' '));
    } finally {
      r.close();
    }
  };
  update(file, { key: keys.key, table: 't', insert: [{ ...cardRow, id: 2 }] });
  append(file, { key: keys.key, table: 'u', insert: [{ ...cardRow, id: 2 }] });
  compact(file, { key: keys.key });
  assert.deepEqual([sees('t'), sees('u')], [['1 t ••••11', '2 private ••••11'], ['1 x1111 u', '2 x1111 private']]);
  // Its mask given again is checked.
  assert.throws(() => update(file, { key: keys.key, tables: { t: { masks: { card: { lock: 'cards' } } } } }), /'mask.card.open' that it needs has other columns, in table 'u'/);
  // With the mask, keys lose its open group, in every table: they may have been given it by the mask only.
  update(file, { key: keys.key, tables: { t: { masks: { card: null } } } });
  assert.deepEqual([sees('t'), sees('u')], [['1 x1111 t', '2 x1111 private'], ['1 x1111', '2 x1111']]);
});

test('removing a mask that shows nothing takes its open group from keys too, in every table', () => {
  const keys = JSON.parse(fs.readFileSync(new URL('../../spec/fixtures/keys.json', import.meta.url), 'utf8'));
  const file = path.join(tmpDir(), 'old.jzm');
  fs.copyFileSync(new URL('../../spec/fixtures/updates/js-1.8.7-mask-group-clash-bare.jzm', import.meta.url), file);
  assert.deepEqual(seen(file, keys.bob), { t: 'id note card*', u: 'id card note' }, 'note of u was never granted');
  update(file, { key: keys.key, tables: { t: { masks: { card: null } } } });
  assert.deepEqual(seen(file, keys.bob), { t: 'id card note', u: 'id card' });
});

test("an unlock reaches the readers of the file's other tables, opened before it", () => {
  const owner = JazminKey.generate();
  const key = owner.createAccessKey();
  const file = write(null, { notes: [{ n: 1 }], people: rows }, {
    tables: [{ name: 'notes', columns: [{ name: 'n', type: 'int' }] }, { name: 'people', columns }],
    key: owner, access: { grants: [{ key }] },
    locks: { pay: { password: 'pw', iterations: ITERATIONS }, hr: { online: true } },
  });
  const notes = open(file, { key: key.toString(), accessState: false });
  const people = notes.openTable('people');
  assert.deepEqual(notes.masked, []);
  assert.equal(people.masked.length, 3);
  assert.ok(!people.columns.some((c) => c.name === 'account'));
  notes.unlock('pay', { password: 'pw' });
  assert.deepEqual([...people.rows()].map((x) => x.account), ['4821 0393 7712 4821', '1111 2222 3333 4444', '9']);
  people.close();
  notes.close();
});

test('the package says how viewers show revealed values, by column; checked', () => {
  const owner = JazminKey.generate();
  const base = {
    columns, key: owner, access: { grants: [{ key: owner.createAccessKey() }] },
    locks: { pay: { password: 'pw', iterations: ITERATIONS }, hr: { online: true } }, files: [{ path: 'index.html', content: '<p>Staff</p>' }],
  };
  const bytes = write(null, rows, { ...base, package: { entry: 'index.html', masks: { salary: { reveal: 'column', seconds: 0, whenHidden: true, idleSeconds: 120, export: false } } } });
  assert.deepEqual(open(bytes, { key: owner }).package.masks, { salary: { reveal: 'column', seconds: 0, whenHidden: true, idleSeconds: 120, export: false } });
  assert.throws(() => write(null, rows, { ...base, package: { masks: { salary: { export: 'no' } } } }), /package.masks.salary.export: true or false/);
  assert.throws(() => write(null, rows, { ...base, package: { masks: { salary: { reveal: 'all' } } } }), /package.masks.salary.reveal: 'value' or 'column'/);
  assert.throws(() => write(null, rows, { ...base, package: { masks: { salary: { seconds: -1 } } } }), /a whole number of seconds from 0 to 86400/);
  assert.throws(() => write(null, rows, { ...base, package: { masks: { salary: { blur: true } } } }), /unknown setting 'blur'/);
});
