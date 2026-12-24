// A JSON, CSV or XML file that is read is UTF-8 text (spec 10.1, 10.2, 10.3): one with bytes that are not UTF-8 is refused,
// wherever they stand and however the file is cut into the blocks it is read in. Read the usual way, each such byte
// becomes U+FFFD, and a file saved in another encoding is imported as other text than it holds, with no error.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { JazminValidationError, importCSVFile, importJSONFile, importXMLFile, open, readCsvRecords, readJsonObjects, readXmlRows } from '../src/index.js';
import { readCsvTypes } from '../src/formats/csv.js';
import { Utf8Check } from '../src/formats/text.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const vectors = (name) => JSON.parse(fs.readFileSync(path.resolve(here, '../../spec/conformance', name), 'utf8')).bytes;
const CSV = vectors('csv.json');
const XML = vectors('xml.json');
const JSON_FILES = vectors('json.json');
const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-utf8-'));
test.after(() => fs.rmSync(folder, { recursive: true, force: true }));
const fileOf = (name, data) => {
  const file = path.join(folder, name);
  fs.writeFileSync(file, data);
  return file;
};

// What the bytes are, by the platform's own decoder: not by the function the library asks.
const strict = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
function isText(data) {
  try {
    strict.decode(data);
    return true;
  } catch {
    return false;
  }
}

/**
 * The block (counted from 0) at which the platform's decoder refuses the bytes, given as blocks that end at `cuts`;
 * the count of blocks when it refuses them at their end; -1 when they are text.
 */
function refusedAt(data, cuts) {
  const decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
  const ends = [...cuts, data.length];
  let from = 0;
  for (let n = 0; n < ends.length; n++) {
    try {
      decoder.decode(data.subarray(from, ends[n]), { stream: true });
    } catch {
      return n;
    }
    from = ends[n];
  }
  try {
    decoder.decode();
    return -1;
  } catch {
    return ends.length;
  }
}

/**
 * Whether the check takes the bytes, given as blocks that end at `cuts`. A block is used again, as a reader does.
 * What the check makes ready to be read is the bytes it was given, in pieces that are each text: no piece ends inside
 * a character, so no reader is handed half of one. Bytes that are not text are refused at the block where a strict
 * decoder refuses them, and no later: nothing of a block is read once it is known that the file is not UTF-8.
 */
function taken(data, cuts) {
  const check = new Utf8Check('CSV');
  const block = Buffer.alloc(data.length);
  const ready = [];
  let blocks = 0;
  const keep = (pieces) => {
    for (const piece of pieces) {
      assert.ok(piece.length > 0 && isText(piece), `a piece that is not text: ${piece.toString('hex')} of ${data.toString('hex')} cut at ${cuts}`);
      ready.push(Buffer.from(piece));
    }
  };
  try {
    let from = 0;
    for (const to of [...cuts, data.length]) {
      data.copy(block, 0, from, to);
      keep(check.push(block.subarray(0, to - from)));
      block.fill(0x41);
      from = to;
      blocks++;
    }
    keep(check.push(block.subarray(0, 0), true));
    assert.deepEqual(Buffer.concat(ready), data, `${data.toString('hex')} cut at ${cuts}`);
    return true;
  } catch (error) {
    assert.ok(error instanceof JazminValidationError, String(error));
    assert.equal(error.message, 'CSV is not UTF-8 text');
    assert.equal(blocks, refusedAt(data, cuts), `refused at block ${blocks}: ${data.toString('hex')} cut at ${cuts}`);
    return false;
  }
}

function mulberry32(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

test('the check takes UTF-8 text and no other bytes, wherever the blocks end', () => {
  const answers = { text: 0, other: 0 };
  const same = (data, cuts) => {
    const expected = isText(data);
    assert.equal(taken(data, cuts), expected, `${data.toString('hex')} cut at ${cuts}`);
    answers[expected ? 'text' : 'other']++;
  };
  // Every file of the vectors: whole, cut once at every place, and in blocks of 1, 2, 3 and 5 bytes.
  for (const entry of [...CSV, ...XML, ...JSON_FILES]) {
    const data = Buffer.from(entry.hex, 'hex');
    same(data, []);
    for (let cut = 0; cut <= data.length; cut++) same(data, [cut]);
    for (const size of [1, 2, 3, 5]) same(data, Array.from({ length: Math.floor(data.length / size) }, (_, i) => (i + 1) * size));
  }
  // Every character at the edges of UTF-8 and beside them, alone and between two others, cut at every place.
  const edges = [0x7f, 0x80, 0x7ff, 0x800, 0xd7ff, 0xe000, 0xfffd, 0xffff, 0x10000, 0x10ffff];
  for (const code of edges) {
    const character = Buffer.from(String.fromCodePoint(code), 'utf8');
    for (const data of [character, Buffer.concat([Buffer.from('a'), character, Buffer.from('\u00e9')]), Buffer.concat([character, character])]) {
      for (let cut = 0; cut <= data.length; cut++) same(data, [cut]);
      for (let a = 0; a <= data.length; a++) for (let b = a; b <= data.length; b++) same(data, [a, b]);
    }
    // And each with one byte taken away, or one byte changed to each kind of byte there is.
    for (let at = 0; at < character.length; at++) {
      const less = Buffer.concat([Buffer.from('x'), character.subarray(0, at), character.subarray(at + 1), Buffer.from('y')]);
      for (let cut = 0; cut <= less.length; cut++) same(less, [cut]);
      for (const other of [0x00, 0x41, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0, 0xc1, 0xc2, 0xdf, 0xe0, 0xed, 0xef, 0xf0, 0xf4, 0xf5, 0xf8, 0xff]) {
        const changed = Buffer.concat([Buffer.from('x'), character, Buffer.from('y')]);
        changed[1 + at] = other;
        for (let cut = 0; cut <= changed.length; cut++) same(changed, [cut]);
      }
    }
  }
  // Bytes made at random of pieces of text and of pieces that are none, in blocks that end at random.
  const rnd = mulberry32(0x89);
  const pieces = ['a', ',', '"', '\n', '<a>', '\u00e9', '\u07ff', '\u20ac', '\ud7ff', '\ue000', '\ufffd', '\u{10000}', '\u{1F44B}', '\u{10FFFF}'].map((text) => Buffer.from(text, 'utf8'));
  const none = [[0xe9], [0x80], [0xbf], [0xc0, 0x80], [0xc1, 0xbf], [0xc3], [0xe2, 0x82], [0xf0, 0x9f, 0x91], [0xed, 0xa0, 0x80], [0xed, 0xbf, 0xbf], [0xe0, 0x9f, 0xbf], [0xf0, 0x8f, 0xbf, 0xbf],
    [0xf4, 0x90, 0x80, 0x80], [0xf5], [0xf8, 0x88, 0x80, 0x80, 0x80], [0xfe], [0xff]].map((list) => Buffer.from(list));
  for (let n = 0; n < 20000; n++) {
    const parts = [];
    const faults = rnd() < 0.5 ? 0 : 1 + Math.floor(rnd() * 2);
    for (let i = 1 + Math.floor(rnd() * 8); i > 0; i--) parts.push(pieces[Math.floor(rnd() * pieces.length)]);
    for (let i = 0; i < faults; i++) parts.splice(Math.floor(rnd() * (parts.length + 1)), 0, none[Math.floor(rnd() * none.length)]);
    let data = Buffer.concat(parts);
    if (rnd() < 0.15) data = data.subarray(0, Math.floor(rnd() * (data.length + 1))); // ended anywhere
    const cuts = [];
    for (let at = 0; at < data.length; at++) if (rnd() < 0.35) cuts.push(at);
    if (rnd() < 0.2) cuts.push(...cuts.splice(0).flatMap((cut) => [cut, cut])); // blocks of no bytes between them
    same(data, cuts);
  }
  assert.ok(answers.text >= 9000 && answers.other >= 9000, JSON.stringify(answers));
});

test('a file with bytes that are not UTF-8 is refused, however few bytes are read at a time', () => {
  const counts = { refused: 0, read: 0 };
  const outcome = (read) => {
    try {
      return { rows: read() };
    } catch (error) {
      assert.ok(error instanceof JazminValidationError, String(error));
      return { error: error.message };
    }
  };
  for (const [entries, extension, words, rowsOf] of [
    [CSV, 'csv', 'CSV is not UTF-8 text', (file, blockSize, entry) => [...readCsvRecords(file, { blockSize, delimiter: entry.delimiter ?? ',' })]],
    [CSV, 'csv', 'CSV is not UTF-8 text', (file, blockSize, entry) => [...readCsvTypes(file, { blockSize, delimiter: entry.delimiter ?? ',' })]],
    [XML, 'xml', 'XML is not UTF-8 text', (file, blockSize) => {
      const names = [];
      return [[...readXmlRows(file, { blockSize, names })].map((row) => [...row]), names];
    }],
    [JSON_FILES, 'json', 'JSON is not UTF-8 text', (file, blockSize) => [...readJsonObjects(file, { blockSize })]],
  ]) {
    for (const entry of entries) {
      const file = fileOf(`in.${extension}`, Buffer.from(entry.hex, 'hex'));
      const whole = outcome(() => rowsOf(file, 1 << 20, entry));
      // The vector's own answer is that of a whole import; here, only that the bytes are refused, or are not.
      if (entry.error === words) assert.deepEqual(whole, { error: words }, entry.name);
      else assert.ok(whole.rows, `${entry.name}: ${whole.error}`);
      for (const blockSize of [1, 2, 3, 4, 5, 7, 64]) {
        const found = outcome(() => rowsOf(file, blockSize, entry));
        // UTF-16 and UTF-32 may be refused before the first byte that no UTF-8 has, for a zero byte, which XML has not
        // and JSON has only in a string: a file with two faults is refused for the one that is come to first.
        if (extension !== 'csv' && /UTF-(16|32)/.test(entry.name)) assert.ok(found.error, `${entry.name}, ${blockSize} at a time`);
        else assert.deepEqual(found, whole, `${entry.name}, ${blockSize} at a time`);
      }
      counts[whole.error ? 'refused' : 'read']++;
    }
  }
  assert.ok(counts.refused >= 350 && counts.read >= 68, JSON.stringify(counts));
});

// The importers read a file 1 MiB at a time: a character that the end of a block cuts is a character, bytes that are
// none are found in whichever block they stand, and no file is left of one that is refused.
test('a character cut by the end of a block is read, and a byte that is none of UTF-8 is found in any block', () => {
  const MIB = 1 << 20;
  const columns = [{ name: 'id', type: 'int', nullable: true }, { name: 'a', type: 'string', nullable: true }];
  const kinds = [
    ['csv', importCSVFile, 'id,a\n', (i, text) => `${i},${text}\n`, '', 'CSV is not UTF-8 text'],
    ['xml', importXMLFile, '<jazmin>', (i, text) => `<row><id>${i}</id><a>${text}</a></row>\n`, '</jazmin>\n', 'XML is not UTF-8 text'],
    ['json', importJSONFile, '[\n', (i, text) => `${i ? ',' : ''}{"id":${i},"a":"${text}"}\n`, ']\n', 'JSON is not UTF-8 text'],
    ['jsonl', importJSONFile, '', (i, text) => `{"id":${i},"a":"${text}"}\n`, '', 'JSON is not UTF-8 text'],
  ];
  for (const [extension, importFile, head, row, tail, words] of kinds) {
    const output = path.join(folder, `out-${extension}.jzm`);
    // Rows up to just before the end of the first block, then a row whose value is cut by it at `at` bytes.
    const before = [head];
    let length = Buffer.byteLength(head);
    let n = 0;
    for (; length < MIB - 4096; n++) {
      before.push(row(n, `caf\u00e9 ${n}`));
      length += Buffer.byteLength(before.at(-1));
    }
    const lead = row(n, '\u0000').split('\u0000')[0];
    const start = Buffer.concat([Buffer.from(before.join('')), Buffer.from(lead)]);
    const after = Buffer.from(row(n, '\u0000').split('\u0000')[1] + row(n + 1, 'last') + tail);
    const made = (value) => Buffer.concat([start, Buffer.alloc(MIB - start.length - value.at, 0x70), value.bytes, after]);
    for (const character of ['\u00e9', '\u20ac', '\u{1F44B}']) {
      const bytes = Buffer.from(character, 'utf8');
      for (let at = 1; at < bytes.length; at++) {
        // Whole: read, with the columns worked out (the file is read twice) and with them given (once).
        for (const options of [{}, { columns }]) {
          fs.rmSync(output, { force: true });
          importFile(fileOf(`cut.${extension}`, made({ at, bytes })), output, options);
          const reader = open(output);
          assert.equal(reader.rowCount, n + 2, `${extension} ${character} ${at}`);
          const last = [...reader.find({ id: n })][0].a;
          assert.equal(last.length, MIB - start.length - at + character.length);
          assert.ok(last.endsWith(`p${character}`) && !last.includes('\ufffd'), `${extension} ${character} cut after ${at} of its bytes`);
          reader.close();
        }
        // Cut short at the end of the block: refused, and no file is left, though rows of the first block were
        // written when the columns are given.
        for (const options of [{}, { columns }]) {
          fs.rmSync(output, { force: true });
          const short = fileOf(`short.${extension}`, made({ at, bytes: bytes.subarray(0, at) }));
          assert.throws(() => importFile(short, output, options), (error) => error instanceof JazminValidationError && error.message === words, `${extension} ${character} ${at}`);
          assert.equal(fs.existsSync(output), false, `${extension}: a file is left`);
        }
      }
    }
    // A byte of Latin-1 as the last byte of the first block, as the first of the second, and at the very end.
    for (const [what, data] of [
      ['last of the first block', made({ at: 1, bytes: Buffer.from([0xe9]) })],
      ['first of the second block', made({ at: 0, bytes: Buffer.from([0xe9]) })],
      ['at the very end', Buffer.concat([made({ at: 1, bytes: Buffer.from('pp') }), Buffer.from([0xe9])])],
      ['the file ends inside a character', Buffer.concat([made({ at: 1, bytes: Buffer.from('pp') }), Buffer.from([0xf0, 0x9f, 0x91])])],
    ]) {
      for (const options of [{}, { columns }]) {
        fs.rmSync(output, { force: true });
        assert.throws(() => importFile(fileOf(`bad.${extension}`, data), output, options), (error) => error instanceof JazminValidationError && error.message === words, `${extension}: ${what}`);
        assert.equal(fs.existsSync(output), false, `${extension}, ${what}: a file is left`);
      }
    }
  }
});

// A file has two faults: it is not XML (or its CSV or its JSON is not ended), and bytes near its end are not UTF-8. A block is
// held to UTF-8 before anything of it is read, so a file that is read in one block is refused for its bytes, whatever
// else is wrong with it. Only that the file ends inside a character is known at its end and no sooner: such a file is
// refused for the fault that is come to first.
test('a file with another fault too is refused for its bytes, when one block holds both', () => {
  const kinds = [
    ['two.xml', '<jazmin><row><a>1</b></row></jazmin>', (file) => [...readXmlRows(file)]],
    ['two.csv', 'a,b\n"1', (file) => [...readCsvRecords(file)]],
    ['two.json', '[{"a":1},{"a":', (file) => [...readJsonObjects(file)]],
    ['two.jsonl', '{"a":1}\n{"a":', (file) => [...readJsonObjects(file)]],
    ['two.json', '[{"a":1}]x', (file) => [...readJsonObjects(file)]],
  ];
  for (const tail of [[0xe9], [0x41, 0xc3], [0xf0, 0x9f, 0x91], [0xe0, 0xa0], [0xed, 0x9f], [0xf4, 0x8f, 0xbf]]) {
    for (const [name, text, read] of kinds) {
      const file = fileOf(name, Buffer.concat([Buffer.from(text, 'utf8'), Buffer.from(tail)]));
      assert.throws(() => read(file), JazminValidationError, `${text} then ${Buffer.from(tail).toString('hex')}`);
    }
  }
  const tails = [[0xe9, 0x41], [0xe2, 0x41], [0xf0, 0x41, 0x42], [0xf0, 0x9f, 0x41], [0xc3, 0x41, 0x42, 0x43], [0xff], [0x80], [0xc0], [0xc1], [0xf5], [0xf8],
    [0xe0, 0x9f], [0xed, 0xa0], [0xf0, 0x8f], [0xf4, 0x90], [0xf0, 0x90, 0x41]];
  for (const tail of tails) {
    for (const [name, text, read, words] of [
      ['two.xml', '<jazmin><row><a>1</b></row></jazmin>', (file) => [...readXmlRows(file)], 'XML is not UTF-8 text'],
      ['two.xml', '<jazmin><row><a>1</a></row></jazmin><jazmin/>', (file) => [...readXmlRows(file)], 'XML is not UTF-8 text'],
      ['two.csv', 'a,b\n"1', (file) => [...readCsvRecords(file)], 'CSV is not UTF-8 text'],
      ['two.csv', 'a\u00a7b\n"1', (file) => [...readCsvRecords(file, { delimiter: '\u00a7' })], 'CSV is not UTF-8 text'],
      ['two.json', '[{"a":1},{"a":', (file) => [...readJsonObjects(file)], 'JSON is not UTF-8 text'],
      ['two.jsonl', '{"a":1}\n{"a":', (file) => [...readJsonObjects(file)], 'JSON is not UTF-8 text'],
      ['two.json', '[{"a":1}]x', (file) => [...readJsonObjects(file)], 'JSON is not UTF-8 text'],
      ['two.json', '[{"a":1 "b":2}]', (file) => [...readJsonObjects(file)], 'JSON is not UTF-8 text'],
    ]) {
      const file = fileOf(name, Buffer.concat([Buffer.from(text, 'utf8'), Buffer.from(tail)]));
      assert.throws(() => read(file), (error) => error instanceof JazminValidationError && error.message === words, `${text} then ${Buffer.from(tail).toString('hex')}`);
    }
  }
  // Without the bytes, each is refused for its other fault.
  assert.throws(() => [...readXmlRows(fileOf('two.xml', '<jazmin><row><a>1</b></row></jazmin>'))], (error) => error instanceof JazminValidationError && !error.message.includes('UTF-8'));
  assert.throws(() => [...readCsvRecords(fileOf('two.csv', 'a,b\n"1'))], (error) => error instanceof JazminValidationError && !error.message.includes('UTF-8'));
  for (const text of ['[{"a":1},{"a":', '{"a":1}\n{"a":', '[{"a":1}]x', '[{"a":1 "b":2}]']) {
    assert.throws(() => [...readJsonObjects(fileOf('two.json', text))], (error) => error instanceof JazminValidationError && !error.message.includes('UTF-8'), text);
  }
});

test('the command-line tool refuses a JSON, CSV or XML file that is not UTF-8, and leaves no file', () => {
  const cli = path.join(here, '../bin/jazmin.mjs');
  const convert = (input, output) => spawnSync(process.execPath, [cli, 'convert', input, output], { encoding: 'utf8', env: { ...process.env, JAZMIN_KEY: '', JAZMIN_PASSWORD: '' } });
  for (const [name, data, words] of [
    ['latin1.csv', Buffer.from('id,name\r\n1,Ren\u00e9e\r\n', 'latin1'), 'CSV is not UTF-8 text'],
    ['latin1.xml', Buffer.from('<jazmin><row><id>1</id><name>Ren\u00e9e</name></row></jazmin>', 'latin1'), 'XML is not UTF-8 text'],
    ['utf16.csv', Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from('id,name\r\n1,Ann\r\n', 'utf16le')]), 'CSV is not UTF-8 text'],
    ['utf16.xml', Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from('<jazmin><row><id>1</id><name>Ann</name></row></jazmin>', 'utf16le')]), 'XML is not UTF-8 text'],
    ['latin1.json', Buffer.from('[{"id":1,"name":"Ren\u00e9e"}]', 'latin1'), 'JSON is not UTF-8 text'],
    ['latin1.jsonl', Buffer.from('{"id":1,"name":"Ren\u00e9e"}\n', 'latin1'), 'JSON is not UTF-8 text'],
    ['utf16.json', Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from('[{"id":1,"name":"Ann"}]', 'utf16le')]), 'JSON is not UTF-8 text'],
    ['utf16.jsonl', Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from('{"id":1,"name":"Ann"}\n', 'utf16le')]), 'JSON is not UTF-8 text'],
  ]) {
    const output = path.join(folder, `${name}.jzm`);
    const result = convert(fileOf(name, data), output);
    assert.notEqual(result.status, 0, name);
    assert.ok(result.stderr.includes(words), `${name}: ${result.stderr}`);
    assert.equal(fs.existsSync(output), false, `${name}: a file is left`);
  }
  // The same text in UTF-8, with a byte order mark and without: read as the text it is.
  for (const [name, text] of [['utf8.csv', 'id,name\r\n1,Ren\u00e9e \u{1F44B}\r\n'], ['utf8.xml', '<jazmin><row><id>1</id><name>Ren\u00e9e \u{1F44B}</name></row></jazmin>'],
    ['utf8.json', '[{"id":1,"name":"Ren\u00e9e \u{1F44B}"}]'], ['utf8.jsonl', '{"id":1,"name":"Ren\u00e9e \u{1F44B}"}\n']]) {
    for (const mark of [[], [0xef, 0xbb, 0xbf]]) {
      const output = path.join(folder, `${name}.jzm`);
      fs.rmSync(output, { force: true });
      const result = convert(fileOf(name, Buffer.concat([Buffer.from(mark), Buffer.from(text, 'utf8')])), output);
      assert.equal(result.status, 0, `${name}: ${result.stderr}`);
      const reader = open(output);
      assert.deepEqual([...reader.rows()], [{ id: 1, name: 'Ren\u00e9e \u{1F44B}' }], name);
      reader.close();
    }
  }
});
