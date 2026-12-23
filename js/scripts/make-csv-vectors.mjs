// Writes spec/conformance/csv.json: the shared vectors for CSV (spec 10.2), with this library's answers. Run it after
// adding a case below; js/test/csv-vectors.test.js then holds this library to the file, and the .NET library, the
// Rust core and the Python package run the same file.
//
//   node scripts/make-csv-vectors.mjs            writes the file
//   node scripts/make-csv-vectors.mjs --check    fails when the file is not what this library answers
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { JazminValidationError, fromCSV, importCSVFile, open, toCSV } from '../src/index.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const spec = path.resolve(here, '../../spec');
const target = path.join(spec, 'conformance', 'csv.json');

// Each case: CSV text, and how it is read. `columns` given: the header names them and each value is read as its type
// (the library does that for a file, importCSVFile, so those cases are read from one).
const READS = [
  ['plain', 'id,name,score,active\r\n1,Ann,2.5,true\r\n2,Bob,-3,FALSE\r\n'],
  ['types: int, float (int with float), bool, string', 'a,b,c,d\n1,1,true,x\n-2,2.5,False,1\n007,1e3,TRUE,true\n'],
  ['a float in every form', 'f\n1.\n.5\n-0.25\n1E+3\n2e-2\n-.5e1\n'],
  ['what is no number is text', 'a,b,c,d,e,f\n+1,1.2.3,0x10,1e,.,--1\nNaN,Infinity,1_000,1 ,e5,-\n'],
  ['one value that is no number, or is of another type, makes the column text', 'a,b,c,d,e,f\n1.5,1e5,true,1,2.5,-.5\n.,1e,1,true,false,-.\n2,1e+,false,2,1,3\n'],
  ['a quoted empty field at the very end', 'a,b\nx,""'],
  ['null and the empty text', 'a,b\n,""\n"",\nx,y\n'],
  ['a column of nulls is a nullable string', 'a,b\n,1\n,2\n'],
  ['quotes, delimiters and line ends inside a field', 'a,b\n"x, ""y""","line 1\r\nline 2"\n"tab\there", plain \n'],
  ['a quote inside an unquoted field is kept', 'a,b\nx"y,"p"q\n'],
  ['line ends: LF, CRLF and CR', 'a,b\n1,2\r\n3,4\r5,6'],
  ['no line end after the last record', 'a\n1'],
  ['a line with nothing is a row of nulls', 'a,b\n1,2\n\n3,4\n'],
  ['fewer fields than the header are null', 'a,b,c\n1\n2,x\n3,y,z\n'],
  ['a byte order mark is passed over', '\uFEFFid,name\n1,Zoë\n'],
  ['a header name left out is columnN', 'a,,c\n1,2,3\n'],
  ['header only', 'a,b\n'],
  ['text of other scripts and beyond the BMP', 'name,note\nThandi,"naïve café — ☕"\n名前,👋🏽\n'],
  ['a large whole number', 'n\n9007199254740993\n-9223372036854775808\n9223372036854775807\n'],
  ['leading zeros kept without type inference', 'zip,n\n0042,1\n0007,true\n', { inferTypes: false }],
  ['another delimiter', 'a;b\n1;"x;y"\n2,5;z\n', { delimiter: ';' }],
  ['a tab as delimiter', 'a\tb\n1\t x \n', { delimiter: '\t' }],
  ['a delimiter that is not ASCII', 'a§b\n1§2\n', { delimiter: '§' }],
  ['more fields than the header', 'a,b\n1,2\n3,4,5\n'],
  ['a quoted field that does not end', 'a\n"x\n'],
  ['nothing at all', ''],
  ['a byte order mark and nothing else', '\uFEFF'],
  [
    'columns given: every type that text holds',
    'when,id,amount,photo,extra,name,ok,ratio\n2026-03-14T22:00:00.000Z,7,12.50,AQID,"{""a"":[1,null]}",Ann,true,0.5\n,,,,,,,\n2020-01-01T00:00:00.000Z,-1,-0.01,,[],"",FALSE,1e3\n',
    {
      columns: [
        { name: 'id', type: 'int' }, { name: 'name', type: 'string' }, { name: 'ratio', type: 'float' }, { name: 'ok', type: 'bool' },
        { name: 'amount', type: 'decimal' }, { name: 'when', type: 'datetime' }, { name: 'photo', type: 'binary' }, { name: 'extra', type: 'json' },
      ],
    },
  ],
  ['columns given: one the header leaves out is null', 'id\n1\n2\n', { columns: [{ name: 'id', type: 'int' }, { name: 'name', type: 'string' }] }],
  ['columns given: a header name that is not one of them', 'id,nme\n1,x\n', { columns: [{ name: 'id', type: 'int' }, { name: 'name', type: 'string' }] }],
  ['columns given: text that looks like a number stays text', 'code\n0042\ntrue\n', { columns: [{ name: 'code', type: 'string' }] }],
  // A header that names a column twice: a table has one column of a name, and a column one value in a row.
  ['a header that names a column twice', 'id,name,id\n1,x,2\n'],
  ['columns given: a header that names one of them twice', 'id,name,id\n1,x,2\n3,y,\n', { columns: [{ name: 'id', type: 'int' }, { name: 'name', type: 'string' }] }],
  // Names are compared exactly, as text: these are two columns, and the header names each once.
  ['columns given: names that differ only in their case are two columns', 'ID,id\n1,2\n,4\n', { columns: [{ name: 'id', type: 'int', nullable: true }, { name: 'ID', type: 'int', nullable: true }] }],
  // The text a value is written with. A float: the fewest digits that read back as the same value, with an exponent
  // only from 1e21 up and below 0.000001, and zero without a sign.
  [
    'a float is written with the fewest digits, and with an exponent only from 1e21 up and below 0.000001',
    'f\n1e21\n1E-7\n0.000001\n-0\n100000000000000000000\n123456789012345680000\n1.5e-7\n5e-324\n1.7976931348623157e308\n0.1\n100\n1234567.125\n-2.5E-10\n1e15\n0.00001\n4.35\n0.30000000000000004\n-1E+22\n',
  ],
  // JSON text: no white space, and no escapes but those JSON needs (a quote, a backslash, and the characters below a
  // space, the last as \b \t \n \f \r or \u00 and two lower-case digits).
  [
    'columns given: JSON text is written with the escapes JSON needs and no others',
    'j\n"{""a"" : ""Zo\\u00eb <b>&\'+ \\u540d\\u524d \\/""}"\n"[""\\ud83d\\ude00"", ""tab\\there"", ""\\u001F\\u0001"", ""q\\""q"", ""back\\\\slash""]"\n"""C\\u00f4te"""\n"{""n"":[1,2.5,-1,1e+21,true,null]}"\n',
    { columns: [{ name: 'j', type: 'json' }] },
  ],
  // A whole number that an int does not hold is not made into another number: it is refused, unless the column is
  // a float by its other values.
  ['a whole number past 64 bits is refused', 'n\n1\n99999999999999999999\n'],
  ['a whole number below the least int is refused', 'n\n-9223372036854775809\n'],
  ['a whole number past 64 bits among floats is a float', 'n\n1.5\n99999999999999999999\n'],
  // The digits are 0 to 9 and the letters a to z: a digit or a letter of another script makes no number and no bool.
  ['digits of another script are text', 'n,f\n\u0665,\u0661.\u0665\n\uFF11\uFF12,1\u0660\n'],
  ['true and false are spelt with the letters a to z', 'b,c\ntrue,FALSE\nfal\u017Fe,\u0054rue\n'],
];

// With the columns given, a value is read as its column's type, and text that is not of that type is refused: it is
// never made into another value, and never into null. What each type is read from, in one case for a type; then one
// case for each text that is refused, on the line after a value that is read.
const TAKEN = {
  int: ['5', '-5', '007', '-0', '9223372036854775807', '-9223372036854775808'],
  float: ['1.5', '5', '-.5', '1.', '1e3', '1E+3', '0.1e-5', '-0', 'NaN', 'Infinity', '-Infinity', '1e999', '-1e999', '1e-999'],
  bool: ['true', 'FALSE', 'True', 'tRuE'],
  decimal: ['12.50', '-0.01', '5', '0012.5', '-0', '0.10', '0.0000000000000000001', '123456789012345678901234567890', `0.${'1'.repeat(255)}`, '9'.repeat(256)],
  datetime: [
    '2026-03-14T22:00:00.000Z', '2026-03-14T22:00:00Z', '2026-03-14T22:00Z', '2026-03-14', '2026-03', '2026', '2026-03T22:00Z', '2026-03-14T22:00:00+02:00',
    '2026-03-14T22:00:00-05:30', '2026-03-14T00:30+23:59', '2026-03-14T22:00:00.1Z', '2026-03-14T22:00:00.123456789Z', '2026-03-14T22:00:00.9999Z', '2024-02-29', '2000-02-29', '0001-01-01T00:00:00Z',
    '9999-12-31T23:59:59.999Z', '1969-12-31T23:59:59.999Z',
  ],
  binary: ['AQID', 'AQI=', 'AQ==', 'AQ', 'AQI', 'AQIDBA', '-_-_', '+/+/', 'QQ==', ''],
  json: ['{"a":1}', ' {"a":1} ', '"x"', '1', 'true', '[]', '{}', '\t[1]\n', 'null'],
};
const REFUSED = {
  int: ['+5', '1.5', '5.0', 'x', '', ' 5', '5 ', '1e3', '0x10', '1_000', '9223372036854775808', '-9223372036854775809', '\u0665', '--1', '-', 'true'],
  float: ['+1.5', 'nan', 'inf', 'infinity', '+Infinity', 'abc', '', ' 1.5', '1,5', '0x10', '1_0', '.', '1e', '\u0661.\u0665', '1.5f'],
  bool: ['yes', '1', '0', '', ' true', 't'],
  decimal: ['+5', '.5', '5.', '1e3', 'abc', '', ' 1', '1,5', 'NaN', `0.${'1'.repeat(256)}`, '9'.repeat(257)],
  datetime: [
    '2026-03-14T22:00:00', '2026-03-14T22:00', '2026-03-14 22:00:00Z', '2026-03-14T22:00:00.1234567890Z', '14 March 2026', '2026-02-30', '2026-02-29', '1900-02-29',
    '2026-13-01', '2026-00-10', '2026-03-00', '2026-03-14T24:00:00Z', '2026-03-14T23:59:60Z', '', 'x', '1773525600000', '2026-03-14t22:00:00z', '2026-03-14T22:00:00+0200',
    '2026-03-14T22:00:00.Z', '2026-3-14', '2026-03-14T22:00:00+02', '2026-03-14T22:00:00 Z', '2026-03-14T', '2026-03-14Z', '20260314', '2026-03-14T22:00:00+24:00',
    '2026-03-14T22:00:00+02:60', ' 2026-03-14', '2026-03-14T22:00.5Z', '2026-03-14T22Z', '+275760-09-13T00:00:00.000Z', '-000001-01-01T00:00:00.000Z',
  ],
  binary: ['A', '!!', 'AQ ID', 'AQID\n', 'AQ=', 'AQ===', '=', '====', 'AQID====', 'A=ID', 'AQ==ID', 'QR==', 'AQIDB'],
  json: ['{', '{"a":1,}', "'x'", '01', 'x', '', '[1,2', '{"a":1}{"b":2}', 'NaN', '[1,]', 'True', '"a\tb"', '-', '1.', '.5', '+1', '"\\x"', '{"a"}', '{1:2}', '{"a":/*c*/1}'],
};
const field = (text) => (text === '' || /[",\r\n]/.test(text) || text.trim() !== text ? `"${text.replace(/"/g, '""')}"` : text);
const shown = (text) => (text.length > 40 ? `${text.slice(0, 12)}... (${text.length} characters)` : JSON.stringify(text));
for (const [type, texts] of Object.entries(TAKEN)) {
  READS.push([`columns given: what ${type === 'int' ? 'an' : 'a'} ${type} is read from`, `v\n${texts.map(field).join('\n')}\n`, { columns: [{ name: 'v', type }] }]);
}
for (const [type, texts] of Object.entries(REFUSED)) {
  for (const text of texts) READS.push([`columns given: ${type}: ${shown(text)} is refused`, `v\n${field(TAKEN[type][0])}\n${field(text)}\n`, { columns: [{ name: 'v', type }] }]);
}

// Each case: a file of spec/fixtures, and what of it is written.
const WRITES = [
  ['js-plain.jzm', { limit: 6 }],
  ['js-plain.jzm', { select: ['id', 'name', 'balance'], filter: { country: 'ZA' }, limit: 4, offset: 2 }],
  ['js-plain.jzm', { select: ['id', 'joined'], limit: 3, reverse: true, delimiter: ';' }],
  ['js-plain.jzm', { select: ['name', 'score', 'id'], limit: 3 }], // the columns in the order asked
  ['js-plain.jzm', { select: ['id', 'extra'], limit: 4, delimiter: '\t', newline: '\n' }],
  ['js-nested.jzm', { limit: 4 }],
  ['js-tables.jzm', { limit: 3 }],
  ['js-tables.jzm', { limit: 3, table: 'countries' }],
];

function read([name, csv, options = {}]) {
  const entry = { name, csv, ...options };
  try {
    let reader;
    if (options.columns) {
      const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-csv-'));
      fs.writeFileSync(path.join(folder, 'in.csv'), csv);
      importCSVFile(path.join(folder, 'in.csv'), path.join(folder, 'out.jzm'), options);
      reader = open(fs.readFileSync(path.join(folder, 'out.jzm')));
      fs.rmSync(folder, { recursive: true });
    } else reader = open(fromCSV(csv, null, options));
    entry.columns = reader.columns.map((c) => ({ name: c.name, type: c.type, nullable: c.nullable }));
    entry.rows = reader.rowCount;
    entry.written = toCSV(reader);
  } catch (e) {
    if (!(e instanceof JazminValidationError)) throw e;
    entry.error = e.message;
  }
  return entry;
}

function written([fixture, { table, ...options }]) {
  let reader = open(path.join(spec, 'fixtures', fixture));
  if (table) reader = open(path.join(spec, 'fixtures', fixture), { table });
  return { fixture, ...(table ? { table } : {}), ...options, csv: toCSV(reader, options) };
}

const vectors = {
  about: 'CSV (spec 10.2). reads: each entry is CSV text (csv), read with the delimiter (a comma when not given), with or without type inference (inferTypes, true when not given) or with the columns given (columns). It gives the columns and the number of rows, and written is those rows written as CSV again with a comma and CRLF, which says what each value was read as; or it is refused (error: the JavaScript library\'s message, which a library may use but need not). writes: a file of spec/fixtures (and a table of it), the rows a filter, select, limit, offset and reverse choose, and the CSV text they make with the delimiter and the newline given (a comma and CRLF when not). Every library must give the same columns, rows and text, and refuse the same entries.',
  reads: READS.map(read),
  writes: WRITES.map(written),
};
const text = `${JSON.stringify(vectors, null, 2)}\n`;
if (process.argv.includes('--check')) {
  if (fs.readFileSync(target, 'utf8').replace(/\r\n/g, '\n') !== text) {
    console.error('spec/conformance/csv.json is not what this library answers: run node scripts/make-csv-vectors.mjs');
    process.exit(1);
  }
  console.log(`csv.json: ${vectors.reads.length} texts read, ${vectors.writes.length} files written, as recorded`);
} else {
  fs.writeFileSync(target, text);
  console.log(`wrote ${target}: ${vectors.reads.length} texts read, ${vectors.writes.length} files written`);
}
