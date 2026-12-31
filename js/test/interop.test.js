// Reads every fixture in spec/fixtures (written by JS and by .NET) and checks it
// against the shared dataset, so both implementations stay byte-compatible.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { JazminAccessKey, JazminKey, JazminKeyError, append, applyChanges, issueUnlockToken, listFileUnlockTokens, open, toJSON, update } from '../src/index.js';
import { APPEND_STATE } from '../src/reader.js';
import {
  ACCESS_VIEWS, COUNTRY_COLUMNS, COUNTRY_VIEWS, DOCUMENT_FILES, DOCUMENT_PACKAGE, EDIT_AFTER, EDIT_SETTINGS, FILES_VIEWS, FIXTURE_EXPIRY, FIXTURE_PACKAGE, PARTITIONS_SPLIT, PARTITION_VIEWS, appendedLive,
  DECIMAL_COLUMNS, DECIMAL_GROUPS, NESTED_COLUMNS, NESTED_GROWN_SPLIT, countryRows, fixtureFiles, fromCanonical, nestedRowBefore, regroupedOrder, toCanonical,
} from './fixture-helpers.js';

const dir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../spec/fixtures');
const dataset = JSON.parse(fs.readFileSync(path.join(dir, 'dataset.json'), 'utf8'));
const keys = JSON.parse(fs.readFileSync(path.join(dir, 'keys.json'), 'utf8'));
const exportShape = JSON.parse(fs.readFileSync(path.join(dir, 'shape.json'), 'utf8'));
const expectedShape = JSON.parse(fs.readFileSync(path.join(dir, 'shape-expected.json'), 'utf8'));
const linkShape = JSON.parse(fs.readFileSync(path.join(dir, 'shape-links.json'), 'utf8'));
const expectedLinks = JSON.parse(fs.readFileSync(path.join(dir, 'shape-links-expected.json'), 'utf8'));

function optionsFor(file) {
  if (file.endsWith('-key.jzm')) return { key: keys.key };
  if (file.endsWith('-password.jzm')) return { password: keys.password };
  return {};
}

// The shared dataset's files (nested and edit fixtures have tables of their own, checked below).
const files = fs.readdirSync(dir).filter((f) => f.endsWith('.jzm') && !f.endsWith('-access.jzm') && !f.includes('-enriched') && !f.includes('-nested') && !f.includes('-decimals') && !f.includes('-edit-') && !f.includes('-update-') && !f.includes('-versioned'));
// The files with masked columns give other columns to each key: the conformance suite reads them (shared/masks).
const accessFiles = fs.readdirSync(dir).filter((f) => f.endsWith('-access.jzm') && !f.includes('-masks-'));
/** Dataset rows a fixture should contain: appended fixtures have rows with id < 10 deleted; regrouped ones are reordered. */
const liveRows = (file) => {
  if (file.includes('-regrouped')) return regroupedOrder(dataset.rows, (r) => r.country);
  if (file.includes('-many-partitions')) return dataset.rows.slice(0, PARTITIONS_SPLIT[1]).filter(appendedLive);
  return file.includes('-appended') ? dataset.rows.filter(appendedLive) : dataset.rows;
};

// rust-access.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) with the same grants.
const viewsOf = (file) => (file.includes('-many-partitions') ? PARTITION_VIEWS : ACCESS_VIEWS);

for (const file of accessFiles) {
  for (const [keyName, visible, hidden] of viewsOf(file)) {
    test(`interop: ${file} opened with the ${keyName === 'key' ? 'owner' : keyName} key shows exactly its grant`, () => {
      const options = { key: keys[keyName], accessState: false };
      if (keyName === 'carol') options.unlockToken = issueUnlockToken(path.join(dir, file), keys.key, JazminAccessKey.parse(keys.carol));
      const reader = open(path.join(dir, file), options);
      try {
        if (keyName === 'carol' || keyName === 'erin') {
          assert.deepEqual([reader.access.online, reader.access.expires], [keyName === 'carol', FIXTURE_EXPIRY]);
        }
        const columns = dataset.columns.filter((c) => !hidden.includes(c.name));
        assert.deepEqual(reader.columns.map((c) => c.name), columns.map((c) => c.name));
        const live = liveRows(file);
        const expected = live.filter(visible).map((r) => Object.fromEntries(columns.map((c) => [c.name, r[c.name]])));
        assert.deepEqual([...reader.rows()].map((r) => toCanonical(columns, r)), expected);
        assert.equal(reader.hiddenRowCount, live.length - expected.length);
      } finally {
        reader.close();
      }
    });
  }
}

// rust-appended-access.jzm: the Rust core wrote 400 rows of rust-access.jzm's dataset and grants, then appended the
// rest as their owner and deleted ids < 10 (rust/jazmin, tests/append.rs). Each key's view is checked above.
test('interop: rust-appended-access.jzm, which the Rust core appended to as the owner, is signed and found by its indexes', () => {
  const reader = open(path.join(dir, 'rust-appended-access.jzm'), { key: keys.key });
  const ours = open(path.join(dir, 'js-appended-access.jzm'), { key: keys.key });
  try {
    const verified = reader.verify();
    assert.equal(verified.checkedBy, 'signature');
    assert.equal(reader.appendCount, 1);
    assert.deepEqual(reader.indexes, ours.indexes);
    for (const filter of [{ id: 450 }, { id: 5 }, { name: { startsWith: 'Person 49' } }, { country: 'ZA' }, { active: true }]) {
      assert.equal(reader.explain(filter).strategy, 'index', JSON.stringify(filter));
      const found = [...reader.find(filter)];
      assert.ok(found.length > 0 || filter.id === 5, JSON.stringify(filter));
      assert.deepEqual(found, [...ours.find(filter)], JSON.stringify(filter));
    }
  } finally {
    reader.close();
    ours.close();
  }
});

// updates/rust-updated-access.jzm: js-access.jzm updated by the Rust core as its owner (rust/jazmin, tests/update.rs). The same
// update made here gives every key the same rows, and the same grants.
test('interop: updates/rust-updated-access.jzm is the update this library makes of js-access.jzm, rows and grants', (t) => {
  const made = path.join(dir, 'updates/rust-updated-access.jzm');
  if (!fs.existsSync(made)) return t.skip('run the Rust core tests with JAZMIN_WRITE_FIXTURES=1 to generate updates/rust-updated-access.jzm');
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-updated-'));
  try {
    const ours = path.join(folder, 'ours.jzm');
    fs.copyFileSync(path.join(dir, 'js-access.jzm'), ours);
    const token = issueUnlockToken(ours, keys.key, keys.carol);
    update(ours, {
      key: keys.key,
      insert: [{ id: 501, name: 'Added', country: 'BW' }, { id: 502, name: 'Elsewhere', country: 'XX' }],
      upsert: [{ id: 100, name: 'Replaced', country: 'BW' }],
      keyColumns: ['id'],
      delete: { id: { lt: 10 } },
      metadata: { updatedBy: 'the Rust core' },
      revoke: [keys.bob],
      grant: [{ key: keys.sally, rows: ['BW'], columns: '*', label: 'Sally' }],
    });
    const seen = (file, options) => {
      const reader = open(file, options);
      try {
        return { rows: [...reader.rows()], columns: reader.columns, metadata: reader.metadata, indexes: reader.indexes };
      } finally {
        reader.close();
      }
    };
    // Carol's token is the one js-access.jzm gave: both updates keep her share.
    for (const options of [{ key: keys.key }, { key: keys.sally }, { key: keys.erin }, { key: keys.carol, unlockToken: token }]) {
      assert.deepEqual(seen(made, options), seen(ours, options));
    }
    const grants = (file) => {
      const reader = open(file, { key: keys.key });
      try {
        assert.equal(reader.verify().checkedBy, 'signature');
        return reader.access.grants;
      } finally {
        reader.close();
      }
    };
    assert.deepEqual(grants(made), grants(ours));
    assert.deepEqual(grants(made).map((g) => g.label), ['Sally', 'Carol', 'Erin']);
    assert.throws(() => open(made, { key: keys.bob }), /not been granted/);
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});

// updates/rust-updated-document-access.jzm: js-document-access.jzm updated by the Rust core as its owner. Each key sees the
// files, actions, pages, settings, shapes and limits that this library's own update of it gives.
test('interop: updates/rust-updated-document-access.jzm keeps what each key is told of the files, as this library does', () => {
  const made = path.join(dir, 'updates/rust-updated-document-access.jzm');
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-document-'));
  try {
    const ours = path.join(folder, 'ours.jzm');
    fs.copyFileSync(path.join(dir, 'updates/js-document-access.jzm'), ours);
    update(ours, {
      key: keys.key, insert: [{ id: 61, country: 'ZA', note: 'added', amount: 1 }], delete: { id: { lt: 4 } },
      grant: [{ key: keys.sally, label: 'Sally', rows: ['BW', 'NA'], columns: ['*'], files: ['B'] }],
    });
    const seen = (file, key) => {
      const reader = open(file, { key });
      try {
        return {
          rows: [...reader.rows()], files: reader.files, contents: reader.files.map((f) => reader.readFile(f.path).toString('utf8')),
          package: reader.package, shapes: reader.shapes, edit: reader.edit, grants: reader.access.grants,
          ...(key === keys.key ? { verified: reader.verify().checkedBy } : {}), // only the owner key checks a shared file whole
        };
      } finally {
        reader.close();
      }
    };
    for (const name of ['key', 'bob', 'sally', 'erin']) assert.deepEqual(seen(made, keys[name]), seen(ours, keys[name]), name);
    const pages = (name) => seen(made, keys[name]).files.filter((f) => f.page).map((f) => f.page.title);
    assert.deepEqual([pages('bob'), pages('sally')], [['Board pack'], []]);
    assert.deepEqual(seen(made, keys.bob).edit.columns, ['amount']);
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});

// updates/rust-updated-files-access.jzm: js-document-access.jzm with its stored files, settings and saved shapes changed
// by the Rust core as its owner. Each key sees what this library's own update of it gives.
test('interop: updates/rust-updated-files-access.jzm has the files, settings and shapes this library\'s own update gives', () => {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-document-'));
  try {
    const ours = path.join(folder, 'ours.jzm');
    fs.copyFileSync(path.join(dir, 'updates/js-document-access.jzm'), ours);
    update(ours, {
      key: keys.key, removeFiles: ['copy.html', 'empty.txt'],
      addFiles: [
        { path: 'report.html', content: '<h1>New report</h1>', groups: ['A', 'B'] },
        { path: 'notes/terms.txt', content: 'Terms for B', groups: ['B'], actions: { save: false } },
        { path: 'again.html', content: '<!doctype html><title>Claims</title><h1>Claims</h1>' },
      ],
      package: { entry: 'again.html', title: 'Claims 2026', files: ['data/'], edit: { key: ['id'], columns: ['amount'], add: true } },
      removeShapes: ['Amounts'],
      addShapes: [{ name: 'Notes', shape: { $rows: { note: 'note' } } }, { name: 'Ids', shape: { $rows: 'id' }, groups: ['B'], default: true }],
    });
    const seen = (file, key) => {
      const reader = open(file, { key });
      try {
        return {
          rows: [...reader.rows()], files: reader.files, contents: reader.files.map((f) => reader.readFile(f.path).toString('utf8')),
          package: reader.package, shapes: reader.shapes, edit: reader.edit, grants: reader.access.grants,
          ...(key === keys.key ? { verified: reader.verify().checkedBy } : {}), // only the owner key checks a shared file whole
        };
      } finally {
        reader.close();
      }
    };
    const made = path.join(dir, 'updates/rust-updated-files-access.jzm');
    for (const name of ['key', 'bob', 'sally', 'erin']) assert.deepEqual(seen(made, keys[name]), seen(ours, keys[name]), name);
    assert.deepEqual(seen(made, keys.bob).edit, { key: ['id'], columns: ['amount'], add: false, delete: false });
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});

test('interop: rust-access.jzm, which the Rust core shared, is signed by its owner and opens with its keys only', () => {
  const full = path.join(dir, 'rust-access.jzm');
  const reader = open(full, { key: keys.key });
  const ours = open(path.join(dir, 'js-access.jzm'), { key: keys.key });
  try {
    const verified = reader.verify();
    assert.equal(verified.checkedBy, 'signature');
    assert.equal(verified.unusedBytes, 0);
    assert.deepEqual(reader.indexes, ours.indexes);
    // What the owner reads of the file's sharing: the partition column, the column groups and their columns, the
    // partitions, and the grants, which are those the JavaScript writer's file has for the same keys: only the
    // share of Carol's online grant is each file's own.
    const { grants, ...shared } = reader.access;
    const { grants: theirs, ...expected } = ours.access;
    assert.deepEqual(shared, expected);
    assert.deepEqual(shared.groupColumns, { '*': ['id', 'name', 'country', 'score', 'joined', 'active', 'extra'], pii: ['balance', 'blob'] });
    assert.deepEqual(grants.map((g) => g.label), ['Bob', 'Sally', 'Carol', 'Erin']);
    const withoutShare = (list) => list.map(({ share, ...grant }) => grant);
    assert.deepEqual(withoutShare(grants), withoutShare(theirs));
    assert.deepEqual(grants.map((g) => [g.mode, g.expires]), [['offline', undefined], ['offline', undefined], ['online', FIXTURE_EXPIRY], ['offline', FIXTURE_EXPIRY]]);
    for (const filter of [{ id: 250 }, { name: { startsWith: 'Person 4' } }, { country: 'ZA' }, { active: true }]) {
      assert.equal(reader.explain(filter).strategy, 'index', JSON.stringify(filter));
      assert.deepEqual([...reader.rows({ filter })], [...ours.rows({ filter })], JSON.stringify(filter));
    }
  } finally {
    reader.close();
    ours.close();
  }
  // An access key reads the file with no index, and has the key its changes are sent back with (spec 7.8).
  for (const name of ['bob', 'sally', 'erin']) {
    const mine = open(full, { key: keys[name], accessState: false });
    const theirs = open(path.join(dir, 'js-access.jzm'), { key: keys[name], accessState: false });
    try {
      assert.deepEqual(mine.indexes, []);
      assert.deepEqual([...mine.rows({ filter: { score: { gte: 50 } } })], [...theirs.rows({ filter: { score: { gte: 50 } } })]);
      assert.deepEqual(mine.access, theirs.access);
      assert.equal(mine.submissionKey.export(), JazminKey.parse(keys.key).submissionKey(mine.access.keyId).export());
    } finally {
      mine.close();
      theirs.close();
    }
  }
  for (const options of [{}, { password: keys.password }, { key: JazminKey.generate() }]) {
    assert.throws(() => open(full, options), JazminKeyError, JSON.stringify(Object.keys(options)));
  }
  // Carol's key is an online key: alone it is told to get its token, and the token of another file opens nothing.
  assert.throws(() => open(full, { key: keys.carol, accessState: false }), { name: 'JazminUnlockRequiredError' });
  const another = issueUnlockToken(path.join(dir, 'js-access.jzm'), keys.key, JazminAccessKey.parse(keys.carol));
  assert.throws(() => open(full, { key: keys.carol, unlockToken: another, accessState: false }), JazminKeyError);
  // Both keys that expire are refused a millisecond after their time.
  const late = Date.parse(FIXTURE_EXPIRY) + 1;
  const token = issueUnlockToken(full, keys.key, JazminAccessKey.parse(keys.carol));
  assert.notEqual(token, another);
  assert.throws(() => open(full, { key: keys.carol, unlockToken: token, now: late, accessState: false }), { name: 'JazminAccessExpiredError' });
  assert.throws(() => open(full, { key: keys.erin, now: late, accessState: false }), { name: 'JazminAccessExpiredError' });
});

// Embedded files (format 1.3): same files, same per-key visibility, from any writer (the Rust core's: rust/jazmin,
// tests/writer.rs).
const expectedFiles = new Map(fixtureFiles().map((f) => [f.path, Buffer.from(f.content)]));
for (const writer of ['js', 'dotnet', 'rust']) {
  for (const [file, views] of [[`${writer}-files-key.jzm`, { key: FILES_VIEWS.key }], [`${writer}-files-access.jzm`, FILES_VIEWS]]) {
    for (const [keyName, paths] of Object.entries(views)) {
      test(`interop: ${file} opened with the ${keyName === 'key' ? 'owner' : keyName} key shows exactly its files`, (t) => {
        const full = path.join(dir, file);
        if (!fs.existsSync(full)) return t.skip(`run the ${writer === 'js' ? 'fixture script' : '.NET tests'} to generate ${file}`);
        const options = { key: keys[keyName], accessState: false };
        if (keyName === 'carol') options.unlockToken = issueUnlockToken(full, keys.key, JazminAccessKey.parse(keys.carol));
        const reader = open(full, options);
        try {
          assert.deepEqual(reader.files.map((f) => f.path).sort(), paths);
          for (const p of paths) assert.ok(reader.readFile(p).equals(expectedFiles.get(p)), p);
          assert.deepEqual(reader.package, FIXTURE_PACKAGE);
          assert.ok(reader.files.every((f) => f.actions === undefined)); // written before file actions
        } finally {
          reader.close();
        }
      });
    }
  }
}

// What only the owner reads of the Rust core's shared files with embedded files and saved shapes: each file's and
// each shape's groups (from the owner directory's fileGroups), and the grants with their file groups, as in the
// JavaScript writer's files. Another key is told no group's name.
for (const name of ['files-access', 'shapes-access']) {
  test(`interop: rust-${name}.jzm, written by the Rust core, gives its owner the groups and grants of js-${name}.jzm`, () => {
    const mine = open(path.join(dir, `rust-${name}.jzm`), { key: keys.key });
    const theirs = open(path.join(dir, `js-${name}.jzm`), { key: keys.key });
    try {
      assert.deepEqual(mine.files, theirs.files);
      assert.deepEqual(mine.shapes, theirs.shapes);
      assert.ok(mine.files.every((f) => Array.isArray(f.groups)) && mine.shapes.every((s) => Array.isArray(s.groups)));
      const withoutShare = (list) => list.map(({ share, ...grant }) => grant);
      assert.deepEqual(withoutShare(mine.access.grants), withoutShare(theirs.access.grants));
      assert.deepEqual(mine.access.grants.map((g) => g.files), name === 'files-access' ? [['template'], undefined, undefined, undefined] : [undefined, ['finance'], undefined, undefined]);
    } finally {
      mine.close();
      theirs.close();
    }
    for (const key of ['bob', 'sally']) {
      const reader = open(path.join(dir, `rust-${name}.jzm`), { key: keys[key], accessState: false });
      try {
        assert.ok(reader.files.every((f) => f.groups === undefined) && reader.shapes.every((s) => s.groups === undefined), key);
      } finally {
        reader.close();
      }
    }
  });
}

// Locked stored files (spec 6.8.1) written by the Rust core with the files, locks and unlock tokens of js-locks-access.jzm:
// each key lists the same files and locks, opens them with the same passwords and tokens, and reads the same bytes; the
// owner reads every lock's token, as a key service would, and they are the JavaScript file's.
// Masked columns (spec 7.6.8) written by the Rust core with the masks, locks and unlock tokens of js-masks-access.jzm:
// each key is told of the same masked columns and locks, and reads the same columns and rows, before and after it opens
// the locks it sees.
test('interop: rust-masks-access.jzm, written by the Rust core, masks what js-masks-access.jzm masks, with the same tokens', () => {
  const mine = path.join(dir, 'rust-masks-access.jzm');
  const theirs = path.join(dir, 'js-masks-access.jzm');
  const owner = JazminKey.parse(keys.key);
  const tokens = (file) => Object.fromEntries(listFileUnlockTokens(file, owner).map((t) => [t.lockId, t.token]));
  assert.deepEqual(tokens(mine), tokens(theirs));
  const { names, dates } = tokens(theirs);
  const opens = { scores: { password: 'see-scores' }, names: { unlockToken: names }, dates: { password: 'see-dates', unlockToken: dates } };
  for (const name of ['key', 'bob', 'sally', 'erin']) {
    const a = open(mine, { key: keys[name], accessState: false });
    const b = open(theirs, { key: keys[name], accessState: false });
    try {
      assert.deepEqual(a.writerFeatures, ['file-locks', 'masked-columns'], name);
      const same = (when) => {
        assert.deepEqual(a.columns, b.columns, `${name} ${when}`);
        assert.deepEqual(a.masked, b.masked, `${name} ${when}`);
        assert.deepEqual(a.locks, b.locks, `${name} ${when}`);
        assert.deepEqual([...a.rows()], [...b.rows()], `${name} ${when}`);
      };
      same('before');
      for (const lock of a.locks.filter((l) => !l.unlocked)) {
        a.unlock(lock.id, opens[lock.id]);
        b.unlock(lock.id, opens[lock.id]);
      }
      same('after');
    } finally {
      a.close();
      b.close();
    }
  }
});

// The owner directory of the Rust core's file tells a writer that rewrites the key slots which groups are masked (spec
// 7.6.8: maskedColumns, allColumns): after an append, each key is given the same masked columns as before, still masked.
test('interop: an append to rust-masks-access.jzm keeps its masked columns for every key', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-rust-masks-'));
  try {
    const file = path.join(tmp, 'masks.jzm');
    fs.copyFileSync(path.join(dir, 'rust-masks-access.jzm'), file);
    const masked = (name) => {
      const reader = open(file, { key: keys[name], accessState: false });
      try {
        return { masked: reader.masked.map((m) => [m.column, m.lock.id, m.lock.unlocked]), columns: reader.columns.map((c) => c.name) };
      } finally {
        reader.close();
      }
    };
    const before = Object.fromEntries(['key', 'bob', 'sally', 'erin'].map((name) => [name, masked(name)]));
    append(file, { key: keys.key, insert: [{ id: 1000n, name: 'Person 1000 Okafor', country: 'ZA', score: 1.5 }] });
    for (const name of ['key', 'bob', 'sally', 'erin']) assert.deepEqual(masked(name), before[name], name);
    const bob = open(file, { key: keys.bob, accessState: false });
    try {
      const added = [...bob.rows()].filter((r) => Number(r.id) === 1000);
      assert.deepEqual(added.map((r) => [r.name_shown, r.name_unmasked]), [['P••••or', null]]);
    } finally {
      bob.close();
    }
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

// updates/rust-appended-files-access.jzm: js-files-access.jzm appended to by the Rust core as its owner
// (rust/jazmin/tests/append.rs): files added, one of them for a group the file did not have, one replaced, one removed.
// This library makes the same append, and each key sees the same files in both; it appends to the Rust core's file too.
test('interop: updates/rust-appended-files-access.jzm has the stored files this library\'s own append gives', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-rust-files-'));
  try {
    const made = path.join(tmp, 'made.jzm');
    const mine = path.join(tmp, 'mine.jzm');
    fs.copyFileSync(path.join(dir, 'updates/rust-appended-files-access.jzm'), made);
    fs.copyFileSync(path.join(dir, 'js-files-access.jzm'), mine);
    const key = JazminKey.parse(keys.key);
    const pattern = fixtureFiles().find((f) => f.path === 'docs/za.bin').content;
    append(mine, {
      key,
      addFiles: [
        { path: 'docs/copy.bin', content: pattern, groups: ['ZA'] },
        { path: 'empty.txt', content: 'not empty now' },
        { path: 'news/all.txt', content: 'news', groups: ['news', 'template'] },
        { path: 'news/erin.txt', content: 'for the keys with every row', groups: ['news'] },
      ],
      removeFiles: ['docs/shared.bin'],
    });
    const seen = (file, name) => {
      const reader = open(file, { key: keys[name], accessState: false });
      try {
        return {
          files: reader.files.map((f) => ({ ...f, content: reader.readFile(f.path).toString('base64') })).sort((a, b) => (a.path < b.path ? -1 : 1)),
          package: reader.package, features: reader.writerFeatures, rows: [...reader.rows()],
        };
      } finally {
        reader.close();
      }
    };
    for (const name of ['key', 'bob', 'sally', 'erin']) assert.deepEqual(seen(made, name), seen(mine, name), name);
    const reader = open(made, { key });
    assert.equal(reader.verify().checkedBy, 'signature');
    reader.close();
    const size = fs.statSync(made).size;
    append(made, { key, addFiles: [{ path: 'again.bin', content: pattern, groups: ['template'] }], removeFiles: ['news/all.txt'] });
    assert.ok(fs.statSync(made).size - size < 20_000, 'the bytes the Rust core\'s file has are not stored again');
    const bob = seen(made, 'bob').files.map((f) => f.path);
    assert.deepEqual(bob, ['again.bin', 'docs/copy.bin', 'docs/za.bin', 'empty.txt', 'img/logo.svg', 'index.html']);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

// updates/rust-updated-locks-access.jzm and rust-updated-masks-access.jzm: the JavaScript fixtures with locks and with
// masked columns, updated by the Rust core as their owner (rust/jazmin/tests/update.rs). This library makes the same
// updates, and each key is told of the same locks, files and masked columns and reads the same, with its locks closed and
// with them open; the passwords and tokens given out before the update still open them. rust-appended-masks-access.jzm is
// appended to instead, with rows of a new partition among them: its key slots are written again.
for (const [done, kind] of [['updated', 'locks'], ['updated', 'masks'], ['appended', 'masks']]) {
  test(`interop: updates/rust-${done}-${kind}-access.jzm keeps the locks and masked columns, as this library does`, () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-rust-updated-'));
    try {
      const made = path.join(dir, `updates/rust-${done}-${kind}-access.jzm`);
      const source = path.join(dir, `js-${kind}-access.jzm`);
      const mine = path.join(tmp, 'mine.jzm');
      fs.copyFileSync(source, mine);
      const row = (id, country) => ({ id, name: `Person ${id} Okafor`, country, score: 1.5 });
      if (done === 'appended') append(mine, { key: keys.key, insert: [row(1000n, 'ZA'), row(1001n, 'XX'), row(-1n, 'XX')], delete: { id: { lt: 3 } } });
      else update(mine, {
        key: keys.key,
        insert: [{ id: 1000n, name: 'Person 1000 Okafor', country: 'ZA', score: 1.5 }, { id: -1n, name: 'Person -1 Okafor', country: 'ZA', score: 2.5 }],
        delete: { id: { lt: 3 } },
        set: { name: 'Renamed Person', score: 7.25 },
        where: { id: { in: [5, 150] } },
        revoke: [keys.bob],
        grant: [{ key: keys.erin, label: 'Erin', rows: '*', columns: '*' }],
      });
      const owner = JazminKey.parse(keys.key);
      const given = (file) => Object.fromEntries(listFileUnlockTokens(file, owner).map((t) => [t.lockId, t.token]));
      const tokens = given(source);
      assert.equal(Object.keys(tokens).length, 2);
      assert.deepEqual(given(made), tokens);
      const passwords = { contracts: 'open-contracts', board: 'board-password', scores: 'see-scores', dates: 'see-dates' };
      const seen = (file, name) => {
        const reader = open(file, { key: keys[name], accessState: false });
        try {
          const now = () => ({
            columns: reader.columns, masked: reader.masked, locks: reader.locks, rows: [...reader.rows()], features: reader.writerFeatures, package: reader.package,
            files: reader.files.map((f) => {
              let bytes = null;
              if (!reader.locks.some((l) => l.id === f.lock?.id && !l.unlocked)) bytes = reader.readFile(f.path).toString('base64');
              return { ...f, bytes };
            }),
          });
          const closed = now();
          for (const lock of reader.locks.filter((l) => !l.unlocked)) {
            reader.unlock(lock.id, { ...(passwords[lock.id] ? { password: passwords[lock.id] } : {}), ...(tokens[lock.id] ? { unlockToken: tokens[lock.id] } : {}) });
          }
          return { closed, open: now() };
        } finally {
          reader.close();
        }
      };
      for (const name of ['key', 'sally', 'erin', ...(done === 'appended' ? ['bob'] : [])]) {
        const theirs = seen(made, name);
        assert.deepEqual(theirs, seen(mine, name), name);
        // Appending gives no grant: Bob's has two of the masked columns, and Erin's none.
        assert.equal(theirs.open.locks.length, done === 'appended' ? { key: 3, sally: 3, bob: 2, erin: 0 }[name] : 3, name);
      }
      if (done === 'updated') assert.throws(() => seen(made, 'bob'), JazminKeyError);
      const check = open(made, { key: keys.key, accessState: false });
      try {
        check.verify();
      } finally {
        check.close();
      }
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });
}

test('interop: rust-locks-access.jzm, written by the Rust core, locks what js-locks-access.jzm locks, with the same tokens', () => {
  const mine = path.join(dir, 'rust-locks-access.jzm');
  const theirs = path.join(dir, 'js-locks-access.jzm');
  const owner = JazminKey.parse(keys.key);
  const tokens = (file) => Object.fromEntries(listFileUnlockTokens(file, owner).map((t) => [t.lockId, t.token]));
  assert.deepEqual(tokens(mine), tokens(theirs));
  const { payroll, board } = tokens(theirs);
  const opens = { contracts: { password: 'open-contracts' }, payroll: { unlockToken: payroll }, board: { password: 'board-password', unlockToken: board } };
  for (const name of ['key', 'bob', 'sally', 'erin']) {
    const a = open(mine, { key: keys[name], accessState: false });
    const b = open(theirs, { key: keys[name], accessState: false });
    try {
      assert.deepEqual(a.files, b.files, name);
      assert.deepEqual(a.locks, b.locks, name);
      assert.deepEqual(a.package, b.package, name);
      assert.deepEqual(a.writerFeatures, ['file-locks'], name);
      for (const lock of a.locks.filter((l) => !l.unlocked)) {
        a.unlock(lock.id, opens[lock.id]);
        b.unlock(lock.id, opens[lock.id]);
      }
      for (const f of a.files) assert.ok(a.readFile(f.path).equals(b.readFile(f.path)), `${name} ${f.path}`);
    } finally {
      a.close();
      b.close();
    }
  }
});

test('interop: rust-files-key.jzm, written by the Rust core, has the files and settings of js-files-key.jzm', () => {
  const reader = open(path.join(dir, 'rust-files-key.jzm'), { key: keys.key });
  const ours = open(path.join(dir, 'js-files-key.jzm'), { key: keys.key });
  try {
    const verified = reader.verify();
    assert.equal(verified.unusedBytes, 0);
    const listed = (r) => r.files.map((f) => [f.path, f.type, f.size, f.sha256, f.actions]).sort();
    assert.deepEqual(listed(reader), listed(ours));
    assert.deepEqual(reader.files.map((f) => f.path).sort(), FILES_VIEWS.key);
    for (const p of FILES_VIEWS.key) assert.ok(reader.readFile(p).equals(expectedFiles.get(p)), p);
    // The same bytes under two paths are stored once: the file is not 600,000 bytes larger than the other.
    assert.ok(fs.statSync(path.join(dir, 'rust-files-key.jzm')).size < fs.statSync(path.join(dir, 'js-files-key.jzm')).size + 100_000);
    assert.deepEqual(reader.package, FIXTURE_PACKAGE);
    assert.deepEqual(reader.indexes, ours.indexes);
    assert.deepEqual([...reader.rows()], [...ours.rows()]);
    assert.equal(reader.explain({ id: 250 }).strategy, 'index');
  } finally {
    reader.close();
    ours.close();
  }
  assert.throws(() => open(path.join(dir, 'rust-files-key.jzm'), { key: JazminKey.generate() }), JazminKeyError);
});

// A document (format 1.4): what viewers may do with its files, and its page settings, from either writer.
for (const writer of ['js', 'dotnet', 'rust']) {
  test(`interop: ${writer}-document-key.jzm has its files' actions and its page settings`, (t) => {
    const full = path.join(dir, `${writer}-document-key.jzm`);
    if (!fs.existsSync(full)) return t.skip(`run the ${writer === 'js' ? 'fixture script' : '.NET tests'} to generate it`);
    const reader = open(full, { key: keys.key });
    try {
      assert.deepEqual(reader.files.map((f) => [f.path, f.actions]).sort(), DOCUMENT_FILES.map((f) => [f.path, f.actions]).sort());
      for (const f of DOCUMENT_FILES) assert.equal(reader.readFile(f.path).toString(), f.content);
      assert.deepEqual(reader.package, DOCUMENT_PACKAGE);
    } finally {
      reader.close();
    }
  });
}

// Change files (spec 7.9): each library's, applied to a copy of its document by this library (the Rust core's made
// by rust/jazmin/tests/changes.rs on rust-edit-key.jzm).
for (const writer of ['js', 'dotnet', 'rust']) {
  test(`interop: ${writer}-edit-changes.jzm applies to ${writer}-edit-key.jzm`, (t) => {
    const source = path.join(dir, `${writer}-edit-key.jzm`);
    const change = path.join(dir, `${writer}-edit-changes.jzm`);
    if (!fs.existsSync(change)) return t.skip(`run the ${writer === 'js' ? 'fixture script' : writer === 'rust' ? 'Rust core tests with JAZMIN_WRITE_FIXTURES=1' : '.NET tests'} to generate it`);
    const copy = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-edit-')), 'edit.jzm');
    fs.copyFileSync(source, copy);
    const before = open(copy, { key: keys.key });
    assert.deepEqual(before.package.edit, EDIT_SETTINGS);
    before.close();
    const result = applyChanges(copy, fs.readFileSync(change), { key: keys.key });
    assert.deepEqual(result, { sender: null, fileChanged: false, updated: 1, added: 1, deleted: 1, conflicts: [], refused: [] });
    const after = open(copy, { key: keys.key });
    try {
      assert.deepEqual([...after.rows()].sort((a, b) => (a.claim < b.claim ? -1 : 1)), EDIT_AFTER);
    } finally {
      after.close();
    }
  });
}

// The Rust core's document (rust/jazmin/tests/writer.rs): the edit settings of js-edit-key.jzm, and mask settings for
// viewers (spec 7.6.8). This library's change file applies to it.
test('interop: js-edit-changes.jzm applies to rust-edit-key.jzm', (t) => {
  const source = path.join(dir, 'rust-edit-key.jzm');
  if (!fs.existsSync(source)) return t.skip('run the Rust core tests with JAZMIN_WRITE_FIXTURES=1 to generate it');
  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-edit-'));
  const copy = path.join(work, 'edit.jzm');
  fs.copyFileSync(source, copy);
  try {
    const before = open(copy, { key: keys.key });
    assert.deepEqual(before.package, {
      entry: 'index.html', edit: EDIT_SETTINGS,
      masks: { note: { reveal: 'column', seconds: 30, whenHidden: true, idleSeconds: 120, export: false } },
    });
    before.close();
    // The change file was made on js-edit-key.jzm: another file id, which is informative (spec 7.9).
    const result = applyChanges(copy, fs.readFileSync(path.join(dir, 'js-edit-changes.jzm')), { key: keys.key });
    assert.deepEqual(result, { sender: null, fileChanged: true, updated: 1, added: 1, deleted: 1, conflicts: [], refused: [] });
    const after = open(copy, { key: keys.key });
    try {
      assert.deepEqual([...after.rows()].sort((a, b) => (a.claim < b.claim ? -1 : 1)), EDIT_AFTER);
      assert.deepEqual(after.package.masks, { note: { reveal: 'column', seconds: 30, whenHidden: true, idleSeconds: 120, export: false } }, 'kept by the change');
    } finally {
      after.close();
    }
  } finally {
    fs.rmSync(work, { recursive: true, force: true });
  }
});

// Limits per key (spec 7.9.1, edit-limits/edit-limits.json): each library's file read with each key, and the limited key's change
// file applied to a copy of it and of the one whose limit was lost.
const limitsDir = path.join(dir, 'edit-limits');
const limits = JSON.parse(fs.readFileSync(path.join(limitsDir, 'edit-limits.json'), 'utf8'));
// The Rust core's file takes the JavaScript library's change file (the same keys open it), and has no lost-limit file:
// that is what an older release's append leaves.
for (const writer of ['js', 'dotnet', 'rust']) {
  test(`interop: ${writer}-edit-limits-*.jzm: each key's limit, and the change file refused beyond it`, (t) => {
    const file = path.join(limitsDir, `${writer}-edit-limits.jzm`);
    if (!fs.existsSync(file)) return t.skip(`run the ${writer === 'js' ? 'fixture script' : '.NET tests with JAZMIN_WRITE_FIXTURES=1'} to generate it`);
    const asOwner = open(file, { key: keys.key });
    assert.deepEqual(asOwner.writerFeatures, limits.writerFeatures);
    assert.deepEqual(asOwner.package.edit, limits.package.edit);
    const byLabel = Object.fromEntries(asOwner.access.grants.map((g) => [g.label, g]));
    for (const g of limits.grants) assert.deepEqual(byLabel[g.label].edit, g.edit, g.label);
    asOwner.close();
    for (const [name, seen] of Object.entries(limits.seen)) {
      const r = open(file, { key: keys[name], accessState: false });
      assert.deepEqual([r.access.edit, r.edit], [seen.limit, seen.edit], name);
      r.close();
    }
    const copy = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-edit-limits-')), 'acks.jzm');
    fs.copyFileSync(file, copy);
    const change = fs.readFileSync(path.join(limitsDir, `${writer === 'rust' ? 'js' : writer}-edit-limits-changes.jzm`));
    const { after, ...applied } = limits.applied;
    const result = applyChanges(copy, change, { key: keys.key });
    assert.deepEqual({ updated: result.updated, added: result.added, deleted: result.deleted, conflicts: result.conflicts, refused: result.refused }, applied);
    const r = open(copy, { key: keys.key });
    const rows = Object.fromEntries([...r.rows()].map((row) => [row.ack, { ackAction: row.ackAction, ackNote: row.ackNote }]));
    r.close();
    assert.deepEqual(rows, after);

    if (writer === 'rust') return;
    const lost = path.join(path.dirname(copy), 'lost.jzm');
    fs.copyFileSync(path.join(limitsDir, `${writer}-edit-limits-lost.jzm`), lost);
    const lostOwner = open(lost, { key: keys.key });
    assert.equal(lostOwner.access.grants.find((g) => g.label === limits.grants.find((x) => x.key === limits.lost.key).label).editLost, true);
    lostOwner.close();
    const refusedAll = applyChanges(lost, change, { key: keys.key });
    assert.deepEqual([refusedAll.updated, refusedAll.added, refusedAll.deleted], [0, 0, 0]);
    assert.ok(refusedAll.refused.length === limits.change.rows.length && refusedAll.refused.every((x) => x.reason === limits.lost.refused), JSON.stringify(refusedAll.refused));
  });
}

// A limit that narrows nothing for now is in the file, and holds when the document allows more again (spec 7.9.1).
for (const writer of ['js', 'dotnet', 'rust']) {
  test(`interop: ${writer}-edit-limits-kept.jzm: a limit the document's settings allow no more than is kept`, () => {
    const copy = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-edit-limits-')), 'acks.jzm');
    fs.copyFileSync(path.join(limitsDir, `${writer}-edit-limits-kept.jzm`), copy);
    const sally = limits.grants.find((g) => g.key === 'sally');
    const owner = open(copy, { key: keys.key });
    assert.deepEqual([owner.writerFeatures, owner.package.edit], [limits.writerFeatures, limits.kept.edit]);
    assert.deepEqual(owner.access.grants.map((g) => [g.label, g.edit, g.editLost]), limits.grants.map((g) => [g.label, g === sally ? g.edit : undefined, undefined]));
    owner.close();
    update(copy, { key: keys.key, package: limits.package });
    for (const [name, edit] of Object.entries(limits.kept.again)) {
      const r = open(copy, { key: keys[name], accessState: false });
      assert.deepEqual(r.edit, edit, name);
      r.close();
    }
  });
}

// edit-limits/rust-edit-limits-granted.jzm: js-edit-limits.jzm after an append by the Rust core (rust/jazmin/tests/append.rs)
// that grants erin a ward with a limit, and carol a second ward, with the limit she had. This library makes the same append,
// and each key is told the same in both.
test('interop: rust-edit-limits-granted.jzm grants what this library\'s own append grants', () => {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-granted-'));
  const [mine, made] = ['mine.jzm', 'made.jzm'].map((name) => path.join(folder, name));
  fs.copyFileSync(path.join(limitsDir, 'js-edit-limits.jzm'), mine);
  fs.copyFileSync(path.join(limitsDir, 'rust-edit-limits-granted.jzm'), made);
  const key = keys.key;
  append(mine, {
    key,
    grant: [
      { key: keys.erin, rows: ['W2'], label: 'Ward 2', edit: { columns: ['ackAction'], add: false, delete: false } },
      { key: keys.carol, rows: ['W1', 'W2'], label: 'Read only' },
    ],
  });
  const seen = (file, name) => {
    const r = open(file, { key: keys[name], accessState: false });
    const { keyId: _, ...access } = r.access;
    const all = { access, edit: r.edit, rows: [...r.rows()], features: r.writerFeatures, package: r.package };
    if (name === 'key') assert.equal(r.verify().checkedBy, 'signature');
    r.close();
    return all;
  };
  for (const name of ['key', 'bob', 'sally', 'carol', 'erin']) assert.deepEqual(seen(made, name), seen(mine, name), name);
  // And this library grants more of the Rust core's file.
  append(made, { key, grant: [{ key: keys.erin, rows: '*', label: 'Ward 2' }] });
  const erin = seen(made, 'erin');
  assert.equal(erin.rows.length, 3);
  assert.deepEqual(erin.access.edit, { columns: ['ackAction'], add: false, delete: false });
  fs.rmSync(folder, { recursive: true, force: true });
});

// A change file the Rust core made with bob's access key, sealed with his submission key (spec 7.8): applied by the owner.
test('interop: rust-edit-limits-sent.jzm, bob\'s changes made by the Rust core, applies to js-edit-limits.jzm', () => {
  const copy = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-edit-limits-')), 'acks.jzm');
  fs.copyFileSync(path.join(limitsDir, 'js-edit-limits.jzm'), copy);
  const bob = open(copy, { key: keys.bob, accessState: false });
  const bobId = bob.access.keyId;
  bob.close();
  const change = fs.readFileSync(path.join(limitsDir, 'rust-edit-limits-sent.jzm'));
  const result = applyChanges(copy, change, { key: keys.key });
  assert.deepEqual(result, { sender: bobId, fileChanged: false, updated: 1, added: 1, deleted: 1, conflicts: [], refused: [] });
  const r = open(copy, { key: keys.key });
  const rows = Object.fromEntries([...r.rows()].map((row) => [row.ack, [row.ward, row.ackAction, row.ackNote]]));
  r.close();
  assert.deepEqual(rows, { 'A-1': ['W1', 'acknowledged', 'seen'], 'A-3': ['W2', null, null], 'A-9': ['W2', null, 'from the ward'] });
});

// Embedded files written by the browser writer: the same files; browsers write no package settings.
test('interop: browser-files-key.jzm opened with the owner key shows its files', () => {
  const reader = open(path.join(dir, 'browser-files-key.jzm'), { key: keys.key });
  try {
    assert.deepEqual(reader.files.map((f) => f.path).sort(), FILES_VIEWS.key);
    for (const p of FILES_VIEWS.key) assert.ok(reader.readFile(p).equals(expectedFiles.get(p)), p);
    assert.equal(reader.package, undefined);
  } finally {
    reader.close();
  }
});

// The owner's chunk map (spec 7.6.5): written by either library, read by both; older files without one read as before.
for (const writer of ['js', 'dotnet']) {
  for (const [file, hasMap] of [
    [`${writer}-access.jzm`, true], [`${writer}-appended-access.jzm`, true], [`${writer}-many-partitions-access.jzm`, true], [`${writer}-regrouped-access.jzm`, true],
    [`${writer}-tables-access.jzm`, true], [`${writer}-files-access.jzm`, false],
  ]) {
    test(`interop: ${file} ${hasMap ? 'has' : 'has no'} owner chunk map, and owner lookups by id find the rows`, () => {
      const full = path.join(dir, file);
      const all = (() => {
        const reader = open(full, { key: keys.key });
        try {
          const map = reader[APPEND_STATE].chunkMap;
          assert.equal(map !== null, hasMap);
          if (map) assert.equal(map.chunks, reader.chunkCount);
          return [...reader.rows()];
        } finally {
          reader.close();
        }
      })();
      const ids = [all[0].id, all[Math.floor(all.length / 2)].id, all[all.length - 1].id, -1];
      for (const id of ids) {
        const reader = open(full, { key: keys.key });
        try {
          assert.deepEqual([...reader.find({ id })], all.filter((r) => r.id === id), `id ${id}`);
        } finally {
          reader.close();
        }
      }
    });
  }
}

// Saved export shapes (docs/design/saved-shapes.md): each key lists exactly the shapes it can use, and a saved shape gives
// what the shape itself gives, in files written by either library.
const savedShapes = JSON.parse(fs.readFileSync(path.join(dir, 'saved-shapes.json'), 'utf8'));
// The Rust core's are rust-shapes-key.jzm and rust-shapes-access.jzm (rust/jazmin, tests/writer.rs).
for (const writer of ['js', 'dotnet', 'rust']) {
  for (const [file, keyNames] of [[`${writer}-shapes-key.jzm`, ['key']], [`${writer}-shapes-access.jzm`, Object.keys(savedShapes.views)]]) {
    for (const keyName of keyNames) {
      test(`interop: ${file} opened with the ${keyName === 'key' ? 'owner' : keyName} key lists the saved shapes it can use`, (t) => {
        const full = path.join(dir, file);
        if (!fs.existsSync(full)) return t.skip(`run the ${writer === 'js' ? 'fixture script' : '.NET tests'} to generate ${file}`);
        const reader = open(full, { key: keys[keyName], accessState: false });
        try {
          const expected = savedShapes.views[keyName].map((name) => {
            const { groups = ['*'], ...shape } = savedShapes.shapes.find((s) => s.name === name);
            return keyName === 'key' ? { ...shape, groups } : shape; // groups: the owner's and single-key files' only
          });
          assert.deepEqual(reader.shapes, expected);
          for (const s of expected) {
            const table = s.table ? reader.openTable(s.table) : reader;
            try {
              assert.equal(toJSON(reader, { shape: s.name }), toJSON(table, { shape: s.shape }), s.name);
            } finally {
              if (table !== reader) table.close();
            }
          }
        } finally {
          reader.close();
        }
      });
    }
  }
}

// Several tables (D-3): the first table is the dataset (checked above); the second is a lookup table of countries.
const expectedCountries = countryRows(dataset.rows);
// rust-tables.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) from the tables of js-tables.jzm.
for (const writer of ['js', 'dotnet', 'rust']) {
  for (const [file, views] of [[`${writer}-tables.jzm`, [['plain', () => true]]], ...(writer === 'rust' ? [] : [[`${writer}-tables-access.jzm`, COUNTRY_VIEWS]])]) {
    for (const [keyName, visible] of views) {
      test(`interop: ${file} opened with the ${keyName === 'key' ? 'owner' : keyName} key reads its second table by name`, (t) => {
        const full = path.join(dir, file);
        if (!fs.existsSync(full)) return t.skip(`run the ${writer === 'js' ? 'fixture script' : '.NET tests'} to generate ${file}`);
        const people = open(full, keyName === 'plain' ? {} : { key: keys[keyName], accessState: false });
        const countries = people.openTable('countries');
        try {
          assert.deepEqual(people.tables, ['people', 'countries']);
          assert.deepEqual(countries.columns.map((c) => c.name), COUNTRY_COLUMNS.map((c) => c.name));
          assert.deepEqual([...countries.rows()].map((r) => toCanonical(COUNTRY_COLUMNS, r)), expectedCountries.filter(visible));
          if (keyName !== 'bob' && keyName !== 'sally' && keyName !== 'erin') {
            assert.deepEqual([...countries.find({ country: 'NA' })].map((r) => r.country), ['NA']); // its own index
          }
          // A shape linking the two tables gives the same output from files written by either library.
          if (keyName === 'plain') assert.deepEqual(JSON.parse(toJSON(people, { shape: linkShape })), expectedLinks);
        } finally {
          countries.close();
          people.close();
        }
      });
    }
  }
}

// rust-appended.jzm is appended to by the Rust core (rust/jazmin/tests/append.rs, spec 11.2): this library appends to
// it again, which reads its header, segments, index segments and deleted rows to continue them.
test('interop: this library appends to rust-appended.jzm', (t) => {
  const made = path.join(dir, 'rust-appended.jzm');
  if (!fs.existsSync(made)) return t.skip('run the Rust core tests with JAZMIN_WRITE_FIXTURES=1 to generate rust-appended.jzm');
  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-append-'));
  const copy = path.join(work, 'appended.jzm');
  fs.copyFileSync(made, copy);
  try {
    const columns = open(copy).columns;
    const added = { ...fromCanonical(columns, dataset.rows[0]), id: 9000, name: 'Appended by JavaScript' };
    const done = append(copy, { insert: [added], delete: { id: { lt: 20 } }, chunkRows: 64 });
    assert.deepEqual([done.rowCount, done.inserted, done.deleted, done.appendCount, done.deletedRowCount], [481, 1, 10, 2, 20]);
    const reader = open(copy);
    try {
      assert.deepEqual([...reader.rows()].map((r) => toCanonical(columns, r)), [
        ...dataset.rows.filter((r) => BigInt(r.id) >= 20n),
        toCanonical(columns, added),
      ]);
      assert.deepEqual([...reader.find({ name: { contains: 'by JavaScript' } })].map((r) => r.id), [9000]);
      assert.deepEqual([...reader.find({ id: { gte: 395, lt: 405 } })].map((r) => r.id), [395, 396, 397, 398, 399, 400, 401, 402, 403, 404]);
      reader.verify();
    } finally {
      reader.close();
    }
  } finally {
    fs.rmSync(work, { recursive: true, force: true });
  }
});

// updates/rust-updated-lock-changes-access.jzm: js-locks-access.jzm with a lock's password changed, one given a password
// beside its token, one removed and one added, by the Rust core as its owner (rust/jazmin/tests/update.rs). This library
// makes the same update, and each key is told of the same locks and files and reads the same, closed and open.
test('interop: updates/rust-updated-lock-changes-access.jzm has the locks this library\'s own update gives', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-rust-locks-'));
  try {
    const made = path.join(dir, 'updates/rust-updated-lock-changes-access.jzm');
    const source = path.join(dir, 'js-locks-access.jzm');
    const mine = path.join(tmp, 'mine.jzm');
    fs.copyFileSync(source, mine);
    const iterations = 1000;
    update(mine, {
      key: keys.key,
      locks: {
        contracts: { password: 'changed-contracts', iterations }, payroll: { password: 'pay-password', online: true, iterations },
        extra: { password: 'open-extra', iterations }, board: null,
      },
      addFiles: [{ path: 'extra.txt', content: 'Behind a new lock', lock: 'extra' }],
    });
    const payroll = (file) => listFileUnlockTokens(file, JazminKey.parse(keys.key)).find((t) => t.lockId === 'payroll').token;
    const unlockToken = payroll(source);
    assert.equal(payroll(made), unlockToken);
    const opens = { contracts: { password: 'changed-contracts' }, payroll: { password: 'pay-password', unlockToken }, extra: { password: 'open-extra' } };
    const seen = (file, name) => {
      const reader = open(file, { key: keys[name], accessState: false });
      try {
        if (name === 'key') reader.verify();
        const now = () => ({
          locks: reader.locks, features: reader.writerFeatures,
          files: reader.files.map((f) => ({ ...f, bytes: reader.locks.some((l) => l.id === f.lock?.id && !l.unlocked) ? null : reader.readFile(f.path).toString('base64') })),
        });
        const closed = now();
        if (name !== 'key') assert.throws(() => reader.unlock('contracts', { password: 'open-contracts' }), JazminKeyError);
        for (const lock of reader.locks.filter((l) => !l.unlocked)) reader.unlock(lock.id, opens[lock.id]);
        return { closed, open: now() };
      } finally {
        reader.close();
      }
    };
    for (const name of ['key', 'bob', 'sally', 'erin']) {
      const theirs = seen(made, name);
      assert.deepEqual(theirs, seen(mine, name), name);
      assert.ok(theirs.open.files.every((f) => f.bytes !== null), name);
    }
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

// updates/rust-updated-mask-changes-access.jzm: js-masks-access.jzm with one mask changed, one taken away, two given and one
// kept, by the Rust core as its owner (rust/jazmin/tests/update.rs). This library makes the same update, and each key is
// told of the same masked columns and locks and reads the same, closed and open.
test('interop: updates/rust-updated-mask-changes-access.jzm has the masks this library\'s own update gives', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-rust-masks-'));
  try {
    const made = path.join(dir, 'updates/rust-updated-mask-changes-access.jzm');
    const source = path.join(dir, 'js-masks-access.jzm');
    const mine = path.join(tmp, 'mine.jzm');
    fs.copyFileSync(source, mine);
    update(mine, {
      key: keys.key,
      masks: {
        name: { lock: 'scores', show: { last: 3 }, rows: { id: { lt: 200 } } }, balance: { lock: 'extra', show: { keepFormat: true, last: 2 } },
        active: { lock: 'names' }, score: null,
      },
      locks: { extra: { password: 'open-extra', iterations: 1000 } },
      delete: { name: 'Person 1 Smith' }, set: { name: 'Renamed Person' }, where: { id: { in: [5, 250] } },
    });
    const tokens = Object.fromEntries(listFileUnlockTokens(source, JazminKey.parse(keys.key)).map((t) => [t.lockId, t.token]));
    const passwords = { scores: 'see-scores', dates: 'see-dates', extra: 'open-extra' };
    const seen = (file, name) => {
      const reader = open(file, { key: keys[name], accessState: false });
      try {
        if (name === 'key') reader.verify();
        const { keyId, ...access } = reader.access;
        const now = () => ({ columns: reader.columns, masked: reader.masked, locks: reader.locks, rows: [...reader.rows()], features: reader.writerFeatures });
        const closed = now();
        for (const lock of reader.locks.filter((l) => !l.unlocked)) {
          reader.unlock(lock.id, { ...(passwords[lock.id] ? { password: passwords[lock.id] } : {}), ...(tokens[lock.id] ? { unlockToken: tokens[lock.id] } : {}) });
        }
        return { access, closed, open: now() };
      } finally {
        reader.close();
      }
    };
    // The same column groups, in any order: a column masked again goes to the end there, and keeps its place here.
    const sorted = (s) => {
      for (const names of [s.access.columnGroups, s.access.visibleColumnGroups]) names?.sort();
      for (const g of s.access.grants ?? []) if (Array.isArray(g.columns)) g.columns.sort();
      return s;
    };
    for (const name of ['key', 'bob', 'sally', 'erin']) {
      const theirs = sorted(seen(made, name));
      assert.deepEqual(theirs, sorted(seen(mine, name)), name);
      assert.deepEqual(theirs.open.masked.map((m) => m.column),
        { key: ['name', 'balance', 'joined', 'active'], sally: ['name', 'balance', 'joined', 'active'], bob: ['name', 'active'], erin: ['active'] }[name], name);
    }
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

// updates/rust-updated-columns.jzm: js-nested.jzm with new fields in its lists and objects and an index, changed by the Rust
// core (rust/jazmin/tests/update.rs). This library's own update gives the same columns, indexes and rows.
test('interop: updates/rust-updated-columns.jzm has the fields, the index and the rows this library\'s own update gives', () => {
  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-update-'));
  try {
    const ours = path.join(work, 'nested.jzm');
    fs.copyFileSync(path.join(dir, 'js-nested.jzm'), ours);
    const source = open(ours);
    const [, staff, head] = structuredClone(source.columns);
    source.close();
    staff.item.fields.push({ name: 'shift', type: 'string' });
    staff.item.fields.find((f) => f.name === 'projects').item.fields.push({ name: 'done', type: 'bool' });
    head.fields.find((f) => f.name === 'at').fields.push({ name: 'alt', type: 'float' });
    head.fields.push({ name: 'note', type: 'string' });
    const person = (done) => [{ name: 'New', projects: [{ code: 'P9', hours: 3, done }], shift: 'night' }, null];
    const done = update(ours, {
      columns: [head, staff], indexes: { id: 'sorted' },
      insert: [{ id: 1000, staff: person(true) }], upsert: [{ id: 7, staff: person(false) }], keyColumns: ['id'],
      set: { head: { city: 'George', at: { lat: 1.5, alt: 12.5 }, note: 'set' } }, where: { id: { lt: 3 } }, delete: { id: { gte: 140 } },
    });
    assert.deepEqual([done.rowCount, done.inserted, done.updated, done.deleted], [141, 1, 4, 10]);
    const seen = (file) => {
      const reader = open(file);
      try {
        assert.equal(reader.find({ id: 1000 }).length ?? [...reader.find({ id: 1000 })].length, 1);
        reader.verify();
        return { columns: reader.columns, indexes: reader.indexes, rows: [...reader.rows()] };
      } finally {
        reader.close();
      }
    };
    assert.deepEqual(seen(path.join(dir, 'updates/rust-updated-columns.jzm')), seen(ours));
  } finally {
    fs.rmSync(work, { recursive: true, force: true });
  }
});

// updates/rust-updated-tables-access.jzm: js-tables-access.jzm, shared with access keys, with a table renamed and one added
// by the Rust core (rust/jazmin/tests/update.rs). This library's own update gives every key the same tables and rows.
test('interop: updates/rust-updated-tables-access.jzm has the tables this library\'s own update gives each key', () => {
  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-update-'));
  try {
    const ours = path.join(work, 'tables.jzm');
    fs.copyFileSync(path.join(dir, 'js-tables-access.jzm'), ours);
    const countries = ['ZA', 'NA', 'BW', 'ZW', 'Côte d’Ivoire'];
    update(ours, {
      key: keys.key,
      renameTables: { countries: 'lands' },
      addTables: [{
        name: 'visits', partitionBy: 'country', sortedBy: [{ column: 'note', nocase: true, natural: true }],
        columns: [{ name: 'country', type: 'string' }, { name: 'day', type: 'int', index: 'sorted' }, { name: 'note', type: 'string' }],
        rows: Array.from({ length: 60 }, (_, n) => ({ country: countries[n % 5], day: n, note: `${n % 2 ? 'note' : 'Note'} ${60 - n}` })),
      }],
      links: [{ name: 'land', from: { table: 'visits', columns: ['country'] }, to: { table: 'lands', columns: ['country'] } }],
      addShapes: [{ name: 'Visits', table: 'lands', shape: { $rows: { country: 'country', visits: { $from: 'visits', $on: { country: 'country' }, $rows: 'note' } } } }],
    });
    const seen = (file, key) => {
      const first = open(file, { key });
      const { tables, links, shapes } = first;
      first.close();
      return { tables, links, shapes, seen: tables.map((table) => {
        const reader = open(file, { key, table });
        try {
          if (key === keys.key) reader.verify();
          return { columns: reader.columns, sort: reader.sort, sortedBy: reader.sortedBy, indexes: reader.indexes, rows: [...reader.rows()] };
        } finally {
          reader.close();
        }
      }) };
    };
    const made = path.join(dir, 'updates/rust-updated-tables-access.jzm');
    for (const name of ['key', 'bob', 'sally', 'erin']) assert.deepEqual(seen(made, keys[name]), seen(ours, keys[name]), name);
  } finally {
    fs.rmSync(work, { recursive: true, force: true });
  }
});

// updates/rust-updated-order.jzm: js-plain.jzm put in a new order by the Rust core, with rows inserted, upserted, set and
// deleted (rust/jazmin/tests/update.rs). This library's own update gives the same rows in the same places.
test('interop: updates/rust-updated-order.jzm has the order this library\'s own update gives', () => {
  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-update-'));
  try {
    const ours = path.join(work, 'plain.jzm');
    fs.copyFileSync(path.join(dir, 'js-plain.jzm'), ours);
    update(ours, {
      sortedBy: [{ column: 'name', nocase: true, natural: true }],
      insert: [{ id: 1000, name: 'person 2 ndlovu' }, { id: 1001, name: 'Émile' }, { id: 1002, name: 'emile' }],
      upsert: [{ id: 7, name: 'PERSON 10' }, { id: 1003, name: 'person 9' }], keyColumns: ['id'],
      set: { name: 'Person 2 NDLOVU' }, where: { id: { gte: 490 } }, delete: { country: 'NA' },
    });
    const seen = (file) => {
      const reader = open(file);
      try {
        reader.verify();
        return { sort: reader.sort, sortedBy: reader.sortedBy, indexes: reader.indexes, rows: [...reader.rows()] };
      } finally {
        reader.close();
      }
    };
    assert.deepEqual(seen(path.join(dir, 'updates/rust-updated-order.jzm')), seen(ours));
  } finally {
    fs.rmSync(work, { recursive: true, force: true });
  }
});

// rust-update-tables.jzm is js-tables.jzm updated by the Rust core with update-changes.json (rust/jazmin/tests/update.rs,
// spec 11.1): this library makes the same update of its own copy, and the two files hold the same tables.
test('interop: rust-update-tables.jzm is the update this library makes of js-tables.jzm', (t) => {
  const made = path.join(dir, 'rust-update-tables.jzm');
  if (!fs.existsSync(made)) return t.skip('run the Rust core tests with JAZMIN_WRITE_FIXTURES=1 to generate rust-update-tables.jzm');
  const given = JSON.parse(fs.readFileSync(path.join(dir, 'update-changes.json'), 'utf8'));
  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-update-'));
  const copy = path.join(work, 'tables.jzm');
  fs.copyFileSync(path.join(dir, given.source), copy);
  const tablesOf = (file) => {
    const first = open(file);
    try {
      return first.tables.map((name) => {
        const table = first.openTable(name);
        try {
          return { name, columns: table.columns, sortedBy: table.sortedBy, rows: [...table.rows()].map((r) => toCanonical(table.columns, r)) };
        } finally {
          table.close();
        }
      });
    } finally {
      first.close();
    }
  };
  try {
    const columnsOf = Object.fromEntries(tablesOf(copy).map((table) => [table.name, table.columns]));
    const tables = {};
    for (const [name, c] of Object.entries(given.tables)) {
      const columns = columnsOf[name];
      const rows = (list) => (list ?? []).map((r) => fromCanonical(columns, r));
      tables[name] = {
        insert: rows(c.insert), upsert: rows(c.upsert), keyColumns: c.keyColumns, delete: c.delete,
        ...(c.set ? { set: fromCanonical(columns.filter((column) => column.name in c.set), c.set), where: c.where } : {}),
      };
    }
    const done = update(copy, { metadata: given.metadata, tables });
    assert.deepEqual(done.tables, {
      people: { rowCount: 404, inserted: 2, updated: 11, deleted: 98 },
      countries: { rowCount: 8, inserted: 3, updated: 2, deleted: 0 },
    });
    assert.deepEqual(tablesOf(made), tablesOf(copy));
    const [ours, theirs] = [open(copy), open(made)];
    try {
      assert.deepEqual(theirs.metadata, ours.metadata);
      assert.deepEqual(theirs.writerFeatures, ours.writerFeatures);
    } finally {
      ours.close();
      theirs.close();
    }
  } finally {
    fs.rmSync(work, { recursive: true, force: true });
  }
});

for (const writer of ['js', 'dotnet']) {
  test(`fixtures written by ${writer} are present`, (t) => {
    const mine = [...files, ...accessFiles].filter((f) => f.startsWith(`${writer}-`));
    if (writer === 'dotnet' && mine.length === 0) t.skip('run the .NET tests to generate dotnet-*.jzm');
    else assert.ok(mine.length >= 7, `expected 7 ${writer} fixtures, found ${mine.length}`);
  });
}

for (const file of files) {
  test(`interop: ${file} matches the shared dataset`, () => {
    const reader = open(path.join(dir, file), optionsFor(file));
    try {
      assert.deepEqual(reader.columns.map((c) => [c.name, c.type]), dataset.columns.map((c) => [c.name, c.type]));
      assert.deepEqual(reader.metadata, dataset.metadata);
      const columns = reader.columns;
      const live = liveRows(file);
      assert.deepEqual([...reader.rows()].map((r) => toCanonical(columns, r)), live);

      const expectIds = (filter, predicate) => {
        const ids = [...reader.find(filter)].map((r) => String(r.id));
        assert.deepEqual(ids, live.filter(predicate).map((r) => r.id), JSON.stringify(filter));
      };
      expectIds({ country: 'BW' }, (r) => r.country === 'BW');
      expectIds({ name: { icontains: 'johnson' } }, (r) => r.name?.toLowerCase().includes('johnson'));
      expectIds({ joined: { gte: '2015-03-01T00:00:00.000Z', lt: '2015-03-05T00:00:00.000Z' } },
        (r) => r.joined !== null && r.joined >= '2015-03-01T00:00:00.000Z' && r.joined < '2015-03-05T00:00:00.000Z');
      expectIds({ id: { gt: '9007199254740992' } }, (r) => BigInt(r.id) > 9007199254740992n);
      expectIds({ active: true, score: { gt: 50 } }, (r) => r.active === true && r.score !== null && r.score > 50);
      if (!file.includes('-appended')) {
        // The shared export shape gives the same output from files written by either library.
        assert.deepEqual(JSON.parse(toJSON(reader, { shape: exportShape })), expectedShape);
      }
      if (file.includes('-paged')) {
        // Every sorted index is in small pages (spec 8.3); a prefix lookup spans several pages.
        expectIds({ name: { startsWith: 'Person 1' } }, (r) => r.name?.startsWith('Person 1') === true);
        expectIds({ id: { lte: '20' } }, (r) => BigInt(r.id) <= 20n);
        expectIds({ country: { isNull: true } }, (r) => r.country === null);
      }
    } finally {
      reader.close();
    }
  });
}

// Decimals at several scales (spec 5.2, 10.4): each value reads back as it was written, and a shape's groups hold equal
// values together however they were written.
const decimals = JSON.parse(fs.readFileSync(path.join(dir, 'decimals.json'), 'utf8'));
for (const writer of ['js', 'dotnet']) {
  test(`interop: ${writer}-decimals.jzm reads back as decimals.json, and its groups are by value`, (t) => {
    const full = path.join(dir, `${writer}-decimals.jzm`);
    if (!fs.existsSync(full)) return t.skip(`run the ${writer === 'js' ? 'fixture script' : '.NET tests'} to generate ${writer}-decimals.jzm`);
    const reader = open(full);
    try {
      assert.deepEqual(decimals.columns, DECIMAL_COLUMNS);
      // -0.0 is written as 0.0: a decimal zero has no sign (spec 5.2).
      const expected = decimals.rows.map((r) => (r.price === '-0.0' ? { ...r, price: '0.0' } : r));
      assert.deepEqual([...reader.rows()].map((r) => toCanonical(DECIMAL_COLUMNS, r)), expected);
      for (const [shape, text] of DECIMAL_GROUPS) assert.equal(toJSON(reader, { shape }), text, JSON.stringify(shape));
    } finally {
      reader.close();
    }
  });
}

// rust-plain.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) with the indexes js-plain.jzm has.
test('interop: the indexes the Rust core wrote are used, and give what its rows give', () => {
  const reader = open(path.join(dir, 'rust-plain.jzm'));
  const ours = open(path.join(dir, 'js-plain.jzm'));
  try {
    assert.deepEqual(reader.indexes, ours.indexes);
    for (const filter of [{ id: 250 }, { name: 'Person 42 Ndlovu' }, { name: { startsWith: 'Person 4' } }, { name: null }, { country: 'ZA' }, { country: null },
      { joined: { gte: '2020-01-01T00:00:00Z' } }, { active: true }, { active: null }, { country: { in: ['NA', 'BW'] }, active: false }]) {
      assert.equal(reader.explain(filter).strategy, 'index', JSON.stringify(filter));
      const found = [...reader.rows({ filter })];
      assert.ok(found.length > 0, JSON.stringify(filter));
      assert.deepEqual(found, [...ours.rows({ filter })], JSON.stringify(filter));
    }
    // A trigram index narrows the chunks to read, here to those with a "Ndlovu".
    assert.deepEqual([...reader.rows({ filter: { name: { icontains: 'NDLOVU' } } })], [...ours.rows({ filter: { name: { icontains: 'NDLOVU' } } })]);
  } finally {
    reader.close();
    ours.close();
  }
});

// rust-key.jzm and rust-password.jzm are written by the Rust core (rust/jazmin, tests/writer.rs) with the test key
// and the test password of keys.json: every section opens with the key its name gives, and the indexes are used.
for (const file of ['rust-key.jzm', 'rust-password.jzm']) {
  test(`interop: ${file}, which the Rust core encrypted, opens with its key or password only`, () => {
    const full = path.join(dir, file);
    const reader = open(full, optionsFor(file));
    const ours = open(path.join(dir, 'js-plain.jzm'));
    try {
      assert.equal(reader.encrypted, true);
      assert.equal(reader.kdfIterations, file.includes('password') ? keys.kdfIterations : undefined);
      const verified = reader.verify();
      assert.equal(verified.checkedBy, 'encryption');
      assert.equal(verified.unusedBytes, 0);
      assert.deepEqual(reader.indexes, ours.indexes);
      assert.deepEqual([...reader.rows()], [...ours.rows()]);
      for (const filter of [{ id: 250 }, { name: { startsWith: 'Person 4' } }, { name: null }, { country: 'ZA' }, { active: true }]) {
        assert.equal(reader.explain(filter).strategy, 'index', JSON.stringify(filter));
        assert.deepEqual([...reader.rows({ filter })], [...ours.rows({ filter })], JSON.stringify(filter));
      }
    } finally {
      reader.close();
      ours.close();
    }
    const wrong = file.includes('password') ? [{}, { password: keys.password + '!' }, { key: keys.key }] : [{}, { key: JazminKey.generate() }, { password: keys.password }];
    for (const options of wrong) assert.throws(() => open(full, options), JazminKeyError, JSON.stringify(Object.keys(options)));
  });
}

// Nested columns (spec 5.4): files written by either library from spec/fixtures/nested.json read back as its rows.
const nested = JSON.parse(fs.readFileSync(path.join(dir, 'nested.json'), 'utf8'));
// rust-nested.jzm is written by the Rust core (rust/jazmin, tests/writer.rs) from the rows of js-nested.jzm.
for (const writer of ['js', 'dotnet', 'rust']) {
  test(`interop: ${writer}-nested.jzm reads back as nested.json`, (t) => {
    const full = path.join(dir, `${writer}-nested.jzm`);
    if (!fs.existsSync(full)) return t.skip(`run the ${writer === 'js' ? 'fixture script' : '.NET tests'} to generate ${writer}-nested.jzm`);
    const reader = open(full);
    try {
      assert.deepEqual(nested.columns, NESTED_COLUMNS);
      assert.deepEqual(JSON.parse(toJSON(reader)), nested.rows);
      assert.equal(reader.columns.find((c) => c.name === 'staff').item.fields.length, 9);
      for (const id of [0, 37, 149]) assert.deepEqual(JSON.parse(toJSON(reader, { filter: { id } })), [nested.rows[id]]);
    } finally {
      reader.close();
    }
  });
}

// Fields added by appending (spec 5.4): the rows written before read the later fields as null, from every writer.
for (const writer of ['js', 'dotnet', 'rust']) {
  test(`interop: ${writer}-nested-grown.jzm reads its earlier rows' later fields as null`, (t) => {
    const full = path.join(dir, `${writer}-nested-grown.jzm`);
    if (!fs.existsSync(full)) return t.skip(`run the ${{ js: 'fixture script', dotnet: '.NET tests', rust: 'Rust core tests with JAZMIN_WRITE_FIXTURES=1' }[writer]} to generate ${writer}-nested-grown.jzm`);
    const expected = nested.rows.map((row) => (row.id < NESTED_GROWN_SPLIT ? nestedRowBefore(row, true) : row));
    const reader = open(full);
    try {
      assert.deepEqual(JSON.parse(toJSON(reader)), expected);
      for (const id of [0, 99, 100, 149]) assert.deepEqual(JSON.parse(toJSON(reader, { filter: { id } })), [expected[id]]);
    } finally {
      reader.close();
    }
  });
}

// Filters on nested columns (spec 9.2): the same rows from either writer's file, and as nested.json's rows select.
const nestedFilters = JSON.parse(fs.readFileSync(path.join(dir, 'nested-filters.json'), 'utf8'));
for (const writer of ['js', 'dotnet']) {
  test(`interop: filters on ${writer}-nested.jzm select the rows nested-filters.json lists`, (t) => {
    const full = path.join(dir, `${writer}-nested.jzm`);
    if (!fs.existsSync(full)) return t.skip(`run the ${writer === 'js' ? 'fixture script' : '.NET tests'} to generate ${writer}-nested.jzm`);
    const reader = open(full);
    try {
      for (const { filter, ids } of nestedFilters) {
        assert.ok(ids.length > 0 && ids.length < nested.rows.length, JSON.stringify(filter));
        assert.deepEqual([...reader.find(filter)].map((r) => r.id), ids, JSON.stringify(filter));
        assert.deepEqual([...reader.find(filter, { select: ['id'] })].map((r) => r.id), ids); // the filter's fields only
        assert.equal(reader.count(filter), ids.length);
      }
    } finally {
      reader.close();
    }
  });
}

// Written with regroup (issue #275): each country's rows together, so a country spans ceil(rows / 64) chunks, where the
// same rows written as they come make a chunk of nearly every row (js-access.jzm); either library reads the other's, and
// the Rust core's (rust/jazmin, tests/writer.rs). Each key's view, rows in the regrouped order, is checked above.
for (const writer of ['js', 'dotnet', 'rust']) {
  test(`interop: ${writer}-regrouped-access.jzm keeps each partition in as few chunks as its rows need`, () => {
    const reader = open(path.join(dir, `${writer}-regrouped-access.jzm`), { key: keys.key });
    try {
      const perCountry = new Map();
      for (const r of dataset.rows) perCountry.set(r.country, (perCountry.get(r.country) ?? 0) + 1);
      assert.equal(reader.chunkCount, [...perCountry.values()].reduce((n, k) => n + Math.ceil(k / 64), 0));
    } finally {
      reader.close();
    }
  });
}

// A file's per-group actions and a page (spec 6.8): written by the Rust core (rust-files-enriched.jzm) and by JS
// (js-files-enriched.jzm, from make-fixtures), each read by the other. The owner reads the groups, the per-group
// actions (which differ, so they are surfaced) and the page; a key that sees the file through several groups reads
// what any of them allows and the page, but not the owner's view.
for (const writer of ['rust', 'js']) {
  test(`interop: ${writer}-files-enriched.jzm surfaces group_actions, groups and page`, () => {
    const file = path.join(dir, `${writer}-files-enriched.jzm`);
    const owner = open(file, { key: keys.key });
    try {
      const report = owner.files.find((f) => f.path === 'report.html');
      assert.deepEqual(report.groups, ['ZA', 'template']);
      assert.deepEqual(report.groupActions, { ZA: { print: false, pdf: false }, template: { print: true } });
      assert.deepEqual(report.page, { title: 'Report', order: 2 });
      assert.deepEqual(report.actions, { print: true }); // through both groups: what either allows
    } finally {
      owner.close();
    }
    const bob = open(file, { key: keys.bob });
    try {
      const report = bob.files.find((f) => f.path === 'report.html');
      assert.deepEqual(report.actions, { print: true });
      assert.deepEqual(report.page, { title: 'Report', order: 2 });
      assert.equal(report.groupActions, undefined); // only the owner sees each group's actions
      assert.equal(report.groups, undefined); // an access key is not told the groups
    } finally {
      bob.close();
    }
  });
}
