// An export to a file by name (`exportFile`, and so `jazmin convert`). The file is made when the export has text for
// it: an export that is refused before then makes no file, and leaves a file that was at its path as it was (TASKS
// H-97). Before, the file was opened first: a refused export left an empty file, and emptied one that was there.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { JazminValidationError, exportFile, exportString, open, write } from '../src/index.js';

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
