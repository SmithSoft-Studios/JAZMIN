// A new file written to a path where a file is (TASKS H-101). The new one is written beside the file that is there and
// takes its place when it is whole (spec 11): a write that is refused at a row, or whose rows end in an error, leaves
// the file that was there as it was. Before, the path was opened first, which empties it, and what was written was
// removed when the write failed: one bad row lost the last good file.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import {
  JazminValidationError, JazminWriter, append, fromCSV, fromJSON, fromXML, importCSVFile, importJSONFile, importXMLFile, open, write, writeAsync,
} from '../src/index.js';

const COLUMNS = [{ name: 'id', type: 'int' }, { name: 'name', type: 'string' }];
const WAS = [{ id: 1, name: 'Ann' }, { id: 2, name: 'Bob' }];
const posix = process.platform !== 'win32';
const root = process.getuid?.() === 0; // the system lets root write where others may not

/** The rows of the file at a path. */
function read(file) {
  const reader = open(file);
  try {
    return [...reader.rows()];
  } finally {
    reader.close();
  }
}

function folderOf(t) {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-write-over-'));
  t.after(() => fs.rmSync(folder, { recursive: true, force: true }));
  return folder;
}

/** A folder with a file of two rows in it: [the folder, the file's path, its bytes]. */
function withFile(t) {
  const folder = folderOf(t);
  const file = path.join(folder, 'people.jzm');
  write(file, WAS, { columns: COLUMNS });
  return [folder, file, fs.readFileSync(file)];
}

function* rowsThatEndInAnError() {
  yield { id: 7, name: 'Gus' };
  throw new Error('the source of the rows failed');
}

async function* asyncRowsThatEndInAnError() {
  yield { id: 7, name: 'Gus' };
  throw new Error('the source of the rows failed');
}

/** Many rows, so that chunks are written to the file before the bad one is met. */
function* manyRowsThenABadOne() {
  for (let id = 0; id < 20000; id++) yield { id, name: `name ${id}` };
  yield { id: 'twenty thousand', name: 'bad' };
}

const invalid = (error) => error instanceof JazminValidationError;
const sourceFailed = /the source of the rows failed/;

// Each write fails after the writer has its file: [what, the write, the error].
const FAILS = [
  ['write: text in an int column', (file) => write(file, [{ id: 3, name: 'Cy' }, { id: 'four', name: 'Di' }], { columns: COLUMNS }), invalid],
  ['write: a bad row after many chunks', (file) => write(file, manyRowsThenABadOne(), { columns: COLUMNS, chunkRows: 1000 }), invalid],
  ['write: rows that end in an error', (file) => write(file, rowsThatEndInAnError(), { columns: COLUMNS }), sourceFailed],
  ['write with tables: a bad row in the second table', (file) => write(file, { a: [{ id: 1, name: 'x' }], b: [{ id: 'two', name: 'y' }] }, {
    tables: [{ name: 'a', columns: COLUMNS }, { name: 'b', columns: COLUMNS }],
  }), invalid],
  ['writeAsync: rows that end in an error', (file) => writeAsync(file, asyncRowsThatEndInAnError(), { columns: COLUMNS }), sourceFailed],
  ['writeAsync: text in an int column', (file) => writeAsync(file, [{ id: 'one', name: 'x' }], { columns: COLUMNS }), invalid],
  ['fromCSV: a value that is not of its column', (file) => fromCSV('id,name\r\n5,Eve\r\nsix,Fay\r\n', file, { columns: COLUMNS }), invalid],
  ['fromJSON: a value that is not of its column', (file) => fromJSON('[{"id":5,"name":"Eve"},{"id":"six","name":"Fay"}]', file, { columns: COLUMNS }), invalid],
  ['fromXML: a value that is not of its column', (file) => fromXML('<rows><row><id>5</id></row><row><id>six</id></row></rows>', file, { columns: COLUMNS }), invalid],
  ['a writer that is given up', (file) => {
    const writer = new JazminWriter(file, { columns: COLUMNS });
    writer.writeRows([{ id: 9, name: 'Ivy' }]);
    writer.abort();
    throw new JazminValidationError('given up');
  }, invalid],
  ['a writer whose stored file is given twice', (file) => new JazminWriter(file, {
    columns: COLUMNS, files: [{ path: 'a.txt', data: Buffer.from('a') }, { path: 'a.txt', data: Buffer.from('b') }],
  }), invalid],
];

for (const [what, failing, error] of FAILS) {
  test(`a file that was there stays as it was: ${what}`, async (t) => {
    const [folder, file, was] = withFile(t);
    await assert.rejects(async () => failing(file), error);
    assert.deepEqual(fs.readFileSync(file), was, 'the file that was there, byte for byte');
    assert.deepEqual(fs.readdirSync(folder), ['people.jzm'], 'and nothing is left beside it');
    assert.deepEqual(read(file), WAS);
  });
}

test('a file that was there stays as it was: an import of a file that is refused at a row', (t) => {
  const [folder, file, was] = withFile(t);
  const csv = path.join(folder, 'in.csv');
  const json = path.join(folder, 'in.json');
  const xml = path.join(folder, 'in.xml');
  fs.writeFileSync(csv, 'id,name\r\n5,Eve\r\nsix,Fay\r\n');
  fs.writeFileSync(json, '[{"id":5,"name":"Eve"},{"id":"six","name":"Fay"}]');
  fs.writeFileSync(xml, '<rows><row><id>5</id></row><row><id>six</id></row></rows>');
  assert.throws(() => importCSVFile(csv, file, { columns: COLUMNS }), invalid);
  assert.throws(() => importJSONFile(json, file, { columns: COLUMNS }), invalid);
  assert.throws(() => importXMLFile(xml, file, { columns: COLUMNS }), invalid);
  assert.deepEqual(fs.readFileSync(file), was);
  assert.deepEqual(fs.readdirSync(folder).sort(), ['in.csv', 'in.json', 'in.xml', 'people.jzm']);
});

test('a write that is whole takes the place of the file that was there, and leaves nothing beside it', async (t) => {
  const [folder, file, was] = withFile(t);
  write(file, [{ id: 3, name: 'Cy' }], { columns: COLUMNS });
  assert.deepEqual(read(file), [{ id: 3, name: 'Cy' }]);
  assert.ok(fs.statSync(file).size < was.length, 'nothing of the longer file that was there is left');
  await writeAsync(file, [{ id: 4, name: 'Di' }], { columns: COLUMNS });
  assert.deepEqual(read(file), [{ id: 4, name: 'Di' }]);
  fromCSV('id,name\r\n5,Eve\r\n', file, { columns: COLUMNS });
  assert.deepEqual(read(file), [{ id: 5, name: 'Eve' }]);
  const writer = new JazminWriter(file, { columns: COLUMNS });
  writer.writeRows([{ id: 6, name: 'Fay' }]);
  assert.deepEqual(read(file), [{ id: 5, name: 'Eve' }], 'until the writer is finished, the file that was there is read');
  writer.finish();
  assert.deepEqual(read(file), [{ id: 6, name: 'Fay' }]);
  append(file, { insert: [{ id: 7, name: 'Gus' }] });
  assert.deepEqual(read(file), [{ id: 6, name: 'Fay' }, { id: 7, name: 'Gus' }], 'and it is appended to as any file is');
  assert.deepEqual(fs.readdirSync(folder), ['people.jzm']);
});

test('a writer that is finished and then given up leaves its file, as the other libraries do', (t) => {
  // Before, abort() after finish() removed the finished file.
  const [folder, file] = withFile(t);
  for (const at of [file, path.join(folder, 'new.jzm')]) {
    const writer = new JazminWriter(at, { columns: COLUMNS });
    writer.writeRows([{ id: 6, name: 'Fay' }]);
    writer.finish();
    writer.abort();
    assert.deepEqual(read(at), [{ id: 6, name: 'Fay' }]);
  }
  assert.deepEqual(fs.readdirSync(folder).sort(), ['new.jzm', 'people.jzm']);
});

test('a file can be written again from its own rows, and a reader that had it open keeps the rows it opened', (t) => {
  const [folder, file] = withFile(t);
  const reader = open(file);
  t.after(() => reader.close());
  write(file, (function* twice() {
    for (const row of reader.rows()) yield { id: row.id * 10, name: row.name.toUpperCase() };
  })(), { columns: COLUMNS });
  assert.deepEqual(read(file), [{ id: 10, name: 'ANN' }, { id: 20, name: 'BOB' }]);
  assert.deepEqual([...reader.rows()], WAS, 'the reader reads the file it opened');
  reader.close();
  assert.deepEqual(fs.readdirSync(folder), ['people.jzm']);
});

test('where no file was, a write that fails leaves none, and one that is whole leaves only its file', (t) => {
  const folder = folderOf(t);
  const file = path.join(folder, 'new.jzm');
  assert.throws(() => write(file, [{ id: 'one', name: 'x' }], { columns: COLUMNS }), invalid);
  assert.throws(() => write(file, rowsThatEndInAnError(), { columns: COLUMNS }), sourceFailed);
  assert.deepEqual(fs.readdirSync(folder), []);
  write(file, WAS, { columns: COLUMNS });
  assert.deepEqual(fs.readdirSync(folder), ['new.jzm']);
  assert.deepEqual(read(file), WAS);
  // A file that holds nothing is written in its place, and goes when the write fails, as before.
  fs.writeFileSync(file, '');
  assert.throws(() => write(file, [{ id: 'one', name: 'x' }], { columns: COLUMNS }), invalid);
  assert.deepEqual(fs.readdirSync(folder), []);
  fs.writeFileSync(file, '');
  write(file, WAS, { columns: COLUMNS });
  assert.deepEqual(read(file), WAS);
  assert.deepEqual(fs.readdirSync(folder), ['new.jzm']);
});

test('a folder at the path is the system\'s error, and the folder stays', (t) => {
  const folder = folderOf(t);
  const at = path.join(folder, 'people.jzm');
  fs.mkdirSync(at);
  fs.writeFileSync(path.join(at, 'kept.txt'), 'kept');
  assert.throws(() => write(at, WAS, { columns: COLUMNS }), (error) => error.code === 'EISDIR' || error.code === 'EPERM' || error.code === 'EACCES');
  assert.deepEqual(fs.readdirSync(at), ['kept.txt']);
  assert.deepEqual(fs.readdirSync(folder), ['people.jzm']);
});

test('what is at the path and is no file (a pipe) is written to as it is, and is not removed', { skip: !posix }, (t) => {
  // Before, a write that failed removed what was at its path, whatever it was: a pipe, or (as root) a device.
  const folder = folderOf(t);
  const pipe = path.join(folder, 'pipe.jzm');
  execFileSync('mkfifo', [pipe]);
  const reading = fs.openSync(pipe, fs.constants.O_RDONLY | fs.constants.O_NONBLOCK); // so that opening it to write does not wait
  t.after(() => fs.closeSync(reading));
  assert.throws(() => write(pipe, [{ id: 'one', name: 'x' }], { columns: COLUMNS }), invalid);
  assert.ok(fs.statSync(pipe).isFIFO(), 'the pipe is there still');
  assert.deepEqual(fs.readdirSync(folder), ['pipe.jzm']);
});

test('the new file has the permissions of the file that was there, and is never open to more while it is written', { skip: !posix }, (t) => {
  const [folder, file] = withFile(t);
  fs.chmodSync(file, 0o600);
  const seen = [];
  write(file, (function* looking() {
    for (let id = 0; id < 5000; id++) yield { id, name: `name ${id}` };
    for (const name of fs.readdirSync(folder)) if (name !== 'people.jzm') seen.push(fs.statSync(path.join(folder, name)).mode & 0o777);
  })(), { columns: COLUMNS, chunkRows: 1000 });
  assert.deepEqual(seen, [0o600], 'one file beside it while it is written, for its owner alone');
  assert.equal(fs.statSync(file).mode & 0o777, 0o600);
  assert.equal(read(file).length, 5000);
  // A file that others may read is written so again.
  fs.chmodSync(file, 0o644);
  write(file, WAS, { columns: COLUMNS });
  assert.equal(fs.statSync(file).mode & 0o777, 0o644);
});

test('through a symbolic link, the file the link names is replaced, and the link stays', (t) => {
  const [folder, file, was] = withFile(t);
  const inner = path.join(folder, 'inner');
  fs.mkdirSync(inner);
  const link = path.join(inner, 'link.jzm');
  try {
    fs.symlinkSync(file, link);
  } catch (error) {
    if (error.code === 'EPERM') return t.skip('this account may not make a symbolic link');
    throw error;
  }
  assert.throws(() => write(link, [{ id: 'one', name: 'x' }], { columns: COLUMNS }), invalid);
  assert.deepEqual(fs.readFileSync(file), was);
  write(link, [{ id: 3, name: 'Cy' }], { columns: COLUMNS });
  assert.ok(fs.lstatSync(link).isSymbolicLink(), 'the link is a link still');
  assert.deepEqual(read(file), [{ id: 3, name: 'Cy' }], 'and the file it names is the new one');
  assert.deepEqual(fs.readdirSync(inner), ['link.jzm']);
  assert.deepEqual(fs.readdirSync(folder).sort(), ['inner', 'people.jzm']);
  return undefined;
});

test('a file that may not be written to is not written over: the system refuses it, as before', { skip: root }, (t) => {
  const [folder, file, was] = withFile(t);
  fs.chmodSync(file, 0o444);
  try {
    assert.throws(() => write(file, [{ id: 3, name: 'Cy' }], { columns: COLUMNS }), (error) => error.code === 'EACCES' || error.code === 'EPERM');
    assert.deepEqual(fs.readFileSync(file), was);
    assert.deepEqual(fs.readdirSync(folder), ['people.jzm']);
  } finally {
    fs.chmodSync(file, 0o644); // so that the folder can be cleared
  }
});

test('in a folder that takes no new file, the file is written in its place, as before', { skip: !posix || root }, (t) => {
  const [folder, file] = withFile(t);
  fs.chmodSync(folder, 0o555);
  try {
    write(file, [{ id: 3, name: 'Cy' }], { columns: COLUMNS });
    assert.deepEqual(read(file), [{ id: 3, name: 'Cy' }]);
    assert.deepEqual(fs.readdirSync(folder), ['people.jzm']);
    // A write that fails there cannot remove what it wrote: the error is the write's, and not that of the removal.
    assert.throws(() => write(file, [{ id: 'four', name: 'Dee' }], { columns: COLUMNS }), JazminValidationError);
    assert.deepEqual(fs.readdirSync(folder), ['people.jzm']);
  } finally {
    fs.chmodSync(folder, 0o755); // so that the folder can be cleared
  }
});
