// An export to a file by name (`exportFile`, and so `jazmin convert`). The file is made when the export has text for
// it: an export that is refused before then makes no file, and leaves a file that was at its path as it was (TASKS
// H-97). Before, the file was opened first: a refused export left an empty file, and emptied one that was there.
// Over a file that is there, the export is written beside it and takes its place when it is whole (TASKS H-100).
import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { JazminFormatError, JazminValidationError, exportFile, exportString, open, write } from '../src/index.js';

const fixture = fileURLToPath(new URL('../../spec/fixtures/js-plain.jzm', import.meta.url));
const cli = fileURLToPath(new URL('../bin/jazmin.mjs', import.meta.url));
const KEPT = 'kept,text\r\n1,2\r\n';

function folderOf(t) {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-export-'));
  t.after(() => fs.rmSync(folder, { recursive: true, force: true }));
  return folder;
}

// Each of these is refused before the export has any text: [what, format, options, the words].
const REFUSED = [
  ['a select that names no column', 'csv', { select: ['nope'] }, /Unknown column 'nope'/],
  ['a select with a column twice', 'csv', { select: ['id', 'id'] }, /Column 'id' is in select more than once/],
  ['a filter on no column', 'json', { filter: { nobody: 1 } }, /unknown column 'nobody'/],
  ['a filter on no column, as XML', 'xml', { filter: { nobody: 1 } }, /unknown column 'nobody'/],
  ['masked columns asked for in a way that is none', 'csv', { masked: 'other' }, /masked is 'merge'/],
  ['a shape that names no column', 'json', { shape: { id: 'nobody' } }, /unknown or hidden column 'nobody'/],
  ['a shape with a select', 'xml', { shape: { id: 'id' }, select: ['id'] }, /With a shape/],
  ['a shape for CSV', 'csv', { shape: { id: 'id' } }, /Shapes export JSON or XML/],
  ['a format that is none', 'yaml', {}, /Unknown export format 'yaml'/],
];
const refusedWith = (words) => (error) => error instanceof JazminValidationError && words.test(error.message);

test('an export to a file that is refused makes no file', (t) => {
  const folder = folderOf(t);
  const reader = open(fixture);
  t.after(() => reader.close());
  for (const [what, format, options, words] of REFUSED) {
    const target = path.join(folder, `none.${format}`);
    assert.throws(() => exportFile(reader, format, target, options), refusedWith(words), what);
    assert.equal(fs.existsSync(target), false, `${what}: no file is made`);
  }
});

test('an export to a file that is refused leaves the file that was there as it was', (t) => {
  const folder = folderOf(t);
  const reader = open(fixture);
  t.after(() => reader.close());
  for (const [what, format, options, words] of REFUSED) {
    const target = path.join(folder, `kept.${format}`);
    fs.writeFileSync(target, KEPT);
    assert.throws(() => exportFile(reader, format, target, options), refusedWith(words), what);
    assert.equal(fs.readFileSync(target, 'utf8'), KEPT, `${what}: the file is as it was`);
    // A file that holds nothing too: it is not removed, for nothing was written to it.
    fs.writeFileSync(target, '');
    assert.throws(() => exportFile(reader, format, target, options), refusedWith(words), what);
    assert.equal(fs.readFileSync(target, 'utf8'), '', `${what}: a file that holds nothing is there still`);
  }
});

test('an export to a file holds the text of the export, whatever was there', (t) => {
  const folder = folderOf(t);
  // 20,000 rows: each export is several times the 64 KiB that is written at a time.
  const large = path.join(folder, 'large.jzm');
  write(large, Array.from({ length: 20_000 }, (_, id) => ({ id, name: `name ${id}`, note: id % 7 ? `note, "${id}"` : null })));
  for (const [file, cases] of [[fixture, [{}, { select: ['name', 'id'], filter: { country: 'ZA' }, limit: 20 }]], [large, [{}, { filter: { id: { lt: 3 } } }]]]) {
    const reader = open(file);
    try {
      for (const options of cases) {
        for (const format of ['csv', 'json', 'xml']) {
          const text = exportString(reader, format, options);
          const what = `${path.basename(file)}, ${format}, ${JSON.stringify(options)}`;
          const target = path.join(folder, `whole.${format}`);
          fs.rmSync(target, { force: true });
          exportFile(reader, format, target, options);
          assert.equal(fs.readFileSync(target, 'utf8'), text, `${what}: a new file`);
          // Over a longer file: nothing of it is left.
          fs.writeFileSync(target, 'x'.repeat(Buffer.byteLength(text) + 100_000));
          exportFile(reader, format, target, options);
          assert.equal(fs.readFileSync(target, 'utf8'), text, `${what}: over a longer file`);
        }
      }
      if (file === large) {
        // Written a piece at a time, so that memory stays bounded: not as one text at the end.
        const target = path.join(folder, 'pieces.csv');
        const writes = t.mock.method(fs, 'writeSync');
        exportFile(reader, 'csv', target);
        const sizes = writes.mock.calls.map((call) => call.arguments[1].length);
        writes.mock.restore();
        const all = Buffer.byteLength(exportString(reader, 'csv'));
        assert.ok(sizes.length >= 4 && Math.max(...sizes) < all / 4, `written in pieces: ${sizes.length} of at most ${Math.max(...sizes)}, of ${all}`);
      }
    } finally {
      reader.close();
    }
  }
});

test('an export of no rows makes its file', (t) => {
  const folder = folderOf(t);
  const reader = open(fixture);
  t.after(() => reader.close());
  const none = { filter: { id: -1 }, select: ['id', 'name'] };
  for (const [format, text] of [['csv', 'id,name\r\n'], ['json', '[]'], ['xml', exportString(reader, 'xml', none)]]) {
    const target = path.join(folder, `empty.${format}`);
    exportFile(reader, format, target, none);
    assert.equal(fs.readFileSync(target, 'utf8'), text, format);
    assert.equal(exportString(reader, format, none), text, format);
  }
});

test('jazmin convert: an export that is refused makes no file, and leaves the one that was there', (t) => {
  const folder = folderOf(t);
  const jazmin = (args) => spawnSync(process.execPath, [cli, ...args], { encoding: 'utf8', env: { ...process.env, JAZMIN_KEY: '', JAZMIN_PASSWORD: '' } });
  for (const format of ['csv', 'json', 'xml']) {
    const target = path.join(folder, `out.${format}`);
    const refused = jazmin(['convert', fixture, target, '--filter', '{"nobody":1}']);
    assert.notEqual(refused.status, 0, format);
    assert.match(refused.stderr, /unknown column 'nobody'/, format);
    assert.equal(fs.existsSync(target), false, `${format}: no file is made`);

    fs.writeFileSync(target, KEPT);
    assert.notEqual(jazmin(['convert', fixture, target, '--filter', '{"nobody":1}']).status, 0, format);
    assert.equal(fs.readFileSync(target, 'utf8'), KEPT, `${format}: the file is as it was`);

    const done = jazmin(['convert', fixture, target, '--filter', '{"country":"ZA"}']);
    assert.equal(done.status, 0, `${format}: ${done.stderr}`);
    const reader = open(fixture);
    try {
      assert.equal(fs.readFileSync(target, 'utf8'), exportString(reader, format, { filter: { country: 'ZA' } }), format);
    } finally {
      reader.close();
    }
  }
});

// An export that fails part way (TASKS H-100): a chunk of the file that is read is damaged, so the rows before it are
// written and then the reader throws. Before, the part that was written was left at the path, and a CSV that ends at
// the end of a record reads as a whole file.
const posix = process.platform !== 'win32';
const root = process.getuid?.() === 0; // the system lets root write where others may not

/** A file of 40 chunks of 1,000 rows with bytes damaged about 60% of the way in: [its path, the rows a reader gives before it throws]. */
function damagedFile(folder) {
  const damaged = path.join(folder, 'damaged.jzm');
  write(damaged, Array.from({ length: 40_000 }, (_, id) => ({ id, name: `name ${id}`, note: `note ${(id * 7919) % 1000}` })), { chunkRows: 1000 });
  const bytes = fs.readFileSync(damaged);
  const at = Math.floor(bytes.length * 0.6);
  for (let i = 0; i < 64; i++) bytes[at + i] ^= 0xff;
  fs.writeFileSync(damaged, bytes);
  const reader = open(damaged);
  let given = 0;
  try {
    assert.throws(() => {
      for (const row of reader.rows()) given += row ? 1 : 0;
    }, JazminFormatError);
  } finally {
    reader.close();
  }
  assert.ok(given > 5000 && given < 40_000, `rows are given before the damage: ${given}`);
  return damaged;
}

test('an export that fails part way leaves the file that was there as it was, and nothing beside it', (t) => {
  const folder = folderOf(t);
  const reader = open(damagedFile(folder));
  t.after(() => reader.close());
  for (const format of ['csv', 'json', 'xml']) {
    const target = path.join(folder, `kept.${format}`);
    fs.writeFileSync(target, KEPT);
    assert.throws(() => exportFile(reader, format, target, { select: ['id', 'name'] }), JazminFormatError, format);
    assert.equal(fs.readFileSync(target, 'utf8'), KEPT, `${format}: the file is as it was`);
  }
  assert.deepEqual(fs.readdirSync(folder).sort(), ['damaged.jzm', 'kept.csv', 'kept.json', 'kept.xml']);
});

test('an export that fails part way leaves no file where none was', (t) => {
  const folder = folderOf(t);
  const reader = open(damagedFile(folder));
  t.after(() => reader.close());
  for (const format of ['csv', 'json', 'xml']) {
    const target = path.join(folder, `none.${format}`);
    assert.throws(() => exportFile(reader, format, target, { select: ['id', 'name'] }), JazminFormatError, format);
    assert.equal(fs.existsSync(target), false, `${format}: the part that was written is removed`);
    // A file that holds nothing is written in its place, and goes too.
    fs.writeFileSync(target, '');
    assert.throws(() => exportFile(reader, format, target, { select: ['id', 'name'] }), JazminFormatError, format);
    assert.equal(fs.existsSync(target), false, `${format}: over a file that held nothing`);
  }
  assert.deepEqual(fs.readdirSync(folder), ['damaged.jzm']);
});

test('an export that is whole takes the place of the file that was there, with its permissions, and leaves nothing beside it', (t) => {
  const folder = folderOf(t);
  const reader = open(fixture);
  t.after(() => reader.close());
  const target = path.join(folder, 'out.csv');
  fs.writeFileSync(target, KEPT);
  if (posix) fs.chmodSync(target, 0o600);
  // The file that was there is at the path until the export is whole: looked at each time a piece is written.
  const seen = [];
  const writeSync = fs.writeSync;
  const writes = t.mock.method(fs, 'writeSync', (...args) => {
    seen.push(fs.readFileSync(target, 'utf8'));
    return writeSync.apply(fs, args);
  });
  const synced = t.mock.method(fs, 'fsyncSync'); // counted, and done as it is
  exportFile(reader, 'csv', target);
  writes.mock.restore();
  assert.ok(seen.length > 0 && seen.every((text) => text === KEPT), 'while the export is written, the file that was there is at the path');
  assert.equal(fs.readFileSync(target, 'utf8'), exportString(reader, 'csv'));
  if (posix) assert.equal(fs.statSync(target).mode & 0o777, 0o600);
  assert.deepEqual(fs.readdirSync(folder), ['out.csv']);
  // It is on storage before it takes the place of the file that was there: a power failure leaves one of the two.
  assert.equal(synced.mock.callCount(), 1, 'put on storage before it takes the place');
  // Where no file was, and over one that holds nothing, it is written at the path as before.
  for (const was of [null, '']) {
    fs.rmSync(target);
    if (was !== null) fs.writeFileSync(target, was);
    exportFile(reader, 'csv', target);
    assert.equal(fs.readFileSync(target, 'utf8'), exportString(reader, 'csv'));
    assert.deepEqual(fs.readdirSync(folder), ['out.csv']);
  }
  assert.equal(synced.mock.callCount(), 1, 'as before where no file was');
});

test('an export to a pipe is written to it as it is, and a pipe is not removed when the export fails', { skip: !posix }, async (t) => {
  const folder = folderOf(t);
  const pipe = path.join(folder, 'pipe.csv');
  execFileSync('mkfifo', [pipe]);
  // Another program reads the pipe to its end, into a file.
  const readInto = (file) => once(spawn('sh', ['-c', 'cat "$0" > "$1"', pipe, file]), 'exit');
  const reader = open(fixture);
  t.after(() => reader.close());
  const whole = path.join(folder, 'whole.csv');
  let read = readInto(whole);
  exportFile(reader, 'csv', pipe);
  await read;
  assert.equal(fs.readFileSync(whole, 'utf8'), exportString(reader, 'csv'));

  const damaged = open(damagedFile(folder));
  t.after(() => damaged.close());
  const part = path.join(folder, 'part.csv');
  read = readInto(part);
  assert.throws(() => exportFile(damaged, 'csv', pipe, { select: ['id', 'name'] }), JazminFormatError);
  await read;
  assert.ok(fs.statSync(pipe).isFIFO(), 'the pipe is there still');
  assert.ok(fs.statSync(part).size > 65536, 'what was written before the export failed went to the pipe');
});

test('an export whose file the system lets grow no further, as on a full disk, leaves no part of it', { skip: !posix }, (t) => {
  const folder = folderOf(t);
  const target = path.join(folder, 'out.csv');
  // In another program, with a limit on the size of a file it writes, in blocks of 512 bytes. The export of 30,000
  // rows (517,789 bytes) is written in pieces and stopped on the way. The export of 3,000 (45,789 bytes) is one piece,
  // and the system takes a part of it with no error (issue #547): the error comes when the rest is written.
  const code = `import { exportFile, open } from ${JSON.stringify(new URL('../src/index.js', import.meta.url).href)};
    const reader = open(process.argv[1]);
    try { exportFile(reader, 'csv', process.argv[2]); console.log('exported'); } catch (error) { console.log(error.code); }
    reader.close();`;
  for (const [rows, blocks] of [[30_000, 200], [3000, 8]]) {
    const source = path.join(folder, `rows-${rows}.jzm`);
    write(source, Array.from({ length: rows }, (_, id) => ({ id, name: `name ${id}` })));
    const run = () => spawnSync('sh', ['-c', `ulimit -f ${blocks} && exec "$0" "$@"`, process.execPath, '--input-type=module', '-e', code, source, target], { encoding: 'utf8' });
    fs.rmSync(target, { force: true });
    let ran = run();
    assert.equal(ran.stdout.trim(), 'EFBIG', `${rows} rows: ${ran.stderr}`);
    assert.equal(fs.existsSync(target), false, `${rows} rows: no file where none was`);
    fs.writeFileSync(target, KEPT);
    ran = run();
    assert.equal(ran.stdout.trim(), 'EFBIG', `${rows} rows: ${ran.stderr}`);
    assert.equal(fs.readFileSync(target, 'utf8'), KEPT, `${rows} rows: the file is as it was`);
  }
  assert.deepEqual(fs.readdirSync(folder).sort(), ['out.csv', 'rows-3000.jzm', 'rows-30000.jzm']);
});

// The system may take only a part of what it is given to write, and says so by the count it gives back, with no
// error (issue #547): on a disk that is nearly full the error comes with the next write, and after the last piece of
// an export there was none. So the part was taken for the whole export.
test('an export is written until every byte is written, and a write that is cut short for good is an error', (t) => {
  const folder = folderOf(t);
  const reader = open(fixture);
  t.after(() => reader.close());
  const writeSync = fs.writeSync;
  /** fs.writeSync that takes at most `part` bytes of what it is given each time; with `then`, it throws that after its first call. */
  const cutShort = (part, then) => {
    let calls = 0;
    return (fd, data, offset, length, position) => {
      const bytes = typeof data === 'string' ? Buffer.from(data) : data;
      const from = typeof data === 'string' ? 0 : offset ?? 0;
      const count = typeof data === 'string' ? bytes.length : length ?? bytes.length - from;
      if (calls++ > 0 && then) throw then;
      return writeSync(fd, bytes, from, Math.min(part, count), position ?? null);
    };
  };
  for (const format of ['csv', 'json', 'xml']) {
    const text = exportString(reader, format, { select: ['id', 'name'] }); // with names outside ASCII: bytes are not characters
    assert.notEqual(Buffer.byteLength(text), text.length, 'the export has characters of more than one byte');
    const target = path.join(folder, `out.${format}`);
    for (const was of [null, KEPT]) {
      const what = `${format}, ${was === null ? 'a new file' : 'over a file'}`;
      // A part is taken each time, and the rest when it is written again: the export is whole. The parts: a byte at a
      // time, a few, many, and as many bytes as the text has characters (which is fewer than it has bytes).
      for (const part of [1, 7, 1000, text.length]) {
        fs.rmSync(target, { force: true });
        if (was !== null) fs.writeFileSync(target, was);
        const writes = t.mock.method(fs, 'writeSync', cutShort(part, null));
        try {
          exportFile(reader, format, target, { select: ['id', 'name'] });
        } finally {
          writes.mock.restore();
        }
        assert.equal(fs.readFileSync(target, 'utf8'), text, `${what}: ${part} bytes taken at first`);
      }
      // A part is taken and then the disk is full: an error, and nothing of the export is left.
      fs.rmSync(target, { force: true });
      if (was !== null) fs.writeFileSync(target, was);
      const full = Object.assign(new Error('ENOSPC: no space left on device, write'), { code: 'ENOSPC' });
      const writes = t.mock.method(fs, 'writeSync', cutShort(1000, full));
      try {
        assert.throws(() => exportFile(reader, format, target, { select: ['id', 'name'] }), (error) => error === full, what);
      } finally {
        writes.mock.restore();
      }
      if (was === null) assert.equal(fs.existsSync(target), false, `${what}: no file is left`);
      else assert.equal(fs.readFileSync(target, 'utf8'), was, `${what}: the file is as it was`);
    }
  }
  assert.deepEqual(fs.readdirSync(folder).sort(), ['out.csv', 'out.json', 'out.xml']);
});

test('in a folder that takes no new file, an export is written in its place, and one that fails gives its own error', { skip: !posix || root }, (t) => {
  const folder = folderOf(t);
  const damaged = open(damagedFile(folder));
  t.after(() => damaged.close());
  const reader = open(fixture);
  t.after(() => reader.close());
  const closed = path.join(folder, 'closed');
  fs.mkdirSync(closed);
  const target = path.join(closed, 'out.csv');
  fs.writeFileSync(target, KEPT);
  fs.chmodSync(closed, 0o555);
  try {
    // No file can be made beside it: it is written in its place, as before.
    exportFile(reader, 'csv', target);
    assert.equal(fs.readFileSync(target, 'utf8'), exportString(reader, 'csv'));
    // What was written cannot be removed there either: the error is the export's, and not that of the removal.
    assert.throws(() => exportFile(damaged, 'csv', target, { select: ['id', 'name'] }), JazminFormatError);
    assert.deepEqual(fs.readdirSync(closed), ['out.csv']);
  } finally {
    fs.chmodSync(closed, 0o755); // so that the folder can be cleared
  }
});

test('jazmin convert: an export that fails part way leaves the file that was there, and none where none was', (t) => {
  const folder = folderOf(t);
  const damaged = damagedFile(folder);
  const jazmin = (args) => spawnSync(process.execPath, [cli, ...args], { encoding: 'utf8', env: { ...process.env, JAZMIN_KEY: '', JAZMIN_PASSWORD: '' } });
  for (const format of ['csv', 'json', 'xml']) {
    const target = path.join(folder, `out.${format}`);
    assert.notEqual(jazmin(['convert', damaged, target]).status, 0, format);
    assert.equal(fs.existsSync(target), false, `${format}: no file is left`);
    fs.writeFileSync(target, KEPT);
    assert.notEqual(jazmin(['convert', damaged, target]).status, 0, format);
    assert.equal(fs.readFileSync(target, 'utf8'), KEPT, `${format}: the file is as it was`);
  }
  assert.deepEqual(fs.readdirSync(folder).sort(), ['damaged.jzm', 'out.csv', 'out.json', 'out.xml']);
});
