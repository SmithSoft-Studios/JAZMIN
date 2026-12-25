// What a new version is given when it takes a file's place (its owner, its group, its permissions; spec 11) is given
// to the open file it was written to, and is that of the open file it was made from. A name in a folder leads to
// whatever is put under it, and the folder may be one that others can write in: so nothing is given, read or written
// by the name of the file beside, and a file put under a name meanwhile is not touched.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { JazminError, JazminKey, compact, exportFile, open, rotateKey, update, write } from '../src/index.js';

const posix = process.platform !== 'win32';
const linux = process.platform === 'linux';
const root = process.getuid?.() === 0;
const WAS = [{ id: 1, name: 'Ann' }, { id: 2, name: 'Bob' }];
const NOW = [{ id: 7, name: 'Gus' }, { id: 8, name: 'Hal' }, { id: 9, name: 'Ivy' }];
const BESIDE = /\.[0-9a-f]{12}\.tmp$/;

function folderOf(t) {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-open-'));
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

/** Each call that puts a new version in a file's place: [what it is, the file, what makes it first, the call, the check]. */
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

const others = (folder, ...names) => fs.readdirSync(folder).filter((name) => !names.includes(name));

/**
 * Does something once in the middle of a call: 'read', when the file `target` has just been opened to read its old
 * version (the last of `opens` such opens: each call opens it once); 'made', when the file beside has just been
 * made; or 'written', when that file is put on storage, before it takes the place. For the last two, with the name of
 * the file beside.
 */
function once(t, when, folder, act, target, opens = 1) {
  let done = false;
  if (when === 'read') {
    const openSync = fs.openSync;
    let opened = 0;
    t.mock.method(fs, 'openSync', (file, flags, ...more) => {
      const fd = openSync(file, flags, ...more);
      if (file === target && (flags === 'r' || flags === fs.constants.O_RDONLY) && ++opened === opens) {
        done = true;
        act();
      }
      return fd;
    });
    return () => done;
  }
  if (when === 'made') {
    const openSync = fs.openSync;
    t.mock.method(fs, 'openSync', (file, flags, ...more) => {
      const fd = openSync(file, flags, ...more);
      // A file that must not exist yet: 'wx+', or on Windows the same as numbers (with nothing shared).
      const mustBeNew = typeof flags === 'number' ? (flags & fs.constants.O_EXCL) !== 0 : String(flags).startsWith('wx');
      if (!done && typeof file === 'string' && BESIDE.test(file) && mustBeNew) {
        done = true;
        act(file);
      }
      return fd;
    });
    return () => done;
  }
  const fsyncSync = fs.fsyncSync;
  t.mock.method(fs, 'fsyncSync', (fd) => {
    fsyncSync(fd);
    const name = fs.readdirSync(folder).find((one) => BESIDE.test(one));
    if (!done && name !== undefined) {
      done = true;
      act(path.join(folder, name));
    }
  });
  return () => done;
}

/** The calls that make a new version from the file they read, each with the number of times it opens the file to read. */
const readers = (folder) => calls(folder).flatMap((call) => {
  const opens = { update: 1, compact: 1, rotateKey: 1 }[call[0]]; // each opens the file once, and makes its new version from that open file
  return opens === undefined ? [] : [[...call, opens]];
});

/** Runs a call that is to be refused, and gives its error. */
function refused(t, call, what) {
  let thrown = null;
  try {
    call();
  } catch (error) {
    thrown = error;
  } finally {
    t.mock.restoreAll();
  }
  assert.ok(thrown instanceof JazminError, `${what}: ${thrown === null ? 'it was not refused' : thrown.stack}`);
  return thrown;
}

/** Starts over in a folder: every call of a test has the folder to itself. */
function emptied(folder) {
  for (const name of fs.readdirSync(folder)) fs.rmSync(path.join(folder, name), { recursive: true, force: true });
}

test('another file put under the name of the file beside is not touched, and does not take the place', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  for (const when of ['made', 'written']) {
    for (const [what, target, make, call] of calls(folder)) {
      const where = `${what}, when the file beside is ${when}`;
      emptied(folder);
      make();
      fs.chmodSync(target, 0o664);
      if (root) fs.chownSync(target, 1234, 2345);
      const before = fs.readFileSync(target);
      const another = path.join(folder, 'another');
      fs.writeFileSync(another, 'not this one', { mode: 0o600 });
      const owner = fs.statSync(another).uid;
      let link;
      once(t, when, folder, (beside) => {
        fs.rmSync(beside);
        fs.symlinkSync(another, beside);
        link = path.basename(beside);
      });
      const error = refused(t, call, where);
      assert.match(error.message, /was replaced by another meanwhile/, where);
      assert.equal(fs.readFileSync(another, 'utf8'), 'not this one', `${where}: its bytes`);
      const now = fs.statSync(another);
      assert.deepEqual([now.mode & 0o7777, now.uid], [0o600, owner], `${where}: its permissions and its owner`);
      const file = fs.lstatSync(target);
      assert.ok(file.isFile(), `${where}: the file is the file it was`);
      assert.deepEqual(fs.readFileSync(target), before, `${where}: with the bytes it had`);
      assert.equal(file.mode & 0o7777, 0o664, where);
      if (root) assert.deepEqual([file.uid, file.gid], [1234, 2345], where);
      // What is under the name is not this call's, and is left: only its own file is removed.
      assert.deepEqual(others(folder, 'people.jzm', 'people.csv', 'another'), [link], where);
    }
  }
});

test('a file beside that is moved away, with another file under its name, does not take the place', (t) => {
  const folder = folderOf(t);
  for (const when of ['made', 'written']) {
    for (const [what, target, make, call] of calls(folder)) {
      const where = `${what}, when the file beside is ${when}`;
      emptied(folder);
      make();
      const before = fs.readFileSync(target);
      let stranger;
      let held = false;
      once(t, when, folder, (beside) => {
        try {
          fs.renameSync(beside, path.join(folder, 'moved'));
        } catch (error) {
          // Windows: the file beside is open with nothing shared, and no other program moves it.
          if (process.platform !== 'win32' || error.code !== 'EBUSY') throw error;
          held = true;
          return;
        }
        fs.writeFileSync(beside, 'a stranger');
        stranger = beside;
      });
      if (process.platform === 'win32') {
        try {
          call();
        } finally {
          t.mock.restoreAll();
        }
        assert.ok(held, `${where}: the file beside was not to be moved away`);
        assert.deepEqual(others(folder, 'people.jzm', 'people.csv'), [], where);
        continue;
      }
      const error = refused(t, call, where);
      assert.match(error.message, /was replaced by another meanwhile/, where);
      assert.deepEqual(fs.readFileSync(target), before, `${where}: the file is as it was`);
      assert.equal(fs.readFileSync(stranger, 'utf8'), 'a stranger', `${where}: what is under the name is left as it is`);
    }
  }
});

/** The file is taken to be another user's, and no owner can be given: the new version is then written into the file. */
function asAnothersFile(t, target) {
  const { ino } = fs.statSync(target, { bigint: true });
  const fstatSync = fs.fstatSync;
  t.mock.method(fs, 'fstatSync', (fd, options) => {
    const stats = fstatSync(fd, options);
    if (BigInt(stats.ino) === ino) stats.uid += typeof stats.uid === 'bigint' ? 1n : 1;
    return stats;
  });
  t.mock.method(fs, 'fchownSync', () => {
    throw Object.assign(new Error('EPERM: operation not permitted, fchown'), { code: 'EPERM' });
  });
}

test('written into the file, the bytes are those that were written to the file beside, whatever is under its name', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call, check] of calls(folder)) {
    emptied(folder);
    make();
    const was = fs.lstatSync(target).ino;
    const another = path.join(folder, 'another');
    fs.writeFileSync(another, 'not this one', { mode: 0o600 });
    asAnothersFile(t, target);
    once(t, 'written', folder, (beside) => {
      fs.rmSync(beside);
      fs.symlinkSync(another, beside);
    });
    try {
      call();
    } finally {
      t.mock.restoreAll();
    }
    assert.equal(fs.lstatSync(target).ino, was, `${what}: it is the file that was there`);
    check();
    assert.equal(fs.readFileSync(another, 'utf8'), 'not this one', what);
    const [left, ...more] = others(folder, 'people.jzm', 'people.csv', 'another');
    assert.ok(BESIDE.test(left) && fs.lstatSync(path.join(folder, left)).isSymbolicLink(), `${what}: what is under the name is left`);
    assert.deepEqual(more, [], what);
  }
});

test('written into the file, it is the file the new version was made from, or nothing is written', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call] of calls(folder)) {
    for (const how of ['another file', 'a link to another file']) {
      const where = `${what}, ${how} in its place`;
      emptied(folder);
      make();
      const another = path.join(folder, 'another');
      fs.writeFileSync(another, 'not this one', { mode: 0o600 });
      asAnothersFile(t, target);
      once(t, 'written', folder, () => {
        if (how === 'another file') fs.renameSync(another, target);
        else {
          fs.rmSync(target);
          fs.symlinkSync(another, target);
        }
      });
      const error = refused(t, call, where);
      assert.match(error.message, /is not the file its new version was made from/, where);
      assert.equal(fs.readFileSync(target, 'utf8'), 'not this one', where);
      assert.equal(fs.statSync(target).mode & 0o7777, 0o600, where);
    }
  }
});

test('the permissions and the owner given are those of the file the new version was made from, not of one put in its place meanwhile', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call, check] of calls(folder)) {
    emptied(folder);
    make();
    fs.chmodSync(target, 0o640);
    if (root) fs.chownSync(target, 1234, 2345);
    const another = path.join(folder, 'another');
    fs.writeFileSync(another, 'not this one');
    fs.chmodSync(another, 0o666);
    once(t, 'written', folder, () => fs.renameSync(another, target));
    try {
      call();
    } finally {
      t.mock.restoreAll();
    }
    const now = fs.lstatSync(target);
    assert.equal(now.mode & 0o7777, 0o640, what);
    if (root) assert.deepEqual([now.uid, now.gid], [1234, 2345], what);
    check();
    assert.deepEqual(others(folder, 'people.jzm', 'people.csv'), [], what);
  }
});

test('they are those of the file that was opened to read, also where another is in its place before the file beside is made', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call, check, opens] of readers(folder)) {
    emptied(folder);
    make();
    fs.chmodSync(target, 0o640);
    if (root) fs.chownSync(target, 1234, 2345);
    const another = path.join(folder, 'another');
    fs.writeFileSync(another, 'not this one');
    fs.chmodSync(another, 0o666);
    const done = once(t, 'read', folder, () => fs.renameSync(another, target), target, opens);
    try {
      call();
    } finally {
      t.mock.restoreAll();
    }
    assert.ok(done(), `${what}: another file was put in its place`);
    const now = fs.lstatSync(target);
    assert.equal(now.mode & 0o7777, 0o640, what);
    if (root) assert.deepEqual([now.uid, now.gid], [1234, 2345], what);
    check();
  }
});

test('Linux: the permissions and the owner are read when the new version is whole: a change made while it was written is kept, in one step', { skip: !linux }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call, check] of calls(folder)) {
    emptied(folder);
    make();
    fs.chmodSync(target, 0o600);
    const number = fs.statSync(target).ino;
    const done = once(t, 'written', folder, () => {
      fs.chmodSync(target, 0o640);
      if (root) fs.chownSync(target, 1234, 2345);
    });
    try {
      call();
    } finally {
      t.mock.restoreAll();
    }
    assert.ok(done(), `${what}: the file was changed meanwhile`);
    const now = fs.lstatSync(target);
    assert.notEqual(now.ino, number, `${what}: the file is replaced in one step, and not written into`);
    assert.equal(now.mode & 0o7777, 0o640, what);
    if (root) assert.deepEqual([now.uid, now.gid], [1234, 2345], what);
    check();
    assert.deepEqual(others(folder, 'people.jzm', 'people.csv'), [], what);
  }
});

test('the file beside is a new file: a name that is taken already is not written to', (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call, check] of calls(folder)) {
    emptied(folder);
    make();
    const before = fs.readFileSync(target);
    const another = path.join(folder, 'another');
    fs.writeFileSync(another, 'not this one');
    // The name of the file beside is not to be guessed. Here it is known, and taken: by a link where the system has them.
    const taken = `${target}.${'ab'.repeat(6)}.tmp`;
    if (posix) fs.symlinkSync(another, taken);
    else fs.writeFileSync(taken, 'not this one');
    const randomBytes = crypto.randomBytes;
    t.mock.method(crypto, 'randomBytes', (size, ...more) => (size === 6 ? Buffer.alloc(6, 0xab) : randomBytes(size, ...more)));
    let thrown = null;
    try {
      call();
    } catch (error) {
      thrown = error;
    } finally {
      t.mock.restoreAll();
    }
    assert.equal(fs.readFileSync(another, 'utf8'), 'not this one', what);
    assert.equal(fs.readFileSync(taken, 'utf8'), 'not this one', what);
    // A write over a file is then made in the file's own place, as where no file can be made beside it; the calls
    // that make a new version from the file are refused, and the file is as it was.
    if (thrown === null) check();
    else {
      assert.equal(thrown.code, 'EEXIST', `${what}: ${thrown.stack}`);
      assert.deepEqual(fs.readFileSync(target), before, what);
    }
    assert.equal(thrown === null, ['write over the file', 'exportFile over a file'].includes(what), what);
  }
});

/** Whether files in a folder can be given extended access lists with the system's setfacl. */
function takesLists(folder) {
  if (!linux) return false;
  const probe = path.join(folder, 'probe');
  fs.writeFileSync(probe, '');
  try {
    execFileSync('setfacl', ['-m', 'u:1234:r', probe], { stdio: 'ignore' });
    return execFileSync('getfacl', ['-c', '-n', probe], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).includes('user:1234:r--');
  } catch {
    return false;
  } finally {
    fs.rmSync(probe, { force: true });
  }
}

test('Linux: the extended lists compared are those of the two open files, not of what is under their names', { skip: !linux }, (t) => {
  const folder = folderOf(t);
  if (!takesLists(folder)) return t.skip('no setfacl, or a folder that keeps no extended lists');
  for (const [what, target, make, call] of calls(folder)) {
    emptied(folder);
    make();
    execFileSync('setfacl', ['-m', 'u:1234:rw-,g::---', target]);
    const another = path.join(folder, 'another');
    fs.writeFileSync(another, 'not this one', { mode: 0o600 });
    // A file with no list of its own is put in its place: by their names, the two lists would be the same.
    once(t, 'written', folder, () => fs.renameSync(another, target));
    const error = refused(t, call, what);
    assert.match(error.message, /is not the file its new version was made from/, what);
    assert.equal(fs.readFileSync(target, 'utf8'), 'not this one', what);
  }
  // And where another file is in its place as soon as it was opened to read: the list is that of the file opened.
  for (const [what, target, make, call, , opens] of readers(folder)) {
    emptied(folder);
    make();
    execFileSync('setfacl', ['-m', 'u:1234:rw-,g::---', target]);
    const another = path.join(folder, 'another');
    fs.writeFileSync(another, 'not this one', { mode: 0o600 });
    const done = once(t, 'read', folder, () => fs.renameSync(another, target), target, opens);
    const error = refused(t, call, what);
    assert.ok(done(), `${what}: another file was put in its place`);
    assert.match(error.message, /is not the file its new version was made from/, what);
    assert.equal(fs.readFileSync(target, 'utf8'), 'not this one', what);
  }
});

test('Linux: written into the file, the file is not opened by its name: it is opened again through the open file', { skip: !linux }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call, check] of calls(folder)) {
    emptied(folder);
    make();
    const was = fs.lstatSync(target).ino;
    asAnothersFile(t, target);
    let whole = false; // the new version is on storage in the file beside: what follows puts it into the file
    once(t, 'written', folder, () => {
      whole = true;
    });
    const openSync = fs.openSync;
    const byName = [];
    t.mock.method(fs, 'openSync', (file, flags, ...more) => {
      if (whole && file === target && flags !== 'r' && flags !== fs.constants.O_RDONLY) byName.push(flags);
      return openSync(file, flags, ...more);
    });
    try {
      call();
    } finally {
      t.mock.restoreAll();
    }
    assert.ok(whole, what);
    assert.deepEqual(byName, [], `${what}: the file was opened by its name to be written`);
    assert.equal(fs.lstatSync(target).ino, was, `${what}: it is the file that was there`);
    check();
    assert.deepEqual(others(folder, 'people.jzm', 'people.csv'), [], what);
  }
});

test('Linux: a process that gave up root after it started keeps a file\'s extended list too', { skip: !linux || !root }, (t) => {
  // Such a process may not be looked into by others, also not by a program it starts: the two open files are handed
  // to the system's tool itself.
  const folder = folderOf(t);
  if (!takesLists(folder)) return t.skip('no setfacl, or a folder that keeps no extended lists');
  const file = path.join(folder, 'people.jzm');
  write(file, WAS);
  execFileSync('setfacl', ['-m', 'u:1234:rw-,g::---', file]);
  fs.chownSync(folder, 4321, 4321);
  fs.chownSync(file, 4321, 4321);
  const list = () => execFileSync('getfacl', ['-c', '-n', file], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
  const before = list();
  const was = fs.lstatSync(file).ino;
  const script = `
    process.setgid(4321);
    process.setuid(4321);
    const { update } = await import(${JSON.stringify(new URL('../src/index.js', import.meta.url).href)});
    console.log('ready');
    update(${JSON.stringify(file)}, { insert: [{ id: 3, name: 'Cy' }] });
  `;
  const child = spawnSync(process.execPath, ['--input-type=module', '-e', script], { encoding: 'utf8' });
  if (!child.stdout.includes('ready')) return t.skip('another user cannot read the library here');
  assert.equal(child.status, 0, child.stderr);
  assert.equal(read(file).length, 3);
  assert.equal(list(), before);
  assert.match(before, /^user:1234:rw-$/m);
  assert.equal(fs.lstatSync(file).ino, was, 'the list is kept by writing into the file');
  assert.deepEqual(others(folder, 'people.jzm'), []);
});

test('a call that fails while its new version is written leaves the file as it was, and nothing of its own beside it', (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call] of calls(folder)) {
    emptied(folder);
    make();
    const before = fs.readFileSync(target);
    const fsyncSync = fs.fsyncSync;
    let failed = false;
    t.mock.method(fs, 'fsyncSync', (fd) => {
      if (!failed && fs.readdirSync(folder).some((one) => BESIDE.test(one))) {
        failed = true;
        throw Object.assign(new Error('EIO: i/o error, fsync'), { code: 'EIO' });
      }
      fsyncSync(fd);
    });
    try {
      assert.throws(call, { code: 'EIO' }, what);
    } finally {
      t.mock.restoreAll();
    }
    assert.deepEqual(fs.readFileSync(target), before, what);
    assert.deepEqual(others(folder, 'people.jzm', 'people.csv'), [], `${what}: its file beside is removed`);
  }
});

// Windows: a file with an access list of its own is written into (Node has no call that gives a new file a list).
const icacls = path.join(process.env.SystemRoot ?? '', 'System32', 'icacls.exe');
/** Gives a file a list of its own: one entry, the user who runs this, and nothing from its folder. */
const alone = (file) => execFileSync(icacls, [file, '/inheritance:r', '/grant:r', `${process.env.USERNAME}:F`,
  '/remove:g', '*S-1-5-18', '*S-1-5-32-544', '*S-1-5-32-545', '*S-1-5-11', '*S-1-1-0'], { stdio: 'ignore' });

test('Windows: while it is written, the file beside is opened, moved or removed by no other program', { skip: posix }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call, check] of calls(folder)) {
    emptied(folder);
    make();
    alone(target);
    const was = fs.statSync(target, { bigint: true }).ino;
    // A new file has the list its folder gives, which lets in people that this file's own list does not: it holds
    // the whole new version, so it is made with nothing shared, and stays so until it is closed with nothing in it.
    const tried = [];
    for (const when of ['made', 'written']) {
      once(t, when, folder, (beside) => {
        for (const act of [() => fs.openSync(beside, 'r'), () => fs.readFileSync(beside), () => fs.renameSync(beside, path.join(folder, 'moved')), () => fs.rmSync(beside)]) {
          // Refused by the system: it is in use (to remove it, some systems say that it is not permitted).
          assert.throws(act, (error) => ['EBUSY', 'EPERM'].includes(error.code), `${what}, when the file beside is ${when}: ${act}`);
        }
        tried.push(when);
      });
    }
    const sizes = [];
    const closeSync = fs.closeSync;
    t.mock.method(fs, 'closeSync', (fd) => {
      const known = fs.fstatSync(fd, { bigint: true });
      const name = fs.readdirSync(folder).find((one) => BESIDE.test(one));
      if (name !== undefined && fs.lstatSync(path.join(folder, name), { bigint: true }).ino === known.ino) sizes.push(Number(known.size));
      closeSync(fd);
    });
    try {
      call();
    } finally {
      t.mock.restoreAll();
    }
    assert.deepEqual(tried, ['made', 'written'], what);
    assert.deepEqual(sizes, [0], `${what}: closed with nothing of the new version in it`);
    assert.equal(fs.statSync(target, { bigint: true }).ino, was, `${what}: it is the file that was there`);
    check();
    assert.deepEqual(others(folder, 'people.jzm', 'people.csv'), [], what);
  }
});

test('Windows: written into the file, it is the file the new version was made from, or nothing is written', { skip: posix }, (t) => {
  const folder = folderOf(t);
  for (const [what, target, make, call] of calls(folder)) {
    emptied(folder);
    make();
    alone(target);
    const another = path.join(folder, 'another');
    fs.writeFileSync(another, 'not this one');
    const done = once(t, 'written', folder, () => {
      try {
        fs.renameSync(another, target);
      } catch {
        // The file is open (a key rotation reads it to the end): Windows replaces no open file, but lets it be moved.
        fs.renameSync(target, path.join(folder, 'aside'));
        fs.renameSync(another, target);
      }
    });
    const error = refused(t, call, what);
    assert.ok(done(), what);
    assert.match(error.message, /is not the file its new version was made from/, what);
    assert.equal(fs.readFileSync(target, 'utf8'), 'not this one', what);
  }
});
