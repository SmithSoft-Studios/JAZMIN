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
import { NOT_UTF8, OTHER_ENCODINGS, UTF8, bytes, inEncoding } from './utf8-bytes.mjs';
import { REFUSED, TAKEN } from './value-texts.mjs';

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
  // What a delimiter is (spec 10.2): one character, and not a quote or a line end. Any other is refused, read or not.
  ['a space as delimiter', 'a b\n1 "x y"\n2 \n" z" 3\n', { delimiter: ' ' }],
  ['a delimiter outside the Basic Multilingual Plane', 'a\u{1F600}b\n1\u{1F600}"x\u{1F600}y"\n\u{1F601}\u{1F600}2\n', { delimiter: '\u{1F600}' }],
  ['a delimiter of no character is refused', 'a,b\n1,2\n', { delimiter: '' }],
  ['a delimiter of two characters is refused', 'a;;b\n1;;2\n', { delimiter: ';;' }],
  ['a delimiter of a character and a mark that joins it is refused', 'a,b\n1,2\n', { delimiter: 'e\u0301' }],
  ['a quote as delimiter is refused', 'a"b\n1"2\n', { delimiter: '"' }],
  ['a line feed as delimiter is refused', 'a,b\n1,2\n', { delimiter: '\n' }],
  ['a carriage return as delimiter is refused', 'a,b\n1,2\n', { delimiter: '\r' }],
  ['a delimiter that is refused, with the columns given', 'a,b\n1,2\n', { delimiter: '"', columns: [{ name: 'a', type: 'int' }, { name: 'b', type: 'int' }] }],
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
const field = (text) => (text === '' || /[",\r\n]/.test(text) || text.trim() !== text ? `"${text.replace(/"/g, '""')}"` : text);
const shown = (text) => (text.length > 40 ? `${text.slice(0, 12)}... (${text.length} characters)` : JSON.stringify(text));
for (const [type, texts] of Object.entries(TAKEN)) {
  READS.push([`columns given: what ${type === 'int' ? 'an' : 'a'} ${type} is read from`, `v\n${texts.map(field).join('\n')}\n`, { columns: [{ name: 'v', type }] }]);
}
for (const [type, texts] of Object.entries(REFUSED)) {
  for (const text of texts) READS.push([`columns given: ${type}: ${shown(text)} is refused`, `v\n${field(TAKEN[type][0])}\n${field(text)}\n`, { columns: [{ name: 'v', type }] }]);
}

// Each case: the bytes of a file, and how it is read. A file is UTF-8 text (spec 10.2): one with bytes that are not is
// refused, wherever they stand, and is not read with U+FFFD in their place.
const E9 = [0xe9];
const BYTES = [
  ...NOT_UTF8.flatMap(([what, bad]) => [
    [`not UTF-8: ${what} in a field`, ['id,a\n1,x', bad, 'y\n']],
    [`not UTF-8: ${what} at the end of a quoted field`, ['id,a\n1,"x', bad, '"\n']],
  ]),
  ...UTF8.map(([what, good]) => [`UTF-8: ${what} in a field`, ['id,a\n1,x', good, 'y\n']]),
  ['not UTF-8: E9 in a name of the header', ['id,caf', E9, '\n1,x\n']],
  ['not UTF-8: E9 in a quoted name of the header', ['id,"caf', E9, '"\n1,x\n']],
  ['not UTF-8: E9 in a column of numbers', ['id,n\n1,2\n2,3', E9, '\n']],
  ['not UTF-8: E9 alone as a field', ['id,a\n1,', E9, '\n']],
  ['not UTF-8: E9 as the last byte, with no line end', ['id,a\n1,x', E9]],
  ['not UTF-8: the file ends inside a character (C3)', ['id,a\n1,x\n', [0xc3]]],
  ['not UTF-8: the file ends inside a character of four bytes (F0 9F 91)', ['id,a\n1,x', [0xf0, 0x9f, 0x91]]],
  ['not UTF-8: E9 in a later row', ['id,a\n1,x\n2,y\n3,caf', E9, '\n4,z\n']],
  ['not UTF-8: E9 after the quote that closes a field', ['id,a\n1,"x"', E9, '\n']],
  ['not UTF-8: E9 in a quoted field with a doubled quote and a line end', ['id,a\n1,"x ""', E9, '""\r\ny"\n']],
  ['not UTF-8: E9 after a byte order mark', [[0xef, 0xbb, 0xbf], 'id,a\n1,caf', E9, '\n']],
  ['not UTF-8: E9 as the first byte', [E9, 'id,a\n1,x\n']],
  ['not UTF-8: E9 as the only byte', [E9]],
  ['not UTF-8: a character cut in two by the delimiter (C3 , A9)', ['id,a\n1', [0xc3], ',', [0xa9], '\n']],
  ['not UTF-8: a character cut in two by a line end (C3 LF A9)', ['a\nx', [0xc3], '\n', [0xa9], 'y\n']],
  ['not UTF-8: a character cut in two by a quote (C3 " A9)', ['a\n"x', [0xc3], '"', [0xa9], '\n']],
  ['not UTF-8: E9 where the delimiter would be', ['id', E9, 'a\n1', E9, 'x\n']],
  ['not UTF-8: E9 in a field, read with a semicolon', ['id;a\n1;caf', E9, '\n'], { delimiter: ';' }],
  ['not UTF-8: E9 in a field, read with a delimiter outside ASCII', ['id\u00a7a\n1\u00a7caf', E9, '\n'], { delimiter: '\u00a7' }],
  ['not UTF-8: the file ends inside a character, read with a delimiter outside ASCII', ['id\u00a7a\n1\u00a7x', [0xc3]], { delimiter: '\u00a7' }],
  ['not UTF-8: the file ends inside a character of four bytes, read with a delimiter outside ASCII', ['id\u00a7a\n1\u00a7x\n', [0xf0, 0x9f, 0x91]], { delimiter: '\u00a7' }],
  ['not UTF-8: half of a delimiter outside ASCII (C2)', ['id\u00a7a\n1', [0xc2], 'x\n'], { delimiter: '\u00a7' }],
  ['not UTF-8: E9 in a field, with the types not worked out', ['id,a\n1,caf', E9, '\n'], { inferTypes: false }],
  ['not UTF-8: UTF-16 with no byte order mark', [[...Buffer.from('id,a\r\n1,caf\u00e9\r\n', 'utf16le')]]],
  ['not UTF-8: Latin-1 text, a file of another encoding', [[...Buffer.from('id,name\r\n1,Ren\u00e9e Fran\u00e7ois\r\n2,J\u00fcrgen\r\n', 'latin1')]]],
  // A file in UTF-16 or UTF-32 is not UTF-8, with its byte order mark as without: no encoding is found by a mark.
  ...OTHER_ENCODINGS.flatMap(([what, encoding, mark]) => [
    [`not UTF-8: ${what} with its byte order mark (${mark})`, [inEncoding('id,a\r\n1,caf\u00e9\r\n', encoding)]],
    [`not UTF-8: ${what} with its byte order mark, and only ASCII in the text`, [inEncoding('id,a\r\n1,Ann\r\n', encoding)]],
    [`not UTF-8: the byte order mark of ${what} and nothing else`, [inEncoding('', encoding)]],
    [`columns given: not UTF-8: ${what} with its byte order mark`, [inEncoding('id,a\r\n1,Ann\r\n', encoding)], { columns: [{ name: 'id', type: 'int' }, { name: 'a', type: 'string' }] }],
  ]),
  ['not UTF-8: a byte order mark of UTF-8, then one of UTF-16 (EF BB BF FF FE)', [[0xef, 0xbb, 0xbf], inEncoding('id,a\r\n1,Ann\r\n', 'utf16le')]],
  ['columns given: not UTF-8: E9 in a field', ['id,a\n1,caf', E9, '\n'], { columns: [{ name: 'id', type: 'int' }, { name: 'a', type: 'string' }] }],
  ['columns given: not UTF-8: E9 in a later row', ['id,a\n1,x\n2,caf', E9, '\n'], { columns: [{ name: 'id', type: 'int' }, { name: 'a', type: 'string' }] }],
  ['columns given: not UTF-8: E9 in a name of the header', ['id,caf', E9, '\n1,x\n'], { columns: [{ name: 'id', type: 'int' }, { name: 'a', type: 'string' }] }],
  ['columns given: not UTF-8: E9 in a column of numbers', ['id,n\n1,2', E9, '\n'], { columns: [{ name: 'id', type: 'int' }, { name: 'n', type: 'int' }] }],
  ['UTF-8: a byte order mark, then text outside ASCII', [[0xef, 0xbb, 0xbf], 'id,name\n1,Ren\u00e9e \u{1F44B}\n']],
  ['UTF-8: text outside ASCII in the header, in a quoted field and at the very end', ['id,"caf\u00e9",\u65e5\u672c\n1,"\u00e9,\u00e9",\u{1F44B}']],
  ['UTF-8: text outside ASCII, read with a delimiter outside ASCII', ['id\u00a7a\n1\u00a7caf\u00e9 \u{1F44B}\n'], { delimiter: '\u00a7' }],
  ['columns given: not UTF-8: a character cut in two by a quote (C3 " A9)', ['id,a\n1,"x', [0xc3], '"', [0xa9], '\n'], { columns: [{ name: 'id', type: 'int' }, { name: 'a', type: 'string' }] }],
  ['not UTF-8: a character of four bytes cut in two by a quote (F0 9F " 91 8B)', ['a\n"', [0xf0, 0x9f], '"', [0x91, 0x8b], '\n']],
  ['not UTF-8: a character of four bytes cut by a quote after its first byte (F0 " 9F 91 8B)', ['a\n"x', [0xf0], '"', [0x9f, 0x91, 0x8b], '\n']],
  ['not UTF-8: a character of four bytes cut by a quote before its last byte (F0 9F 91 " 8B)', ['a\n"', [0xf0, 0x9f, 0x91], '"', [0x8b], '\n']],
  ['not UTF-8: a character of three bytes cut by a quote after its first byte (E2 " 82 AC)', ['a,b\n1,"x', [0xe2], '"', [0x82, 0xac], '\n']],
  ['not UTF-8: a character of three bytes cut by a quote before its last byte (E2 82 " AC)', ['a,b\n1,"', [0xe2, 0x82], '"', [0xac], 'y\n']],
  ['UTF-8: whole characters on the two sides of a quote', ['a\n"x\u00e9"\u20ac\u{1F44B}\n']],
  ['columns given: UTF-8: text outside ASCII', ['id,a\n1,caf\u00e9 \u{1F44B}\n'], { columns: [{ name: 'id', type: 'int' }, { name: 'a', type: 'string' }] }],
];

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
  // The line end, the delimiter and the rows asked for (spec 10.2, 9.6): what has no meaning is refused, and nothing is written.
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, newline: '\r' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, newline: '\r\n', delimiter: ',' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, delimiter: ' ' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, delimiter: '\u{1F600}' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 0 }],
  ['js-plain.jzm', { select: ['id', 'name'], offset: 498 }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, delimiter: '' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, delimiter: ';;' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, delimiter: '"' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, delimiter: '\n' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, delimiter: '\r' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 0, delimiter: '"' }], // refused where no row is written too
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, newline: '' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, newline: 'x' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, newline: '\n\r' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, newline: '\r\n\r\n' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: 2, newline: '\u2028' }],
  ['js-plain.jzm', { select: ['id', 'name'], limit: -1 }],
  ['js-plain.jzm', { select: ['id', 'name'], offset: -1 }],
  ['js-plain.jzm', { select: ['id', 'name'], filter: { id: -1 }, limit: -1 }], // refused where no row matches too
  ['js-plain.jzm', { select: ['id', 'name'], offset: -1, limit: 2, reverse: true }],
];

/** The file that importCSVFile makes of a file with these bytes (or this text). */
function ofFile(data, options) {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-csv-'));
  try {
    fs.writeFileSync(path.join(folder, 'in.csv'), data);
    importCSVFile(path.join(folder, 'in.csv'), path.join(folder, 'out.jzm'), options);
    return open(fs.readFileSync(path.join(folder, 'out.jzm')));
  } catch (e) {
    if (fs.existsSync(path.join(folder, 'out.jzm'))) throw new Error('a file is left of a file that was refused');
    throw e;
  } finally {
    fs.rmSync(folder, { recursive: true });
  }
}

function read([name, csv, options = {}]) {
  // The bytes of a file are given as a list of parts, and stand in the entry as hex.
  const data = typeof csv === 'string' ? null : bytes(...csv);
  const entry = data ? { name, hex: data.toString('hex'), ...options } : { name, csv, ...options };
  try {
    const reader = data || options.columns ? ofFile(data ?? csv, options) : open(fromCSV(csv, null, options));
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
  try {
    return { fixture, ...(table ? { table } : {}), ...options, csv: toCSV(reader, options) };
  } catch (e) {
    if (!(e instanceof JazminValidationError)) throw e;
    return { fixture, ...(table ? { table } : {}), ...options, error: e.message };
  }
}

const vectors = {
  about: 'CSV (spec 10.2). reads: each entry is CSV text (csv), read with the delimiter (a comma when not given), with or without type inference (inferTypes, true when not given) or with the columns given (columns). It gives the columns and the number of rows, and written is those rows written as CSV again with a comma and CRLF, which says what each value was read as; or it is refused (error: the JavaScript library\'s message, which a library may use but need not). bytes: each entry is the bytes of a file (hex), read as the entries of reads are, with the same answers: a file is UTF-8 text, and one with bytes that are not UTF-8 is refused, wherever they stand, and is not read with U+FFFD in their place; a file in UTF-16 or UTF-32 is such a file, with its byte order mark as without. writes: a file of spec/fixtures (and a table of it), the rows a filter, select, limit, offset and reverse choose, and the CSV text they make with the delimiter and the newline given (a comma and CRLF when not); or the entry is refused (error) and nothing is written: a delimiter that is not one character or is a quote or a line end, a newline that is not CRLF, LF or CR, and a limit or an offset that is negative (spec 9.6). A delimiter that is refused is refused in reads too. A library whose character holds one UTF-16 unit cannot be given a delimiter of no character, of several or of one above U+FFFF, and passes those entries over. Every library must give the same columns, rows and text, and refuse the same entries.',
  reads: READS.map(read),
  bytes: BYTES.map(read),
  writes: WRITES.map(written),
};
const text = `${JSON.stringify(vectors, null, 2)}\n`;
if (process.argv.includes('--check')) {
  if (fs.readFileSync(target, 'utf8').replace(/\r\n/g, '\n') !== text) {
    console.error('spec/conformance/csv.json is not what this library answers: run node scripts/make-csv-vectors.mjs');
    process.exit(1);
  }
  console.log(`csv.json: ${vectors.reads.length} texts read, ${vectors.bytes.length} files of bytes read, ${vectors.writes.length} files written, as recorded`);
} else {
  fs.writeFileSync(target, text);
  console.log(`wrote ${target}: ${vectors.reads.length} texts read, ${vectors.bytes.length} files of bytes read, ${vectors.writes.length} files written`);
}
