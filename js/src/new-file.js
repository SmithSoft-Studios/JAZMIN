import childProcess from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import nodePath from 'node:path';
import { JazminError } from './errors.js';

/**
 * Puts the new version `temp` in the place of `path`, in one step: readers never see a half-written file, and readers
 * that have the file open keep reading the version they opened.
 *
 * The file keeps what protects it (spec 11): its permissions, its owner and its group, and on Windows its access
 * list. A new file is its maker's, with its maker's group and, on Windows, the list its folder gives: put in the
 * place as it is, it could shut out the file's owner, or let in people the file did not. So it is given the owner and
 * group of the file that is there first. Where it cannot be given them (this user may not, or the system has no call
 * for it), the new version's bytes are written into the file that is there, which keeps all that is its own.
 */
export function replaceFile(temp, path) {
  if (process.platform === 'win32') {
    // Node has no call that gives a file an access list, or that replaces a file and keeps its list. A new file has
    // the list its folder gives, which is the list of nearly every file: then a rename keeps it. The lists are read
    // at each replace, when the file beside is made (protectBeside), and here where that did not settle it. No file
    // is remembered from one replace to the next: the time of a file's last change moves in steps (1 ms here, to
    // some 16 ms), so a list that is changed straight after a replace would not be told from the one read.
    const learnt = BESIDE.get(temp);
    BESIDE.delete(temp);
    if (learnt?.own) return writeInto(temp, path);
    if (!(learnt !== undefined && asItWas(path, learnt)) && !sameAccessList(path, temp)) return writeInto(temp, path);
    try {
      fs.renameSync(temp, path);
    } catch (error) {
      if (['EPERM', 'EACCES', 'EBUSY'].includes(error.code)) replaceOpenFile(temp, path);
      else throw error;
    }
    return;
  }
  const was = fs.statSync(path);
  const made = fs.statSync(temp);
  if (made.uid !== was.uid || made.gid !== was.gid) {
    try {
      fs.chownSync(temp, was.uid, was.gid);
    } catch (error) {
      if (error.code !== 'EPERM') throw error;
      return writeInto(temp, path); // not this user's to give: only root gives a file away, and a group one is in
    }
  }
  fs.chmodSync(temp, was.mode & 0o7777); // after the owner: giving a file away clears some of its permissions
  // Linux: a file may have an extended access list besides (setfacl), and a folder may give one to its new files.
  // Node has no call that reads or gives one, so where the two differ the list is kept by writing into the file.
  if (process.platform === 'linux' && extendedLists(path, temp) === 'differ') return writeInto(temp, path);
  fs.renameSync(temp, path);
}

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
export function protectBeside(temp, path) {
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
      childProcess.execFileSync(icacls, [temp, '/inheritance:r', '/grant:r', '*S-1-3-4:F'], { stdio: 'ignore', windowsHide: true });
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

/** What a system tool prints for these arguments, or undefined where it is not installed or cannot be run. */
function toolOutput(name, args) {
  const tool = TOOL_FOLDERS.map((folder) => `${folder}/${name}`).find((file) => fs.existsSync(file));
  if (tool === undefined) return undefined;
  try {
    return childProcess.execFileSync(tool, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], env: { LC_ALL: 'C' } });
  } catch {
    return undefined;
  }
}

/**
 * Linux: whether the file that is there and the new file beside it, which has its owner, group and permissions by
 * now, have the same extended access list: 'same', 'differ', or 'unknown' where the system has no tool that tells.
 * getfacl gives both lists, and they are compared. Without it, ls tells only that a file has an extended list (a
 * "+" after its permissions): then the two are the same where neither has one, and are taken to differ otherwise.
 */
function extendedLists(path, temp) {
  const lists = toolOutput('getfacl', ['-c', '-n', '-E', '--', path, temp])?.split(/\n{2,}/).filter((list) => list !== '');
  if (lists?.length === 2) return lists[0] === lists[1] ? 'same' : 'differ';
  // -b: a line end in a name is written as an escape, so each file has one line.
  const lines = toolOutput('ls', ['-ldb', '--', path, temp])?.split('\n').filter((line) => line !== '');
  if (lines?.length !== 2 || !lines.every((line) => /^[-a-zA-Z]{10}/.test(line))) return 'unknown';
  return lines.some((line) => line[10] === '+') ? 'differ' : 'same';
}

/**
 * Windows: whether the file that is there and the new file beside it have the same access list, so that a rename
 * keeps it. Asked of the system's own tool in one run (icacls writes both lists to a file, as text). False where it
 * cannot be told (no tool, no run, a name it does not give): the caller then keeps the list by writing into the file.
 */
function sameAccessList(path, temp) {
  const saved = `${temp}.acl`;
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
 * The new version's bytes written into the file that is there, which stays the file it was: its owner, its group and
 * its access list are kept. This is not one step. While it is written the file is part old and part new, so a reader
 * that has it open is given an error, and a process that is stopped leaves a file that is not whole: the whole new
 * version is then still beside it. It is done only where a new file cannot be given what protects the old one.
 */
function writeInto(temp, path) {
  let to;
  try {
    to = fs.openSync(path, 'r+');
  } catch (error) {
    if (process.platform === 'win32' && ['EPERM', 'EACCES', 'EBUSY'].includes(error.code)) {
      throw new JazminError(`Cannot replace ${path}: another program has it open and doesn't allow it to be written. `
        + 'Close that program and retry, or use append(), which works while the file is open.');
    }
    throw error;
  }
  let from = null;
  let begun = false; // a byte of the file that is there may have been changed
  let failure = null;
  try {
    from = fs.openSync(temp, 'r');
    const size = fs.fstatSync(from).size;
    const block = Buffer.allocUnsafe(Math.max(1, Math.min(size, 1 << 20)));
    for (let at = 0; at < size;) {
      const read = fs.readSync(from, block, 0, block.length, at);
      if (read === 0) throw new JazminError(`${temp} is shorter than it was`);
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
    if (from !== null) fs.closeSync(from);
    fs.closeSync(to);
  }
  if (failure === null) {
    fs.rmSync(temp, { force: true });
    return;
  }
  if (!begun) throw failure; // the file that is there was not touched: the caller removes the new one
  // The file is part written. The whole new version is kept, under a name that its caller does not remove.
  const kept = `${path}.${crypto.randomBytes(6).toString('hex')}.new`;
  fs.renameSync(temp, kept);
  const failed = new JazminError(`${path} could not be written whole (${failure.message}). Its new version is whole in ${kept}: `
    + 'put that file in its place.');
  failed.cause = failure;
  throw failed;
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
  #beside = null; // the file that is written, while it is not in its place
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
      fs.closeSync(fs.openSync(this.#path, fs.constants.O_WRONLY));
      const beside = `${this.#path}.${crypto.randomBytes(6).toString('hex')}.tmp`;
      try {
        // For its maker alone while it is written: it is given the owner, group and permissions of the file that was
        // there when it takes the place (replaceFile), and is never open to more than that file was.
        this.fd = fs.openSync(beside, 'wx', 0o600);
        this.#beside = beside;
        protectBeside(beside, this.#path);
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
    if (this.fd !== null) fs.closeSync(this.fd);
    this.fd = null;
  }

  /** Closes the file, which is whole: one written beside the file that was there takes its place. */
  done() {
    this.#close();
    if (this.#beside !== null) replaceFile(this.#beside, this.#path);
    this.#beside = null;
    this.#whole = true;
  }

  /**
   * Closes the file and removes what was written of it. A file that was there, with the new one beside it, stays as it
   * was. After done(), nothing is removed: the file is whole. What cannot be removed (in a folder that lets no file be
   * removed) is left, and nothing is thrown for it: the error that ended the write is the one its caller is given.
   */
  giveUp() {
    this.#close();
    if (this.#whole) return;
    try {
      if (this.#beside !== null) {
        BESIDE.delete(this.#beside);
        fs.rmSync(this.#beside, { force: true });
      } else if (this.#mine) fs.rmSync(this.#path, { force: true });
    } catch {
      // Left where it is.
    }
    this.#beside = null;
  }
}
