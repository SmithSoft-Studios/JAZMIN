import crypto from 'node:crypto';
import fs from 'node:fs';
import { JazminError } from './errors.js';

/**
 * Atomically replaces `path` with `temp`: readers never see a half-written file. Readers that have the file open keep
 * reading the version they opened.
 */
export function replaceFile(temp, path) {
  try {
    fs.chmodSync(temp, fs.statSync(path).mode & 0o7777); // the new version keeps the file's permissions
    fs.renameSync(temp, path);
  } catch (error) {
    if (process.platform === 'win32' && ['EPERM', 'EACCES', 'EBUSY'].includes(error.code)) replaceOpenFile(temp, path);
    else throw error;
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
        // With the permissions of the file that was there from the start: it is never open to more while it is written.
        this.fd = fs.openSync(beside, 'wx', there.mode & 0o777);
        this.#beside = beside;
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
      if (this.#beside !== null) fs.rmSync(this.#beside, { force: true });
      else if (this.#mine) fs.rmSync(this.#path, { force: true });
    } catch {
      // Left where it is.
    }
    this.#beside = null;
  }
}
