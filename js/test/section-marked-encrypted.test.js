// A file with no key stores every section as it is. A section whose envelope says it is encrypted is damage there: a
// format error wherever the section is read, as verify() says, and never a key error, which sends the reader looking
// for a key that does not exist (spec 11; issue #344). The file's own flags say whether it has a key.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { JazminError, JazminFormatError, JazminKeyError, open } from '../src/index.js';
import '../browser/jazmin-browser.js';

const { JazminBrowser } = globalThis;
const FIXTURES = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', '..', 'spec', 'fixtures');
const fixture = (name) => fs.readFileSync(path.join(FIXTURES, name));
const marked = (sectionId) => `Section '${sectionId}' is marked as encrypted but the file is not`;
const isMarked = (sectionId) => (error) => error instanceof JazminFormatError && error.message === marked(sectionId);
const FLAGS = 4; // the file's flags in the preamble: bit 0 there says the file has a key

/** Everything in a file read: the first error, or null. */
function readAll(bytes) {
  try {
    const first = open(bytes);
    for (const name of first.tables.length ? first.tables : [undefined]) {
      const reader = name === undefined ? first : open(bytes, { table: name });
      for (const row of reader.rows()) assert.ok(row);
      const [column] = reader.columns;
      for (const row of reader.find({ [column.name]: { gte: reader.rows().next().value?.[column.name] } }, { limit: 3 })) assert.ok(row);
    }
    return null;
  } catch (error) {
    return error;
  }
}

/** The same through the browser library. */
async function readAllInBrowser(bytes) {
  try {
    const first = await JazminBrowser.open(bytes);
    for (const name of first.tables?.length ? first.tables : [undefined]) {
      const reader = name === undefined ? first : await JazminBrowser.open(bytes, { table: name });
      let first;
      for await (const row of reader.find()) {
        first ??= row;
        assert.ok(row);
      }
      const [column] = reader.columns;
      for await (const row of reader.find({ [column.name]: { gte: first?.[column.name] } }, { limit: 3 })) assert.ok(row);
    }
    return null;
  } catch (error) {
    return error;
  }
}

test('the first chunk of a file with no key, marked as encrypted: a format error that names the section', () => {
  const bytes = fixture('damaged/section-marked-encrypted.jzm');
  const good = fixture('js-tables.jzm');
  assert.deepEqual([...bytes.keys()].filter((i) => bytes[i] !== good[i]), [65], 'the fixture is js-tables.jzm with one bit changed');
  assert.equal(bytes[65] ^ good[65], 1);
  const section = "0/chunk/0/*";
  assert.throws(() => [...open(bytes).rows()], isMarked(section), 'rows');
  assert.throws(() => [...open(bytes).find({ id: 1 })], isMarked(section), 'find');
  // From a path, as from bytes.
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-marked-'));
  try {
    const file = path.join(folder, 'marked.jzm');
    fs.writeFileSync(file, bytes);
    const reader = open(file);
    assert.throws(() => [...reader.rows()], isMarked(section), 'rows of a file');
    reader.close();
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
  // The other table of the file is not damaged, and reads.
  assert.equal([...open(bytes, { table: 'countries' }).rows()].length, 5);
  // The check of the whole file names the same section, in its own words.
  assert.throws(() => open(bytes).verify(), (error) => error instanceof JazminFormatError && error.message === `Section '${section}' has an invalid envelope`);
});

test('the browser library gives the same error in the same words', async () => {
  const bytes = fixture('damaged/section-marked-encrypted.jzm');
  const error = await readAllInBrowser(bytes);
  assert.equal(error?.name, 'JazminFormatError');
  assert.equal(error.message, marked('0/chunk/0/*'));
});

// The lowest bit of every byte of a file in turn. In an envelope that bit is the mark; elsewhere the change is other
// damage, or none that reading meets. Whatever it is, a file whose flags say it has no key never asks for one.
for (const name of ['js-tables.jzm', 'js-plain.jzm', 'js-nested.jzm']) {
  test(`${name}: with one bit changed anywhere, reading never asks for a key the file does not have`, { timeout: 300_000 }, async () => {
    const good = fixture(name);
    assert.equal(good[FLAGS] & 1, 0, 'a file with no key');
    assert.equal(readAll(good), null);
    const counts = { read: 0, marked: 0, other: 0 };
    const sections = [];
    for (let at = 0; at < good.length; at++) {
      const bytes = Buffer.from(good);
      bytes[at] ^= 1;
      const error = readAll(bytes);
      if (error === null) {
        counts.read++;
        continue;
      }
      assert.ok(error instanceof JazminError, `byte ${at}: ${error?.stack}`);
      if (at === FLAGS) {
        // The file itself now says it has a key: here, and only here, one is asked for.
        assert.ok(error instanceof JazminKeyError && /This file is encrypted - supply a key or password/.test(error.message), `the file's flags: ${error.message}`);
        continue;
      }
      assert.ok(!(error instanceof JazminKeyError), `byte ${at}: ${error.message}`);
      const found = /^Section '(.+)' is marked as encrypted but the file is not$/.exec(error.message);
      if (found) {
        assert.ok(error instanceof JazminFormatError, `byte ${at}`);
        counts.marked++;
        sections.push([at, found[1]]);
      } else {
        counts.other++;
      }
    }
    // The header is one of the sections that are read, and so is the first chunk of rows.
    assert.ok(sections.some(([, id]) => id === 'header'), 'the header');
    assert.ok(sections.some(([, id]) => /^0\/chunk\/0\//.test(id)), 'the first chunk');
    assert.ok(counts.marked >= 3, JSON.stringify(counts));
    // The browser library: the same words for the same bytes. It reads the header and the chunks as the library
    // does; a section of an index that it does not read for these rows is not met, which is right too.
    let same = 0;
    for (const [at, id] of sections) {
      const bytes = Buffer.from(good);
      bytes[at] ^= 1;
      const error = await readAllInBrowser(bytes);
      if (error === null && id !== 'header' && !id.includes('/chunk/')) continue;
      assert.equal(error?.name, 'JazminFormatError', `the browser library, byte ${at} (${id}): ${error?.message}`);
      assert.equal(error.message, marked(id), `the browser library, byte ${at}`);
      same++;
    }
    assert.ok(same >= 2, `the browser library met ${same} of them`);
    console.log(`      ${name}: ${good.length} bytes; read ${counts.read}, marked as encrypted ${counts.marked} (${sections.map(([at, id]) => `${id} at ${at}`).join(', ')}), ${same} of them met by the browser library; other damage ${counts.other}`);
  });
}
