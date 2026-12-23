// Streaming CSV import (TASKS C-2): records read a block at a time must be exactly those of the whole text, and a file
// imported with importCSVFile() must equal fromCSV() of its text.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fromCSV, importCSVFile, open, readCsvRecords, toCSV, write } from '../src/index.js';
import { CsvRecordParser, parseCsvRecords } from '../src/formats/csv.js';

const tmp = (name) => path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-csv-')), name);

/** The parser before streaming (1.1.0), character by character: the reference the streaming parser must match. */
function referenceRecords(text, delimiter = ',') {
  const records = [];
  let record = [];
  let field = '';
  let quoted = false;
  let inQuotes = false;
  let i = 0;
  const endField = () => {
    record.push(quoted || field !== '' ? field : null);
    field = '';
    quoted = false;
  };
  while (i < text.length) {
    const ch = text[i];
    if (inQuotes) {
      if (ch === '"') {
        if (text[i + 1] === '"') {
          field += '"';
          i += 2;
          continue;
        }
        inQuotes = false;
      } else field += ch;
      i++;
      continue;
    }
    if (ch === '"' && field === '' && !quoted) {
      inQuotes = true;
      quoted = true;
    } else if (ch === delimiter) endField();
    else if (ch === '\r' || ch === '\n') {
      endField();
      records.push(record);
      record = [];
      if (ch === '\r' && text[i + 1] === '\n') i++;
    } else field += ch;
    i++;
  }
  if (inQuotes) throw new Error('CSV ends inside a quoted field');
  if (field !== '' || quoted || record.length > 0) {
    endField();
    records.push(record);
  }
  return records;
}

function random(seed) {
  let s = seed >>> 0;
  return () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) / 2 ** 32);
}

/** Random CSV text made of the pieces that matter: quotes, escaped quotes, delimiters and every line ending. */
function randomCsv(rnd, delimiter) {
  const parts = ['a', 'bc', ' ', '"', '""', delimiter, '\r', '\n', '\r\n', 'é', '日本', '"x""y"', ''];
  let text = '';
  const length = Math.floor(rnd() * 60);
  for (let i = 0; i < length; i++) text += parts[Math.floor(rnd() * parts.length)];
  // Quotes left open are an error in both parsers; close them half the time.
  return rnd() < 0.5 ? text : `${text}"`;
}

const outcome = (fn) => {
  try {
    return { records: fn() };
  } catch (error) {
    return { error: error.message };
  }
};

test('records from text in pieces of any size equal those of the whole text, as the reference parser reads them', () => {
  for (let seed = 1; seed <= 3000; seed++) {
    const rnd = random(seed);
    const delimiter = seed % 3 === 0 ? ';' : ',';
    const text = randomCsv(rnd, delimiter);
    const expected = outcome(() => referenceRecords(text, delimiter));
    assert.deepEqual(outcome(() => parseCsvRecords(text, delimiter)), expected, `seed ${seed}: ${JSON.stringify(text)}`);
    const pieces = outcome(() => {
      const parser = new CsvRecordParser(delimiter);
      const records = [];
      for (let at = 0; at < text.length;) {
        const size = 1 + Math.floor(rnd() * 5);
        records.push(...parser.push(text.slice(at, at + size)));
        at += size;
      }
      records.push(...parser.push('', true));
      return records;
    });
    assert.deepEqual(pieces, expected, `seed ${seed} in pieces: ${JSON.stringify(text)}`);
  }
});

test('a file read in small blocks gives the same records: multi-byte characters, line endings and quotes split', () => {
  const text = '\uFEFFid,name,note\r\n1,"Smith, J",é日本\r\n2,"say ""hi""",\n3,,"line one\r\nline two"\r\n';
  const file = tmp('split.csv');
  fs.writeFileSync(file, text);
  const expected = referenceRecords(text.slice(1));
  for (const blockSize of [1, 2, 3, 5, 7, 64, 1 << 20]) {
    assert.deepEqual([...readCsvRecords(file, { blockSize })], expected, `block ${blockSize}`);
  }
});

test('files read in blocks of random small sizes give the reference records, with any delimiter', () => {
  const file = tmp('random.csv');
  for (let seed = 1; seed <= 600; seed++) {
    const rnd = random(seed);
    const delimiter = [',', ';', '\t', '§'][seed % 4]; // § is not ASCII: found in the decoded text
    const text = randomCsv(rnd, delimiter) + randomCsv(rnd, delimiter);
    fs.writeFileSync(file, text);
    const expected = outcome(() => referenceRecords(text.replace(/^\uFEFF/, ''), delimiter));
    const blockSize = 1 + Math.floor(rnd() * 12);
    assert.deepEqual(outcome(() => [...readCsvRecords(file, { delimiter, blockSize })]), expected, `seed ${seed} block ${blockSize}: ${JSON.stringify(text)}`);
  }
});

test('importCSVFile() gives what fromCSV() gives for the same text', () => {
  const lines = ['id,amount,active,label,when'];
  for (let i = 0; i < 2500; i++) lines.push(`${i},${i % 7 === 0 ? '' : (i * 1.25).toString()},${i % 2 === 0},${i % 5 === 0 ? '' : `"L, ${i % 9}"`},2026-10-${String(1 + (i % 28)).padStart(2, '0')}`);
  const text = `${lines.join('\r\n')}\r\n`;
  const file = tmp('rows.csv');
  fs.writeFileSync(file, text);
  const expected = open(fromCSV(text, null, { chunkRows: 256 }));
  const actual = open(importCSVFile(file, null, { chunkRows: 256 }));
  assert.deepEqual(actual.columns, expected.columns);
  assert.deepEqual([...actual.rows()], [...expected.rows()]);
  // Written to a path, and without type inference.
  const out = tmp('rows.jzm');
  importCSVFile(file, out, { inferTypes: false });
  assert.ok(open(out).columns.every((c) => c.type === 'string'));
});

test('importCSVFile() with columns reads each value as its column type: a CSV export imports back exactly', () => {
  const columns = [
    { name: 'id', type: 'int' }, { name: 'at', type: 'datetime' }, { name: 'price', type: 'decimal' },
    { name: 'ok', type: 'bool' }, { name: 'data', type: 'binary' }, { name: 'meta', type: 'json' }, { name: 'ratio', type: 'float' },
  ];
  const rows = Array.from({ length: 300 }, (_, i) => ({
    id: i, at: i % 4 === 0 ? null : new Date(Date.UTC(2026, 0, 1) + i * 60_000), price: `${i}.05`, ok: i % 3 === 0,
    data: Buffer.from([i & 255, 7]), meta: { i, tags: ['a', 'b'] }, ratio: i / 8,
  }));
  const reader = open(write(null, rows, { columns }));
  const file = tmp('export.csv');
  fs.writeFileSync(file, toCSV(reader));
  const back = open(importCSVFile(file, null, { columns: reader.columns }));
  assert.deepEqual([...back.rows()], [...reader.rows()]);
});

test('importCSVFile() reports what is wrong with the file', () => {
  const file = (text) => {
    const f = tmp('bad.csv');
    fs.writeFileSync(f, text);
    return f;
  };
  assert.throws(() => importCSVFile(file(''), null), /CSV has no header row/);
  assert.throws(() => importCSVFile(file('a,b\n1,2\n1,2,3\n'), null), /CSV line 3 has more fields than the header/);
  assert.throws(() => importCSVFile(file('a,b\n"1,2\n'), null), /CSV ends inside a quoted field/);
  assert.throws(() => importCSVFile(file('a,c\n1,2\n'), null, { columns: [{ name: 'a', type: 'int' }, { name: 'b', type: 'int' }] }),
    /CSV column 'c' is not one of the columns given/);
  // A header that names a column twice: with the columns given, one of the two values would be lost without a word.
  // The first thing wrong with a header, from the left, is the one said.
  const two = { columns: [{ name: 'a', type: 'int' }, { name: 'b', type: 'int' }] };
  for (const [text, message] of [
    ['a,b,a\n1,2,3\n', /^CSV column 'a' is in the header more than once$/],
    ['b,b\n', /^CSV column 'b' is in the header more than once$/],
    ['a,a,c\n', /^CSV column 'a' is in the header more than once$/],
    ['a,c,a\n', /^CSV column 'c' is not one of the columns given$/],
  ]) {
    assert.throws(() => importCSVFile(file(text), null, two), { name: 'JazminValidationError', message }, text);
  }
  // With the columns worked out, the table would have two columns of one name.
  assert.throws(() => importCSVFile(file('a,a\n1,2\n'), null), /Duplicate column 'a'/);
  assert.throws(() => fromCSV('a,a\n1,2\n'), /Duplicate column 'a'/);
});

test('a CSV value that is not of its column\'s type is refused with its line and column, on every way in', () => {
  const file = (text) => {
    const f = tmp('bad.csv');
    fs.writeFileSync(f, text);
    return f;
  };
  const refused = (message) => ({ name: 'JazminValidationError', message });
  // With the columns worked out: a whole number that an int does not hold is not made into another number.
  const past = 'n\n1\n99999999999999999999\n';
  assert.throws(() => fromCSV(past), refused("CSV line 3, column 'n': not a whole number that an int holds"));
  assert.throws(() => importCSVFile(file(past), null), refused("CSV line 3, column 'n': not a whole number that an int holds"));
  // With the columns given, each of these was taken before: as 0, as NaN, as false, as 2 March, as no bytes.
  const out = tmp('out.jzm');
  for (const [type, text, wanted] of [
    ['int', '""', 'a whole number that an int holds'], ['int', '1e3', 'a whole number that an int holds'], ['int', '0x10', 'a whole number that an int holds'],
    ['float', 'abc', 'a number'], ['float', '""', 'a number'], ['bool', 'yes', 'true or false'], ['bool', '1', 'true or false'],
    ['datetime', '2026-02-30', 'a date and time, such as 2026-03-14T22:00:00.000Z'], ['datetime', '2026-03-14T22:00:00', 'a date and time, such as 2026-03-14T22:00:00.000Z'],
    ['decimal', '1e3', 'a decimal, such as -12.50'], ['binary', '!!', 'bytes as Base64 text'], ['json', '{', 'JSON text'],
  ]) {
    assert.throws(() => importCSVFile(file(`a,v\n1,\n2,${text}\n`), out, { columns: [{ name: 'v', type }, { name: 'a', type: 'int' }] }),
      refused(`CSV line 3, column 'v': not ${wanted}`), `${type} ${text}`);
    assert.equal(fs.existsSync(out), false, 'no file is left of text that was refused');
  }
  // A list or an object column is not read from CSV: said by its name, at its first value.
  const list = { columns: [{ name: 'v', type: 'list', item: { type: 'int' } }] };
  assert.throws(() => importCSVFile(file('v\n"[1,2]"\n'), null, list), refused("CSV column 'v': a list or an object column is not read from CSV"));
});

test('with the columns given, a number or a bool is read from the texts that are one where the columns are worked out', async () => {
  const { textAs, textType } = await import('../src/formats/text.js');
  const place = (n, name) => `line ${n}, ${name}`;
  // What the platform makes of text that is a number or a bool: the value the library gave before it had a rule.
  const plain = (type, text) => {
    if (type === 'bool') return text.toLowerCase() === 'true';
    const number = Number(text);
    return type === 'float' || Number.isSafeInteger(number) ? number : BigInt(text);
  };
  const alphabet = ['0', '7', '9', '-', '+', '.', 'e', 'E', 't', 'r', 'u', 'f', 'a', 'l', 's', 'T', 'R', 'U', 'x', ' ', '\u0665', '\u017F', '_', ','];
  const samples = ['', '-', '.', '1', '-1', '1.', '.5', '-.5', '1e5', '1E+5', '1e-5', 'e5', '1e', 'true', 'FALSE', 'True', '+1', '0x10', ' 1', '1 ', '9007199254740993'];
  const rnd = random(7);
  for (let n = 0; n < 50_000; n++) {
    let text = '';
    const length = Math.floor(rnd() * 7);
    for (let k = 0; k < length; k++) text += alphabet[Math.floor(rnd() * alphabet.length)];
    samples.push(text);
  }
  let taken = 0;
  for (const text of samples) {
    const type = textType(text);
    for (const column of ['int', 'float', 'bool']) {
      // An int is a float too, as a column of ints and floats is one of floats.
      if (type === column || (column === 'float' && type === 'int')) {
        assert.deepEqual(textAs({ name: 'v', type: column }, text, 0, place), plain(column, text), `${column} ${JSON.stringify(text)}`);
        taken++;
      } else if (!(column === 'float' && ['NaN', 'Infinity', '-Infinity'].includes(text))) {
        assert.throws(() => textAs({ name: 'v', type: column }, text, 0, place), /^JazminValidationError: line 0, v: not /, `${column} ${JSON.stringify(text)}`);
      }
    }
  }
  assert.ok(taken > 1500, `${taken} texts were numbers or bools`);
});

test('a date and time in CSV is read as Date reads the same ISO text, and nothing else is one', async () => {
  const { dateTimeMs } = await import('../src/formats/text.js');
  const rnd = random(11);
  const pad = (n, width = 2) => String(n).padStart(width, '0');
  let read = 0;
  for (let n = 0; n < 20_000; n++) {
    // Any day of the years 0000 to 9999, with a time and an offset, in each of the forms.
    const ms = Math.floor(rnd() * (253402300800000 + 62167219200000)) - 62167219200000;
    const iso = new Date(ms).toISOString();
    const [date, time] = [iso.slice(0, 10), iso.slice(11, 23)];
    assert.equal(dateTimeMs(iso), ms, iso);
    assert.equal(dateTimeMs(`${date}T${time.slice(0, 8)}Z`), ms - (ms % 1000 + 1000) % 1000, iso);
    assert.equal(dateTimeMs(`${date}T${time.slice(0, 5)}Z`), ms - (ms % 60000 + 60000) % 60000, iso);
    assert.equal(dateTimeMs(date), ms - (ms % 86400000 + 86400000) % 86400000, iso);
    const [hours, minutes, sign] = [Math.floor(rnd() * 24), Math.floor(rnd() * 60), rnd() < 0.5 ? '+' : '-'];
    assert.equal(dateTimeMs(`${date}T${time}${sign}${pad(hours)}:${pad(minutes)}`), ms - (sign === '+' ? 1 : -1) * (hours * 60 + minutes) * 60000, iso);
    read++;
  }
  // The first and the last day of every month of some years, leap years among them, against Date.
  for (const year of [0, 1, 4, 100, 400, 1900, 1969, 1970, 2000, 2024, 2026, 2100, 9999]) {
    for (let month = 1; month <= 12; month++) {
      const last = new Date(Date.UTC(2000, month, 0)).getUTCDate() - (month === 2 && !(year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0)) ? 1 : 0);
      for (const day of [1, last]) {
        const text = `${pad(year, 4)}-${pad(month)}-${pad(day)}`;
        assert.equal(dateTimeMs(text), Date.parse(`${text}T00:00:00.000Z`), text);
      }
      assert.equal(dateTimeMs(`${pad(year, 4)}-${pad(month)}-${pad(last + 1)}`), undefined, `a day past the end of ${year}-${month}`);
      assert.equal(dateTimeMs(`${pad(year, 4)}-${pad(month)}`), Date.parse(`${pad(year, 4)}-${pad(month)}-01T00:00:00.000Z`));
    }
  }
  assert.ok(read === 20_000);
});

test('Base64 in CSV is read from what an encoder writes, in either alphabet, and from nothing else', async () => {
  const { base64Bytes } = await import('../src/formats/text.js');
  const rnd = random(5);
  for (let n = 0; n < 5000; n++) {
    const bytes = Buffer.from(Array.from({ length: Math.floor(rnd() * 12) }, () => Math.floor(rnd() * 256)));
    const standard = bytes.toString('base64');
    for (const text of [standard, standard.replace(/=+$/, ''), bytes.toString('base64url'), standard.replace(/\+/g, '-').replace(/\//g, '_')]) {
      assert.deepEqual(base64Bytes(text), bytes, text);
    }
    // One character changed, added or taken away: the bytes of the text that results, or it is refused; never the
    // bytes of other text, as when a character is passed over.
    const at = Math.floor(rnd() * (standard.length + 1));
    const changed = ['A', '=', ' ', '!', '\n', '-'][Math.floor(rnd() * 6)];
    for (const text of [standard.slice(0, at) + changed + standard.slice(at), standard.slice(0, at) + standard.slice(at + 1)]) {
      const read = base64Bytes(text);
      if (read === undefined) continue;
      const body = text.replace(/=+$/, '');
      assert.match(body, /^[A-Za-z0-9+/_-]*$/, JSON.stringify(text));
      assert.equal(read.toString('base64').replace(/=+$/, ''), body.replace(/-/g, '+').replace(/_/g, '/'), JSON.stringify(text));
      assert.ok(text.length === body.length || text.length % 4 === 0, JSON.stringify(text));
    }
  }
});

test('the type of a value worked out from its bytes is the type its text is inferred as', async () => {
  const { textType, textTypeOfBytes } = await import('../src/formats/text.js');
  const alphabet = ['0', '7', '-', '+', '.', 'e', 'E', 't', 'r', 'u', 'f', 'a', 'l', 's', 'T', 'R', 'U', 'F', 'A', 'L', 'S', 'x', ' ', 'é', '4', '\u0014'];
  const samples = ['', '-', '.', '1', '-1', '1.', '.5', '-.5', '1e5', '1E+5', '1e-5', 'e5', '1e', '1.2.3', 'true', 'FALSE', 'True', 'truee', '--1', '1-'];
  const rnd = random(99);
  for (let n = 0; n < 50_000; n++) {
    let text = '';
    const length = Math.floor(rnd() * 7);
    for (let k = 0; k < length; k++) text += alphabet[Math.floor(rnd() * alphabet.length)];
    samples.push(text);
  }
  for (const text of samples) {
    const bytes = Buffer.from(`#${text}#`); // with bytes around it: only start..end counts
    assert.equal(textTypeOfBytes(bytes, 1, bytes.length - 1), textType(text), JSON.stringify(text));
  }
});
