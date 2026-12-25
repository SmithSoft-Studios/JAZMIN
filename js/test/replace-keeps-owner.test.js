// A file that takes the place of another keeps what protects it (spec 11): its permissions, its owner and its group,
// and on Windows its access list. A new file is its maker's, with its maker's group and the list its folder gives.
// Put in the place as it is, it shut out the file's owner (a file of another user, changed by root or by one of its
// group) and, on Windows, gave a file with a list of its own the list of its folder. Now the new file is given the
// owner and group first; where it cannot be, the new version's bytes are written into the file that is there.
import assert from 'node:assert/strict';
import childProcess, { execFileSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { JazminError, JazminKey, compact, exportFile, open, rotateKey, update, write } from '../src/index.js';

const posix = process.platform !== 'win32';
const root = process.getuid?.() === 0;
const WAS = [{ id: 1, name: 'Ann' }, { id: 2, name: 'Bob' }];
const NOW = [{ id: 7, name: 'Gus' }, { id: 8, name: 'Hal' }, { id: 9, name: 'Ivy' }];

function folderOf(t) {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-keeps-'));
  t.after(() => fs.rmSync(folder, { recursive: true, force: true }));
  return folder;
}

function read(file, options) {
  const reader = open(file, options);
  try {
    return [...reader.rows()];
  } finally {
    reader.close();
  }
}

/** Each call that puts a new version in a file's place: [what it is, the file it makes first, the call, the check]. */
function calls(folder) {
  const file = path.join(folder, 'people.jzm');
  const csv = path.join(folder, 'people.csv');
  const key = JazminKey.generate();
  const newKey = JazminKey.generate();
  return [
    ['write over the file', file, () => write(file, WAS), () => write(file, NOW), () => assert.deepEqual(read(file), NOW)],
    ['exportFile over a file', csv, () => { write(file, NOW); fs.writeFileSync(csv, 'kept\r\n'); }, () => {
      const reader = open(file);
      try {
        exportFile(reader, 'csv', csv);
      } finally {
        reader.close();
      }
    }, () => assert.equal(fs.readFileSync(csv, 'utf8'), 'id,name\r\n7,Gus\r\n8,Hal\r\n9,Ivy\r\n')],
    ['update', file, () => write(file, WAS), () => update(file, { insert: [{ id: 3, name: 'Cy' }] }), () => assert.equal(read(file).length, 3)],
    ['compact', file, () => write(file, WAS), () => compact(file), () => assert.deepEqual(read(file), WAS)],
    ['rotateKey', file, () => write(file, WAS, { key }), () => rotateKey(file, { key, newKey }), () => assert.deepEqual(read(file, { key: newKey }), WAS)],
  ];
}

const besides = (folder, ...names) => fs.readdirSync(folder).filter((name) => !names.includes(name));

test('a file of another owner and group keeps both, and its permissions, when root puts a new version in its place', { skip: !root }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call, check] of calls(folder)) {
    for (const name of fs.readdirSync(folder)) fs.rmSync(path.join(folder, name));
    make();
    fs.chownSync(target, 1234, 2345);
    fs.chmodSync(target, 0o640);
    call();
    const now = fs.statSync(target);
    assert.deepEqual([now.uid, now.gid, now.mode & 0o7777], [1234, 2345, 0o640], what);
    check();
    assert.deepEqual(besides(folder, 'people.jzm', 'people.csv'), [], `${what}: nothing is left beside it`);
  }
});

test('a file of one\'s own in another of one\'s groups keeps that group', { skip: !posix || root }, (t) => {
  const mine = process.getgid();
  const other = process.getgroups().find((group) => group !== mine);
  if (other === undefined) return t.skip('this user is in one group only');
  const folder = folderOf(t);
  for (const [what, target, make, call, check] of calls(folder)) {
    for (const name of fs.readdirSync(folder)) fs.rmSync(path.join(folder, name));
    make();
    fs.chownSync(target, -1, other);
    fs.chmodSync(target, 0o660);
    const was = fs.statSync(target).ino;
    call();
    const now = fs.statSync(target);
    assert.deepEqual([now.gid, now.mode & 0o7777], [other, 0o660], what);
    assert.notEqual(now.ino, was, `${what}: a new file took the place, in one step`);
    check();
  }
  return undefined;
});

/** What the system says of an open file, with one number of it changed for the file that is `target` now. */
function saidOf(t, target, change) {
  const { ino } = fs.statSync(target, { bigint: true });
  const fstatSync = fs.fstatSync;
  t.mock.method(fs, 'fstatSync', (fd, options) => {
    const stats = fstatSync(fd, options);
    if (BigInt(stats.ino) === ino) change(stats, typeof stats.uid === 'bigint' ? 1n : 1);
    return stats;
  });
  return (fd) => (fstatSync(fd, { bigint: true }).ino === ino ? 'the file' : 'the file beside');
}

/**
 * As for a file whose owner is another user: the system says so, and refuses to give a file to that owner. All of
 * it is asked of open files (fstat, fchown), never of a name.
 */
function asAnothersFile(t, target) {
  const which = saidOf(t, target, (stats, one) => { stats.uid += one; });
  const asked = [];
  t.mock.method(fs, 'fchownSync', (fd, uid, gid) => {
    asked.push([which(fd), uid, gid]);
    throw Object.assign(new Error('EPERM: operation not permitted, fchown'), { code: 'EPERM' });
  });
  t.mock.method(fs, 'chownSync', () => assert.fail('an owner is given to an open file, never by a name'));
  t.mock.method(fs, 'chmodSync', () => assert.fail('permissions are given to an open file, never by a name'));
  return asked;
}

test('where a new file cannot be given the owner, the new version is written into the file that is there', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call, check] of calls(folder)) {
    for (const name of fs.readdirSync(folder)) fs.rmSync(path.join(folder, name));
    make();
    fs.chmodSync(target, 0o640);
    const was = fs.lstatSync(target);
    const asked = asAnothersFile(t, target);
    try {
      call();
    } finally {
      t.mock.restoreAll();
    }
    assert.deepEqual(asked, [['the file beside', was.uid + 1, was.gid]], `${what}: the owner was asked for, once, for the open file beside`);
    const now = fs.lstatSync(target);
    assert.equal(now.ino, was.ino, `${what}: it is the file that was there`);
    assert.deepEqual([now.uid, now.gid, now.mode & 0o7777], [was.uid, was.gid, 0o640], what);
    check();
    assert.deepEqual(besides(folder, 'people.jzm', 'people.csv'), [], `${what}: nothing is left beside it`);
  }
});

test('a shorter new version written into the file leaves none of the old one, also when the system takes its pieces in parts', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  const fresh = path.join(folder, 'fresh.jzm');
  write(fresh, WAS);
  const size = fs.statSync(fresh).size;
  fs.rmSync(fresh);
  write(file, Array.from({ length: 20_000 }, (_, id) => ({ id, name: `name ${id}` })));
  assert.ok(fs.statSync(file).size > 10 * size);
  const was = fs.lstatSync(file).ino;
  const asked = asAnothersFile(t, file);
  const writeSync = fs.writeSync;
  let parts = 0;
  t.mock.method(fs, 'writeSync', (fd, buffer, offset, length, position) => {
    // Once the owner was asked for, the pieces are those written into the file: each is taken 100 bytes at a time.
    if (!asked.length) return writeSync(fd, buffer, offset, length, position);
    parts++;
    return writeSync(fd, buffer, offset, Math.min(length, 100), position);
  });
  try {
    write(file, WAS);
  } finally {
    t.mock.restoreAll();
  }
  assert.ok(parts >= size / 100, `${parts} parts for ${size} bytes`);
  assert.equal(fs.lstatSync(file).ino, was, 'it is the file that was there');
  assert.equal(fs.statSync(file).size, size, 'as long as the new version, and no longer');
  assert.deepEqual(read(file), WAS);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
});

// A symbolic link leads where the user who made it chose. Written into, the file would be one of that user's choosing.
test('a symbolic link at the path is followed to write into its file only where the link is the writer\'s own', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  const real = path.join(folder, 'real.jzm');
  const link = path.join(folder, 'people.jzm');
  write(real, WAS);
  fs.symlinkSync(real, link);
  const number = fs.statSync(real, { bigint: true }).ino;
  asAnothersFile(t, real);
  try {
    update(link, { insert: [{ id: 3, name: 'Cy' }] });
  } finally {
    t.mock.restoreAll();
  }
  assert.ok(fs.lstatSync(link).isSymbolicLink(), 'the link stays');
  assert.equal(fs.statSync(real, { bigint: true }).ino, number, 'its file was written into');
  assert.equal(read(real).length, 3);
  // The same link, as made by another user.
  const was = fs.readFileSync(real);
  asAnothersFile(t, real);
  const lstatSync = fs.lstatSync;
  t.mock.method(fs, 'lstatSync', (file, options) => {
    const stats = lstatSync(file, options);
    if (file === link) stats.uid += typeof stats.uid === 'bigint' ? 1n : 1;
    return stats;
  });
  let thrown = null;
  try {
    update(link, { insert: [{ id: 4, name: 'Di' }] });
  } catch (error) {
    thrown = error;
  } finally {
    t.mock.restoreAll();
  }
  assert.ok(thrown instanceof JazminError, String(thrown?.stack));
  assert.match(thrown.message, /people\.jzm: it is a symbolic link made by another user, and the file it leads to is not written into\. Give the path of the file itself\. It was not changed\.$/);
  assert.deepEqual(fs.readFileSync(real), was);
  assert.ok(fs.lstatSync(link).isSymbolicLink());
  assert.deepEqual(besides(folder, 'people.jzm', 'real.jzm'), []);
});

test('a file that cannot be written into either is refused with its path, and stays as it was', { skip: !posix || process.getuid() === 0 }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  fs.chmodSync(file, 0o444);
  const was = fs.readFileSync(file);
  asAnothersFile(t, file);
  let thrown = null;
  try {
    update(file, { insert: [{ id: 3, name: 'Cy' }] });
  } catch (error) {
    thrown = error;
  } finally {
    t.mock.restoreAll();
  }
  assert.ok(thrown instanceof JazminError, String(thrown?.stack));
  assert.match(thrown.message, /people\.jzm: a new file cannot be given its owner, group or access list, and the file itself cannot be written \(EACCES.*\)\. It was not changed\.$/);
  assert.equal(thrown.code, 'EACCES');
  assert.deepEqual(fs.readFileSync(file), was);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
});

test('an owner this system has no number for cannot be given, and the new version is written into the file', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  const number = fs.statSync(file, { bigint: true }).ino;
  saidOf(t, file, (stats, one) => { stats.uid += one; });
  // As in a container that maps only some users: the system has no such user to give the file to.
  t.mock.method(fs, 'fchownSync', () => { throw Object.assign(new Error('EINVAL: invalid argument, fchown'), { code: 'EINVAL' }); });
  try {
    update(file, { insert: [{ id: 3, name: 'Cy' }] });
  } finally {
    t.mock.restoreAll();
  }
  assert.equal(fs.statSync(file, { bigint: true }).ino, number, 'it is the file that was there');
  assert.equal(read(file).length, 3);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
});

test('another error of the system when the owner is given is that error, and the file stays as it was', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call] of calls(folder)) {
    for (const name of fs.readdirSync(folder)) fs.rmSync(path.join(folder, name));
    make();
    const was = fs.readFileSync(target);
    saidOf(t, target, (stats, one) => { stats.gid += one; });
    t.mock.method(fs, 'fchownSync', () => { throw Object.assign(new Error('EIO: i/o error, fchown'), { code: 'EIO' }); });
    try {
      assert.throws(call, { code: 'EIO' }, what);
    } finally {
      t.mock.restoreAll();
    }
    assert.deepEqual(fs.readFileSync(target), was, what);
    assert.deepEqual(besides(folder, 'people.jzm', 'people.csv'), [], `${what}: its file beside is removed`);
  }
});

test('a write into the file that fails before a byte of it is written is that error, and the file stays as it was', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  const was = fs.readFileSync(file);
  const asked = asAnothersFile(t, file);
  const readSync = fs.readSync;
  // Once the owner was asked for, what is read is the new version, to write it into the file: it cannot be read.
  t.mock.method(fs, 'readSync', (...given) => {
    if (asked.length) throw Object.assign(new Error('EIO: i/o error, read'), { code: 'EIO' });
    return readSync(...given);
  });
  try {
    assert.throws(() => write(file, NOW), { code: 'EIO' });
  } finally {
    t.mock.restoreAll();
  }
  assert.deepEqual(fs.readFileSync(file), was);
  assert.deepEqual(besides(folder, 'people.jzm'), [], 'the new version is removed, as after any write that fails');
});

test('a write into the file that fails part way says where the whole new version is, and leaves it there', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  // More than one block of a megabyte, of text that does not pack.
  const many = Array.from({ length: 40_000 }, (_, id) => ({ id, name: crypto.randomBytes(24).toString('hex') }));
  const asked = asAnothersFile(t, file);
  const writeSync = fs.writeSync;
  let pieces = 0;
  t.mock.method(fs, 'writeSync', (...given) => {
    // Once the owner was asked for, the pieces are those written into the file: the second finds the disk full.
    if (asked.length && ++pieces === 2) throw Object.assign(new Error('ENOSPC: no space left on device, write'), { code: 'ENOSPC' });
    return writeSync(...given);
  });
  let thrown;
  try {
    write(file, many);
  } catch (error) {
    thrown = error;
  } finally {
    t.mock.restoreAll();
  }
  assert.ok(thrown instanceof JazminError, String(thrown));
  assert.match(thrown.message, /people\.jzm could not be written whole \(ENOSPC[^)]*\)\. Its new version is whole in .*people\.jzm\.[0-9a-f]{12}\.new: put that file in its place\.$/);
  assert.equal(thrown.cause.code, 'ENOSPC');
  const [kept, ...others] = besides(folder, 'people.jzm');
  assert.match(kept, /^people\.jzm\.[0-9a-f]{12}\.new$/);
  assert.deepEqual(others, [], 'the whole new version, and nothing else, is beside the file');
  assert.equal(read(path.join(folder, kept)).length, 40_000);
  assert.throws(() => read(file), JazminError, 'the file is part old and part new: it is refused, not read as either');
});

test('the file beside is its maker\'s alone while it is written, in a write and in an update, and has the file\'s permissions after', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  fs.chmodSync(file, 0o664);
  /** The permissions of what is beside the file now (the lock of an update is no part of the file). */
  const look = () => besides(folder, 'people.jzm', 'people.jzm.lock').map((name) => fs.statSync(path.join(folder, name)).mode & 0o777);
  let seen = [];
  function* looking(from) {
    for (let id = from; id < from + 5000; id++) yield { id, name: `name ${id}` };
    seen = look();
  }
  // The columns are given, so that the rows are written as they come and not looked through first.
  write(file, looking(10), { columns: [{ name: 'id', type: 'int' }, { name: 'name', type: 'string' }], chunkRows: 1000 });
  assert.deepEqual(seen, [0o600], 'a write: one file beside it, for its maker alone');
  assert.equal(fs.statSync(file).mode & 0o777, 0o664);
  seen = [];
  update(file, { insert: looking(6000) });
  assert.deepEqual(seen, [0o600], 'an update: one file beside it, for its maker alone');
  assert.equal(fs.statSync(file).mode & 0o777, 0o664);
  assert.equal(read(file).length, 10_000);
});

// Windows: the lists are read with the system's own tool.
const icacls = path.join(process.env.SystemRoot ?? '', 'System32', 'icacls.exe');
/** A file's access list: its entries, each as "who:(what)", those that come from the folder marked (I). */
const listOf = (file) => execFileSync(icacls, [file], { encoding: 'latin1' }).split(/\r?\n/)
  .map((line) => line.replace(file, '').trim()).filter((line) => /:\(/.test(line)).map((line) => line.replace(/^.*\\/, '')).sort();
/**
 * Gives a file a list of its own: one entry, the user who runs this, and nothing from its folder. Where a folder
 * gives its files nothing (a CI machine), a new file has entries of its own for the system and the administrators:
 * they are taken off too, with those of the other groups that every user is in.
 */
const alone = (file) => execFileSync(icacls, [file, '/inheritance:r', '/grant:r', `${process.env.USERNAME}:F`,
  '/remove:g', '*S-1-5-18', '*S-1-5-32-544', '*S-1-5-32-545', '*S-1-5-11', '*S-1-1-0'], { stdio: 'ignore' });

/** Counts the programs that a call starts. */
function programs(t, call) {
  const run = childProcess.execFileSync;
  let started = 0;
  t.mock.method(childProcess, 'execFileSync', (...given) => {
    started++;
    return run(...given);
  });
  try {
    call();
  } finally {
    t.mock.restoreAll();
  }
  return started;
}

/** Waits past a step of the clock that gives files their times (1 ms to 16 ms on Windows). */
const pastAStep = () => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 40);

const COLUMNS = [{ name: 'id', type: 'int' }, { name: 'name', type: 'string' }];

// Linux: the entries a file was given beyond its owner, its group and its permissions (setfacl). Node has no call
// that reads or gives them, so the library asks the system's getfacl, or its ls where getfacl is not installed.
const linux = process.platform === 'linux';

/** The extended access list of a file as the system's tool gives it, or null where this system has no tool or takes none. */
function extendedList(file) {
  try {
    return execFileSync('getfacl', ['-c', '-n', '-E', '--', file], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  } catch {
    return null;
  }
}

/** A folder whose files can be given extended access lists, or null (the test is then passed over). */
function folderWithLists(t) {
  if (!linux) return null;
  const folder = folderOf(t);
  const probe = path.join(folder, 'probe');
  fs.writeFileSync(probe, '');
  try {
    execFileSync('setfacl', ['-m', 'u:1234:r', probe], { stdio: 'ignore' });
  } catch {
    return null;
  }
  const can = extendedList(probe)?.includes('user:1234:r--') === true;
  fs.rmSync(probe);
  return can ? folder : null;
}

/** Runs a body as on a system where some of the tools are not installed. */
function without(t, tools, body) {
  const existsSync = fs.existsSync;
  t.mock.method(fs, 'existsSync', (file) => (tools.includes(path.basename(String(file))) ? false : existsSync(file)));
  try {
    return body();
  } finally {
    t.mock.restoreAll();
  }
}

test('Linux: a file with an extended access list keeps it: the new version is written into the file', { skip: !linux }, (t) => {
  const folder = folderWithLists(t);
  if (folder === null) return t.skip('this system has no setfacl and getfacl, or its files take no extended lists');
  for (const [what, target, make, call, check] of calls(folder)) {
    for (const name of fs.readdirSync(folder)) fs.rmSync(path.join(folder, name));
    make();
    fs.chmodSync(target, 0o600);
    // One more user may read and write; the file's group may do nothing. Its permissions now read 660.
    execFileSync('setfacl', ['-m', 'u:1234:rw', '-m', 'g::---', target]);
    const was = extendedList(target);
    assert.match(was, /user:1234:rw-\n(.*\n)*group::---/, what);
    const ino = fs.statSync(target).ino;
    call();
    assert.equal(extendedList(target), was, what);
    assert.equal(fs.statSync(target).ino, ino, `${what}: it is the file that was there`);
    check();
    assert.deepEqual(besides(folder, 'people.jzm', 'people.csv'), [], `${what}: nothing is left beside it`);
  }
});

test('Linux: a file with no extended list keeps having none in a folder that gives new files one', { skip: !linux }, (t) => {
  const folder = folderWithLists(t);
  if (folder === null) return t.skip('this system has no setfacl and getfacl, or its files take no extended lists');
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  fs.chmodSync(file, 0o640);
  execFileSync('setfacl', ['-d', '-m', 'u:1234:rw', folder]); // from now on a new file in the folder lets one more user in
  const was = extendedList(file);
  assert.doesNotMatch(was, /user:1234/);
  update(file, { insert: [{ id: 3, name: 'Cy' }] });
  assert.equal(extendedList(file), was);
  assert.equal(fs.statSync(file).mode & 0o7777, 0o640);
  assert.equal(read(file).length, 3);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
});

// The permissions a new file is given open it, through a list its folder gave it, to the people of that list. Where
// the lists differ its bytes are written into the file, and it is its maker's alone again while they are.
test('Linux: the file beside is its maker\'s alone while its bytes are written into the file', { skip: !linux }, (t) => {
  const folder = folderWithLists(t);
  if (folder === null) return t.skip('this system has no setfacl and getfacl, or its files take no extended lists');
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  fs.chmodSync(file, 0o640);
  execFileSync('setfacl', ['-d', '-m', 'u:1234:rw', folder]);
  const number = fs.statSync(file, { bigint: true }).ino;
  const seen = []; // the permissions of the file beside, each time a file is put on storage
  const fsyncSync = fs.fsyncSync;
  t.mock.method(fs, 'fsyncSync', (fd) => {
    fsyncSync(fd);
    for (const name of besides(folder, 'people.jzm', 'people.jzm.lock')) seen.push(fs.statSync(path.join(folder, name)).mode & 0o777);
  });
  try {
    update(file, { insert: [{ id: 3, name: 'Cy' }] });
  } finally {
    t.mock.restoreAll();
  }
  assert.equal(fs.statSync(file, { bigint: true }).ino, number, 'the new version was written into the file');
  assert.ok(seen.length >= 3, `while it was written, and while its bytes were written into the file: ${seen}`);
  assert.deepEqual([...new Set(seen)], [0o600]);
  assert.equal(read(file).length, 3);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
});

test('Linux: a file with the list its folder gives is replaced in one step, and a reader that has it open keeps its rows', { skip: !linux }, (t) => {
  const folder = folderWithLists(t);
  if (folder === null) return t.skip('this system has no setfacl and getfacl, or its files take no extended lists');
  execFileSync('setfacl', ['-d', '-m', 'u:1234:rw', folder]);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  const was = extendedList(file);
  assert.match(was, /user:1234:rw-/);
  const ino = fs.statSync(file).ino;
  const reader = open(file);
  t.after(() => reader.close());
  update(file, { insert: [{ id: 3, name: 'Cy' }] });
  assert.equal(extendedList(file), was);
  assert.notEqual(fs.statSync(file).ino, ino, 'a new file took the place');
  assert.deepEqual([...reader.rows()], WAS);
  assert.equal(read(file).length, 3);
});

test('Linux: without getfacl the system\'s ls tells that a file has an extended list, and it is kept', { skip: !linux }, (t) => {
  const folder = folderWithLists(t);
  if (folder === null) return t.skip('this system has no setfacl and getfacl, or its files take no extended lists');
  const file = path.join(folder, 'people.jzm');
  const plain = path.join(folder, 'plain.jzm');
  write(file, WAS);
  write(plain, WAS);
  execFileSync('setfacl', ['-m', 'u:1234:rw', '-m', 'g::---', file]);
  const was = extendedList(file);
  const [ino, plainIno] = [fs.statSync(file).ino, fs.statSync(plain).ino];
  // A line end in a file's name: what ls prints for the two files is still two lines.
  const odd = path.join(folder, 'peo\nple.jzm');
  write(odd, WAS);
  execFileSync('setfacl', ['-m', 'u:1234:rw', '-m', 'g::---', odd]);
  const oddWas = extendedList(odd);
  without(t, ['getfacl'], () => {
    update(file, { insert: [{ id: 3, name: 'Cy' }] });
    update(plain, { insert: [{ id: 3, name: 'Cy' }] });
    update(odd, { insert: [{ id: 3, name: 'Cy' }] });
  });
  assert.equal(extendedList(odd), oddWas, 'a file with a line end in its name');
  fs.rmSync(odd);
  assert.equal(extendedList(file), was);
  assert.equal(fs.statSync(file).ino, ino, 'written into the file that was there');
  assert.notEqual(fs.statSync(plain).ino, plainIno, 'a file with no extended list is replaced in one step');
  assert.equal(read(file).length, 3);
  assert.equal(read(plain).length, 3);
  assert.deepEqual(besides(folder, 'people.jzm', 'plain.jzm'), []);
});

test('Linux: where the system has no tool that tells, a file is replaced in one step, as it was before', { skip: !linux }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  fs.chmodSync(file, 0o640);
  const ino = fs.statSync(file).ino;
  const run = childProcess.execFileSync;
  const ran = [];
  t.mock.method(childProcess, 'execFileSync', (...given) => {
    ran.push(given[0]);
    return run(...given);
  });
  without(t, ['getfacl', 'ls'], () => update(file, { insert: [{ id: 3, name: 'Cy' }] }));
  assert.deepEqual(ran, [], 'no program is run');
  assert.notEqual(fs.statSync(file).ino, ino);
  assert.equal(fs.statSync(file).mode & 0o7777, 0o640);
  assert.equal(read(file).length, 3);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
});

test('Linux: the tools are those of the system\'s own folders, and never a program of the same name found by PATH', { skip: !linux }, (t) => {
  const folder = folderOf(t);
  const planted = path.join(folder, 'bin');
  fs.mkdirSync(planted);
  for (const name of ['getfacl', 'ls']) {
    fs.writeFileSync(path.join(planted, name), `#!/bin/sh\necho ran > '${path.join(folder, 'ran')}'\n`, { mode: 0o755 });
  }
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  const PATH = process.env.PATH;
  process.env.PATH = `${planted}:${PATH}`;
  const run = childProcess.execFileSync;
  const ran = [];
  t.mock.method(childProcess, 'execFileSync', (...given) => {
    ran.push(given[0]);
    return run(...given);
  });
  try {
    update(file, { insert: [{ id: 3, name: 'Cy' }] });
  } finally {
    process.env.PATH = PATH;
    t.mock.restoreAll();
  }
  assert.ok(ran.every((program) => /^\/(usr\/)?bin\/(getfacl|ls)$/.test(program)), ran.join(' '));
  assert.equal(fs.existsSync(path.join(folder, 'ran')), false);
  assert.equal(read(file).length, 3);
});

test('Windows: a file with an access list of its own keeps it, and a file with its folder\'s list keeps that', { skip: posix }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call, check] of calls(folder)) {
    for (const own of [true, false]) {
      for (const name of fs.readdirSync(folder)) fs.rmSync(path.join(folder, name));
      make();
      if (own) alone(target);
      const was = listOf(target);
      // The list a new file gets is its folder's, or where the folder gives nothing the system's own for this user.
      if (own) assert.deepEqual(was.map((entry) => entry.includes('(I)')), [false], 'a list of its own, of one entry');
      else assert.ok(was.length > 1, 'the list a new file gets has more than one entry');
      call();
      assert.deepEqual(listOf(target), was, `${what}, ${own ? 'a list of its own' : 'the list of its folder'}`);
      check();
      assert.deepEqual(besides(folder, 'people.jzm', 'people.csv'), [], `${what}: nothing is left beside it`);
    }
  }
});

// The system's tool takes a path from its drive, with backslashes. A path given otherwise names the same file.
test('Windows: a path with forward slashes, or from the working folder, is replaced in one step as well', { skip: posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  const from = path.relative(process.cwd(), file);
  const spellings = [file.replaceAll('\\', '/'), ...(path.isAbsolute(from) ? [] : [from, from.replaceAll('\\', '/')])];
  for (const spelt of spellings) {
    write(file, WAS);
    pastAStep();
    const was = fs.statSync(file, { bigint: true }).ino;
    assert.equal(programs(t, () => update(spelt, { insert: [{ id: 3, name: 'Cy' }] })), 1, `${spelt}: the lists were read once, and were the same`);
    assert.notEqual(fs.statSync(file, { bigint: true }).ino, was, `${spelt}: a new file took the place`);
    assert.equal(read(file).length, 3, spelt);
    assert.deepEqual(besides(folder, 'people.jzm'), [], spelt);
  }
});

test('Windows: a read-only file is read-only after its new version took its place', { skip: posix }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call, check] of calls(folder)) {
    if (what.includes('over')) continue; // a write over a file that is read-only is refused by the system, as before
    for (const name of fs.readdirSync(folder)) fs.rmSync(path.join(folder, name));
    make();
    fs.chmodSync(target, 0o444);
    try {
      call();
      assert.equal(fs.statSync(target).mode & 0o222, 0, `${what}: it is read-only still`);
    } finally {
      fs.chmodSync(target, 0o666);
    }
    check();
    assert.deepEqual(besides(folder, 'people.jzm', 'people.csv'), [], `${what}: nothing is left beside it`);
  }
});

test('Windows: with its folder\'s list a file is replaced in one step, and a reader that has it open keeps its rows', { skip: posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  const reader = open(file);
  t.after(() => reader.close());
  update(file, { insert: [{ id: 3, name: 'Cy' }] });
  write(file, NOW);
  assert.deepEqual([...reader.rows()], WAS, 'the version it opened');
  assert.deepEqual(read(file), NOW);
});

test('Windows: where the lists cannot be read, the new version is written into the file, which keeps its list', { skip: posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  alone(file);
  const was = listOf(file);
  const { SystemRoot, windir } = process.env;
  t.after(() => Object.assign(process.env, { SystemRoot, windir }));
  process.env.SystemRoot = folder; // no icacls there
  process.env.windir = folder;
  try {
    update(file, { insert: [{ id: 3, name: 'Cy' }] });
    write(file, NOW);
  } finally {
    Object.assign(process.env, { SystemRoot, windir });
  }
  assert.deepEqual(listOf(file), was);
  assert.deepEqual(read(file), NOW);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
  // The tool runs, and what it writes names neither file: the lists are not known, so they are not the same.
  t.mock.method(childProcess, 'execFileSync', (program, given) => {
    fs.writeFileSync(given[2], 'another.jzm\r\nD:(A;;FA;;;WD)\r\n', 'utf16le');
  });
  try {
    update(file, { insert: [{ id: 3, name: 'Cy' }] });
  } finally {
    t.mock.restoreAll();
  }
  assert.deepEqual(listOf(file), was);
  assert.equal(read(file).length, 4);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
});

test('Windows: a path in other capitals than the folder has names the same file, which is replaced in one step', { skip: posix }, (t) => {
  const folder = folderOf(t);
  write(path.join(folder, 'People.JZM'), WAS);
  const file = path.join(folder, 'people.jzm');
  const reader = open(file);
  t.after(() => reader.close());
  const run = childProcess.execFileSync;
  let asked = 0;
  t.mock.method(childProcess, 'execFileSync', (...given) => {
    asked++;
    return run(...given);
  });
  pastAStep();
  update(file, { insert: [{ id: 3, name: 'Cy' }] });
  pastAStep();
  update(file, { insert: [{ id: 4, name: 'Di' }] });
  t.mock.restoreAll();
  assert.equal(asked, 2, 'the lists were read, and were the same');
  assert.deepEqual([...reader.rows()], WAS, 'a reader that had it open keeps the version it opened: a new file took the place');
  assert.equal(read(file).length, 4);
});

// The system's tool takes the pattern as the folder takes names: here it gives the one file, and not the other.
test('Windows: in a folder that tells capitals apart, the list read is that of the file with the name as it is given', { skip: posix }, (t) => {
  const folder = folderOf(t);
  try {
    execFileSync('fsutil.exe', ['file', 'setCaseSensitiveInfo', folder, 'enable'], { stdio: 'ignore' });
  } catch {
    return t.skip('this system cannot make a folder that tells capitals apart');
  }
  const first = path.join(folder, 'People.jzm'); // the folder gives this one first
  const file = path.join(folder, 'people.jzm');
  write(first, NOW);
  write(file, WAS);
  assert.deepEqual(fs.readdirSync(folder).sort(), ['People.jzm', 'people.jzm']);
  alone(file);
  const own = listOf(file);
  assert.equal(own.length, 1);
  update(file, { insert: [{ id: 3, name: 'Cy' }] });
  assert.deepEqual(listOf(file), own);
  assert.equal(read(file).length, 3);
  assert.deepEqual(read(first), NOW);
  assert.deepEqual(besides(folder, 'People.jzm', 'people.jzm'), []);
});

// The file beside holds the whole new version. A new file has the list its folder gives, which may let in people
// that the file's own list does not: so the lists are read when the file beside is made, before a byte is written to
// it, and where they differ it is closed to all but its owner.
test('Windows: the file beside a file with a list of its own is closed to all but its owner while it is written', { skip: posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  alone(file);
  const own = listOf(file);
  /** The lists of what is beside the file now (the lock of an update is no part of the file). */
  const look = () => besides(folder, 'people.jzm', 'people.jzm.lock').map((name) => listOf(path.join(folder, name)));
  let seen = [];
  function* looking(from) {
    for (let id = from; id < from + 5000; id++) yield { id, name: `name ${id}` };
    seen = look();
  }
  write(file, looking(10), { columns: COLUMNS, chunkRows: 1000 });
  assert.equal(seen.length, 1, 'a write: one file beside it');
  assert.ok(seen[0].length >= 1 && seen[0].every((entry) => !entry.includes('(I)')), `a write: nothing from the folder: ${seen[0]}`);
  assert.ok(seen[0].some((entry) => /^OWNER RIGHTS:\(F\)$/.test(entry)), `a write: its owner's: ${seen[0]}`);
  assert.deepEqual(listOf(file), own);
  seen = [];
  update(file, { insert: looking(6000) });
  assert.equal(seen.length, 1, 'an update: one file beside it');
  assert.ok(seen[0].length >= 1 && seen[0].every((entry) => !entry.includes('(I)')), `an update: nothing from the folder: ${seen[0]}`);
  assert.deepEqual(listOf(file), own);
  assert.equal(read(file).length, 10_000);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
});

// The lists are read at each replace, when the file beside is made. A file is not remembered from one replace to the
// next as one whose list was read: the time of a file's last change moves in steps (about 1 ms, and to some 16 ms),
// so a list changed straight after a replace would look as it was, and the next replace would undo the change.
test('Windows: the lists are read at each replace, and a list given to the file between two of them is kept', { skip: posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  pastAStep();
  assert.equal(programs(t, () => update(file, { insert: [{ id: 3, name: 'Cy' }] })), 1);
  pastAStep();
  assert.equal(programs(t, () => update(file, { insert: [{ id: 4, name: 'Di' }] })), 1, 'the file is as this process left it, and is asked about again');
  pastAStep();
  assert.equal(programs(t, () => write(file, WAS)), 1);
  pastAStep();
  assert.equal(programs(t, () => compact(file)), 1);
  alone(file); // a list of its own, given by another program between two replaces
  const own = listOf(file);
  assert.equal(own.length, 1);
  assert.equal(programs(t, () => update(file, { insert: [{ id: 5, name: 'Ed' }] })), 2, 'the lists are read, and the file beside is closed');
  assert.deepEqual(listOf(file), own);
  assert.equal(programs(t, () => write(file, NOW)), 2);
  assert.deepEqual(listOf(file), own);
  assert.deepEqual(read(file), NOW);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
});

test('Windows: a list given to the file while its new version is written is kept', { skip: posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  pastAStep();
  let own;
  function* changing() {
    for (let id = 10; id < 3010; id++) yield { id, name: `name ${id}` };
    alone(file); // by another program, after the lists were read and were the same
    own = listOf(file);
  }
  const run = childProcess.execFileSync;
  const started = [];
  t.mock.method(childProcess, 'execFileSync', (...given) => {
    if (given[1].includes('/save')) started.push('lists');
    return run(...given);
  });
  try {
    write(file, changing(), { columns: COLUMNS, chunkRows: 1000 });
  } finally {
    t.mock.restoreAll();
  }
  assert.deepEqual(started, ['lists', 'lists'], 'read when the file beside was made, and again as the file had changed');
  assert.equal(own.length, 1);
  assert.deepEqual(listOf(file), own);
  assert.equal(read(file).length, 3000);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
});

test('Windows: a file last changed in the same step of the clock as its file beside was made has its lists read again', { skip: posix }, (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  pastAStep();
  const statSync = fs.statSync;
  const run = childProcess.execFileSync;
  let started = 0;
  t.mock.method(childProcess, 'execFileSync', (...given) => {
    started++;
    return run(...given);
  });
  // The file beside is made in the step of the clock in which the file was last changed: a change of the file's list
  // in that step, after the lists were read, would leave the file's time as it is.
  t.mock.method(fs, 'statSync', (target, options) => {
    const stats = statSync(target, options);
    if (options?.bigint && String(target).endsWith('.tmp')) stats.birthtimeNs = statSync(file, { bigint: true }).ctimeNs;
    return stats;
  });
  try {
    update(file, { insert: [{ id: 3, name: 'Cy' }] });
  } finally {
    t.mock.restoreAll();
  }
  assert.equal(started, 2);
  assert.equal(read(file).length, 3);
  assert.deepEqual(besides(folder, 'people.jzm'), []);
});
