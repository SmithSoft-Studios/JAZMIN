import childProcess from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import nodePath from 'node:path';
import { JazminError } from './errors.js';

/**
 * Whether two files, by what the system says of each (with whole numbers), are one file. On Windows the number of
 * the file alone tells: the number of its volume is not the same number from every call of the system.
 */
const sameFile = (a, b) => a.ino === b.ino && (process.platform === 'win32' || a.dev === b.dev);

/**
 * How the file beside is made: a file that must not exist yet, to read and to write. On Windows with nothing shared
 * (libuv's UV_FS_O_EXLOCK, which Node passes on and does not name): a new file has the list its folder gives, and so
 * no other program opens, moves or removes it for as long as it is open here, whatever that list lets in.
 */
const MAKE = process.platform === 'win32'
  ? fs.constants.O_CREAT | fs.constants.O_EXCL | fs.constants.O_RDWR | 0x10000000
  : 'wx+';

/** What is under a name now (itself, and not what a link under it leads to), or null where nothing is. */
function underName(file) {
  try {
    return fs.lstatSync(file, { bigint: true });
  } catch {
    return null;
  }
}

/**
 * The file beside `path` that its new version is written to, which takes the place of the file in one step: readers
 * never see a half-written file, and readers that have the file open keep reading the version they opened.
 *
 * The file keeps what protects it (spec 11): its permissions, its owner and its group, and on Windows its access
 * list. A new file is its maker's, with its maker's group and, on Windows, the list its folder gives: put in the
 * place as it is, it could shut out the file's owner, or let in people the file did not. So it is given the owner and
 * group of the file first. Where it cannot be given them (this user may not, or the system has no call for it), the
 * new version's bytes are written into the file that is there, which keeps all that is its own.
 *
 * All of this is given to the open file, and read from an open file, never by a name. A name in a folder leads to
 * whatever is put under it, and the folder may be one that others can write in. So the file beside is made once, for
 * its maker alone, and is this one open file until it is in its place; and what it is given is that of the file its
 * new version was made from (the open file that was read) or, for a write over a file, of the file that was at the
 * path when the file beside was made.
 */
export class Beside {
  /** The open file, to read and to write. */
  fd;
  /** Its name. */
  temp;
  #path;
  #was; // what the system said of the file whose place it takes
  #self; // and of this file when it was made: which file it is
  #old; // Linux: the file whose place it takes, held open to the end (its extended access list is read through it)

  /**
   * Makes the file beside `path`. The file whose place it takes is given as an open file: `read`, which the caller
   * reads the old version from and closes itself, or `old`, which is closed here.
   */
  static make(path, { read, old = null }) {
    let fd = null;
    let temp;
    try {
      const was = fs.fstatSync(read ?? old, { bigint: true });
      if (process.platform !== 'linux') {
        if (old !== null) fs.closeSync(old); // Windows replaces no file that is open
        old = null;
      } else if (old === null) {
        try {
          old = fs.openSync(`/proc/self/fd/${read}`, 'r'); // the same file again, whatever is under its name by now
        } catch {
          // A system without /proc: the extended lists are not told there (as where it has no tool for them).
        }
      }
      temp = `${path}.${crypto.randomBytes(6).toString('hex')}.tmp`;
      fd = fs.openSync(temp, MAKE, 0o600);
      const beside = new Beside(path, temp, fd, was, fs.fstatSync(fd, { bigint: true }), old);
      protectBeside(temp, path);
      return beside;
    } catch (error) {
      if (fd !== null) {
        fs.closeSync(fd);
        fs.rmSync(temp, { force: true });
      }
      if (old !== null) fs.closeSync(old);
      throw error;
    }
  }

  constructor(path, temp, fd, was, self, old) {
    this.#path = path;
    this.temp = temp;
    this.fd = fd;
    this.#was = was;
    this.#self = self;
    this.#old = old;
  }

  #close() {
    if (this.fd !== null) fs.closeSync(this.fd);
    this.fd = null;
    if (this.#old !== null) fs.closeSync(this.#old);
    this.#old = null;
  }

  /** Whether the file under this file's name is still this file. */
  #named() {
    const now = underName(this.temp);
    return now !== null && sameFile(now, this.#self);
  }

  /**
   * Puts the file, which is whole and on storage, in the place of the file at the path, and closes it. Where that
   * fails the file at the path is as it was (but see #writeInto), and giveUp() removes this one.
   */
  replace() {
    try {
      const made = fs.fstatSync(this.fd, { bigint: true });
      if (this.#given(made)) {
        // Windows: the read-only flag, which the system keeps with the file and not in its list.
        if (process.platform === 'win32' && !(this.#was.mode & 0o200n)) fs.fchmodSync(this.fd, 0o444);
        this.#rename();
      } else {
        // Its maker's alone again: the permissions it was given may open it, through a list its folder gave it, to
        // people the file does not let in, and it holds the whole new version while that is written into the file.
        if (process.platform !== 'win32') fs.fchmodSync(this.fd, 0o600);
        this.#writeInto(Number(made.size));
      }
    } finally {
      this.#close();
    }
  }

  /** Gives the open file what protects the file whose place it takes. False: it cannot be given all of it. */
  #given(made) {
    if (process.platform === 'win32') {
      // Node has no call that gives a file an access list, or that replaces a file and keeps its list. A new file has
      // the list its folder gives, which is the list of nearly every file: then a rename keeps it. The lists are read
      // at each replace, when the file beside is made (protectBeside), and here where that did not settle it. No file
      // is remembered from one replace to the next: the time of a file's last change moves in steps (1 ms here, to
      // some 16 ms), so a list that is changed straight after a replace would not be told from the one read.
      const learnt = BESIDE.get(this.temp);
      BESIDE.delete(this.temp);
      if (learnt?.own) return false;
      return (learnt !== undefined && asItWas(this.#path, learnt)) || sameAccessList(this.#path, this.temp);
    }
    // What the file has now, where it is held open (Linux): a change made while its new version was written is kept.
    const was = this.#old !== null ? fs.fstatSync(this.#old, { bigint: true }) : this.#was;
    if (made.uid !== was.uid || made.gid !== was.gid) {
      try {
        fs.fchownSync(this.fd, Number(was.uid), Number(was.gid));
      } catch (error) {
        // Not this user's to give: only root gives a file away, and a group one is in. Or an owner this system has no
        // number for (a container that maps only some users): the file itself keeps that owner.
        if (error.code !== 'EPERM' && error.code !== 'EINVAL') throw error;
        return false;
      }
    }
    fs.fchmodSync(this.fd, Number(was.mode & 0o7777n)); // after the owner: giving a file away clears some of its permissions
    // Linux: a file may have an extended access list besides (setfacl), and a folder may give one to its new files.
    // Node has no call that reads or gives one, so where the two differ the list is kept by writing into the file.
    return !(process.platform === 'linux' && extendedLists(this.#old, this.fd) === 'differ');
  }

  #rename() {
    // The name is all a rename has to go by: it must still be this file's.
    if (!this.#named()) {
      throw new JazminError(`Cannot replace ${this.#path}: the file its new version was written to, ${this.temp}, was replaced by another meanwhile. `
        + `${this.#path} was not changed.`);
    }
    this.#close();
    try {
      fs.renameSync(this.temp, this.#path);
    } catch (error) {
      if (process.platform === 'win32' && ['EPERM', 'EACCES', 'EBUSY'].includes(error.code)) replaceOpenFile(this.temp, this.#path);
      else throw error;
    }
  }

  /**
   * The new version's bytes written into the file that is there, which stays the file it was: its owner, its group
   * and its access list are kept. This is not one step. While it is written the file is part old and part new, so a
   * reader that has it open is given an error, and a process that is stopped leaves a file that is not whole: the
   * whole new version is then still beside it. It is done only where a new file cannot be given what protects the
   * old one. The bytes are read from the open file beside, and the file written into is the one the new version was
   * made from: where another is at the path by now, nothing is written. On Linux that file is opened again through
   * the open file and not by its name, once its name is seen to lead to it still: nothing else is opened, since for
   * some of what a name can lead to (a device) the opening alone does something.
   */
  #writeInto(size) {
    const path = this.#path;
    const held = process.platform === 'linux' && this.#old !== null;
    let to;
    try {
      // A symbolic link at the path is followed only where it is the writer's own: another's link leads where that
      // user chose, and what is written into is not theirs to choose.
      const name = underName(path);
      if (name?.isSymbolicLink() && name.uid !== this.#self.uid) {
        throw new JazminError(`Cannot replace ${path}: it is a symbolic link made by another user, and the file it leads to is not written into. `
          + 'Give the path of the file itself. It was not changed.');
      }
      if (held && !sameFile(fs.statSync(path, { bigint: true }), this.#was)) throw notTheFile(path);
      to = fs.openSync(held ? `/proc/self/fd/${this.#old}` : path, 'r+');
    } catch (error) {
      if (error instanceof JazminError) throw error;
      if (process.platform === 'win32' && error.code === 'EBUSY') {
        throw new JazminError(`Cannot replace ${path}: another program has it open and doesn't allow it to be written. `
          + 'Close that program and retry, or use append(), which works while the file is open.');
      }
      // A new file cannot take its place with what protects it, and the file itself may not be written: read-only, or
      // not this user's to write.
      const refused = new JazminError(`Cannot replace ${path}: a new file cannot be given its owner, group or access list, and the file itself cannot be written (${error.message}). It was not changed.`);
      refused.cause = error;
      refused.code = error.code;
      throw refused;
    }
    let begun = false; // a byte of the file that is there may have been changed
    let failure = null;
    try {
      if (!sameFile(fs.fstatSync(to, { bigint: true }), this.#was)) throw notTheFile(path);
      const block = Buffer.allocUnsafe(Math.max(1, Math.min(size, 1 << 20)));
      for (let at = 0; at < size;) {
        const read = fs.readSync(this.fd, block, 0, block.length, at);
        if (read === 0) throw new JazminError(`${this.temp} is shorter than it was`);
        begun = true;
        for (let done = 0; done < read;) done += fs.writeSync(to, block, done, read - done, at + done);
        at += read;
      }
      begun = true;
      fs.ftruncateSync(to, size);
      fs.fsyncSync(to);
    } catch (error) {
      failure = error;
    } finally {
      fs.closeSync(to);
    }
    if (failure !== null && !begun) throw failure; // the file that is there was not touched: giveUp() removes the new one
    const mine = this.#named();
    // Once closed it can be opened by its name until it is removed: nothing of the new version is left in it then.
    if (failure === null) fs.ftruncateSync(this.fd, 0);
    this.#close();
    if (failure === null) {
      if (mine) fs.rmSync(this.temp, { force: true });
      return;
    }
    // The file is part written. The whole new version is kept, under a name that its caller does not remove.
    const kept = `${path}.${crypto.randomBytes(6).toString('hex')}.new`;
    if (mine) fs.renameSync(this.temp, kept);
    const failed = new JazminError(mine
      ? `${path} could not be written whole (${failure.message}). Its new version is whole in ${kept}: put that file in its place.`
      : `${path} could not be written whole (${failure.message}), and the file its new version was written to, ${this.temp}, was replaced by another.`);
    failed.cause = failure;
    throw failed;
  }

  /**
   * Closes the file and removes it, where it is still under its name: what another put there is not this file, and
   * is left. After replace() nothing is under the name. What cannot be removed is left, and nothing is thrown for it.
   */
  giveUp() {
    try {
      const mine = this.#named();
      this.#close();
      BESIDE.delete(this.temp);
      if (mine) fs.rmSync(this.temp, { force: true });
    } catch {
      // Left where it is.
    }
  }
}

/** The refusal where the file at a path is no longer the one its new version was made from. */
const notTheFile = (path) => new JazminError(`Cannot replace ${path}: the file there now is not the file its new version was made from. It was not changed.`);

/**
 * Windows: what was learnt of a file beside when it was made, until it takes the place or is given up: that the file
 * has a list of its own (`own`), or the time of the file's last change when the two lists were the same, and whether
 * a later change of the file is sure to move that time (`sure`).
 */
const BESIDE = new Map();
const BESIDE_MOST = 64; // those of writes that failed are forgotten when newer ones come

/**
 * Called when the file beside `path` has just been made, with nothing in it yet. It will hold the whole new version,
 * and a new file has the list its folder gives, which may let in people that the file's own list does not. On Windows
 * the lists are read here, before a byte is written: where they differ, the file beside is closed to all but its
 * owner, and its bytes are written into the file at the end. Elsewhere it was made for its maker alone (mode 600).
 */
function protectBeside(temp, path) {
  if (process.platform !== 'win32') return;
  let learnt;
  try {
    const was = fs.statSync(path, { bigint: true });
    const made = fs.statSync(temp, { bigint: true });
    if (sameAccessList(path, temp)) {
      // A change of the file after this is seen at the end by the time of its last change, if the clock had moved on
      // from that time when the file beside was made: a change in the same step of the clock leaves the time as it is.
      learnt = { ctimeNs: was.ctimeNs, sure: made.birthtimeNs > was.ctimeNs };
    } else {
      learnt = { own: true };
      const icacls = nodePath.join(process.env.SystemRoot ?? process.env.windir ?? 'C:\\Windows', 'System32', 'icacls.exe');
      // Nothing from the folder, and all to its owner (S-1-3-4, "owner rights"), who is the one writing it.
      childProcess.execFileSync(icacls, [nodePath.resolve(temp), '/inheritance:r', '/grant:r', '*S-1-3-4:F'], { stdio: 'ignore', windowsHide: true });
    }
  } catch {
    // What could not be learnt or done here is settled at the end, where the lists are read.
  }
  if (learnt === undefined) return;
  BESIDE.set(temp, learnt);
  if (BESIDE.size > BESIDE_MOST) BESIDE.delete(BESIDE.keys().next().value);
}

/** Whether the file is as it was when its list was read: a change of its list, or another file, has another time. */
function asItWas(path, learnt) {
  return learnt.sure && fs.statSync(path, { bigint: true }).ctimeNs === learnt.ctimeNs;
}

/** The folders of the system's own tools. A tool is never looked for by PATH, which is not the system's to set. */
const TOOL_FOLDERS = ['/usr/bin', '/bin'];

/**
 * What a system tool prints for two open files, or undefined where it is not installed or cannot be run. The files
 * are handed to the tool as its own open files 3 and 4, and are named to it as such: it reads these very files,
 * whatever is under their names by now, and needs no leave to look into this process (which a process that gave up
 * root after it started does not give).
 */
function toolOutput(name, args, files) {
  const tool = TOOL_FOLDERS.map((folder) => `${folder}/${name}`).find((file) => fs.existsSync(file));
  if (tool === undefined) return undefined;
  try {
    return childProcess.execFileSync(tool, [...args, '--', '/proc/self/fd/3', '/proc/self/fd/4'],
      { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore', ...files], env: { LC_ALL: 'C' } });
  } catch {
    return undefined;
  }
}

/**
 * Linux: whether the file whose place is taken and the new file, which has its owner, group and permissions by now,
 * have the same extended access list: 'same', 'differ', or 'unknown' where the system has no tool that tells. Both
 * are open files, and the tool is handed the two, so the lists are theirs whatever is under their names. getfacl
 * gives both lists, and they are compared. Without it, ls tells only that a file has
 * an extended list (a "+" after its permissions): then the two are the same where neither has one, and are taken to
 * differ otherwise.
 */
function extendedLists(old, made) {
  if (old === null) return 'unknown';
  const lists = toolOutput('getfacl', ['-c', '-n', '-E'], [old, made])?.split(/\n{2,}/).filter((list) => list !== '');
  if (lists?.length === 2) return lists[0] === lists[1] ? 'same' : 'differ';
  // -L: the file, and not the entry of /proc that leads to it.
  const lines = toolOutput('ls', ['-ldL'], [old, made])?.split('\n').filter((line) => line !== '');
  if (lines?.length !== 2 || !lines.every((line) => /^[-a-zA-Z]{10}/.test(line))) return 'unknown';
  return lines.some((line) => line[10] === '+') ? 'differ' : 'same';
}

/**
 * Windows: whether the file that is there and the new file beside it have the same access list, so that a rename
 * keeps it. Asked of the system's own tool in one run (icacls writes both lists to a file, as text). False where it
 * cannot be told (no tool, no run, a name it does not give): the caller then keeps the list by writing into the file.
 */
function sameAccessList(path, temp) {
  // The tool takes a path from its drive, with backslashes: one with forward slashes, or from the working folder, it
  // does not find, and the lists would never be the same.
  path = nodePath.resolve(path);
  const saved = `${nodePath.resolve(temp)}.acl`;
  try {
    const icacls = nodePath.join(process.env.SystemRoot ?? process.env.windir ?? 'C:\\Windows', 'System32', 'icacls.exe');
    // The pattern takes the file and the files whose names start with its name: the new one is beside it.
    childProcess.execFileSync(icacls, [`${path}*`, '/save', saved], { stdio: 'ignore', windowsHide: true });
    const lines = fs.readFileSync(saved, 'utf16le').replace(/^\uFEFF/, '').split('\r\n');
    // A name, then its list, in turn. The name is as the folder has it, which may be in other capitals than the path.
    // (In a folder that tells capitals apart, the pattern does too: a name in other capitals is not given.)
    const names = lines.map((line, at) => (at % 2 === 0 ? line.toLowerCase() : null));
    const list = (file) => {
      const at = names.indexOf(nodePath.basename(file).toLowerCase());
      return at >= 0 ? lines[at + 1] : undefined;
    };
    const was = list(path);
    return was !== undefined && was !== '' && was === list(temp);
  } catch {
    return false;
  } finally {
    fs.rmSync(saved, { force: true });
  }
}

/**
 * Windows refuses to replace a file that is open (W-1), but readers open files so that they may be renamed: the open
 * file is moved aside, the new version takes its place, and the old one is deleted (readers keep it until they close
 * it). Node has no single-step way to do this, so for an instant the path is missing; if the new version can't take
 * its place, the old one is put back.
 */
function replaceOpenFile(temp, path) {
  const aside = `${path}.${crypto.randomBytes(6).toString('hex')}.old`;
  try {
    fs.renameSync(path, aside);
  } catch {
    throw new JazminError(`Cannot replace ${path}: another program has it open and doesn't allow it to be renamed. `
      + 'Close that program and retry, or use append(), which works while the file is open.');
  }
  try {
    fs.renameSync(temp, path);
  } catch (error) {
    fs.renameSync(aside, path);
    throw error;
  }
  try {
    fs.unlinkSync(aside);
  } catch {
    // Not deleted now: the new version is in place, and the old one is only a leftover.
  }
}

/** What is at a path (through a symbolic link, what the link names), or null: nothing that can be looked at is. */
function whatIsAt(path) {
  try {
    return fs.statSync(path);
  } catch {
    return null; // the open that follows says why, in the system's words
  }
}

/**
 * A new file at a path (spec 11). Where a file with something in it is at the path already, the new one is written
 * beside it, in the same folder, and takes its place when it is whole: a write that fails leaves the file that was
 * there as it was, and a reader sees that file or the new one, never half of one. Otherwise the path itself is written
 * to, as it was before files were written beside: a file made there, or one that held nothing, is removed if the write
 * fails; what is no file (a device, a pipe) is written to as it is, and is not removed.
 */
export class NewFile {
  /** The open file, to write to. */
  fd;
  #path; // where the file is to be: for a symbolic link, the file the link names
  #beside = null; // the file that is written (a Beside), while it is not in its place
  #mine; // what is written at the path itself is removed when it is given up: a file, and not a device or a pipe
  #whole = false; // done() was called: the file stays

  constructor(path) {
    const there = whatIsAt(path);
    this.#path = path;
    this.#mine = !there || there.isFile();
    if (there?.isFile() && there.size > 0) {
      if (fs.lstatSync(path).isSymbolicLink()) this.#path = fs.realpathSync(path);
      // As before, a file that may not be written to is not written over: the system refuses it here. Opened to write
      // only: on Windows an open to read a file that was written a moment ago takes about 4 ms (measured).
      const old = fs.openSync(this.#path, fs.constants.O_WRONLY);
      try {
        // For its maker alone while it is written: it is given the owner, group and permissions of the file that is
        // there now when it takes the place, and is never open to more than that file was.
        this.#beside = Beside.make(this.#path, { old });
        this.fd = this.#beside.fd;
        return;
      } catch {
        // No file can be made beside it (a folder that takes no new file): it is written in its place, as it was
        // before files were written beside.
      }
    }
    this.fd = fs.openSync(this.#path, 'w');
  }

  /** Whether the file is being written beside a file that was there, whose place it takes at done(). */
  get beside() {
    return this.#beside !== null;
  }

  #close() {
    if (this.fd !== null && this.#beside === null) fs.closeSync(this.fd); // a file beside closes itself
    this.fd = null;
  }

  /** Closes the file, which is whole: one written beside the file that was there takes its place. */
  done() {
    if (this.#beside !== null) this.#beside.replace(); // where it cannot, giveUp() removes it
    this.#close();
    this.#beside = null;
    this.#whole = true;
  }

  /**
   * Closes the file and removes what was written of it. A file that was there, with the new one beside it, stays as it
   * was. After done(), nothing is removed: the file is whole. What cannot be removed (in a folder that lets no file be
   * removed) is left, and nothing is thrown for it: the error that ended the write is the one its caller is given.
   */
  giveUp() {
    const beside = this.#beside;
    this.#close();
    this.#beside = null;
    if (this.#whole) return;
    if (beside !== null) {
      beside.giveUp();
      return;
    }
    try {
      if (this.#mine) fs.rmSync(this.#path, { force: true });
    } catch {
      // Left where it is.
    }
  }
}
