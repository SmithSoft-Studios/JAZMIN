// Writes spec/conformance/json.json: the shared vectors for JSON that is read from a file (spec 10.1), with this
// library's answers. Run it after adding a case below; js/test/json-vectors.test.js then holds this library to the
// file, and the .NET library runs the same file. (The Rust core does not read JSON rows.)
//
//   node scripts/make-json-vectors.mjs            writes the file
//   node scripts/make-json-vectors.mjs --check    fails when the file is not what this library answers
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { JazminValidationError, importJSONFile, open, toCSV } from '../src/index.js';
import { NOT_UTF8, OTHER_ENCODINGS, UTF8, bytes, inEncoding } from './utf8-bytes.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const target = path.resolve(here, '../../spec/conformance/json.json');
const NOT_TEXT = 'JSON is not UTF-8 text';

// Each case: the bytes of a file, and how it is read. A file is UTF-8 text (spec 10.1): one with bytes that are not is
// refused, wherever they stand, and is not read with U+FFFD in their place. A file is an array of objects, or JSON
// Lines (an object on each line): each case is there in both forms.
const E9 = [0xe9];
const ID_A = [{ name: 'id', type: 'int' }, { name: 'a', type: 'string' }];
// The rows of a file in both forms: `rows` are lists of parts, each the bytes of one object; `first` are parts that
// stand before everything else in the file (a byte order mark).
const FORMS = [
  ['an array', (rows) => ['[', ...rows.flatMap((row, i) => (i ? [',\n', ...row] : row)), ']\n']],
  ['JSON Lines', (rows) => rows.flatMap((row) => [...row, '\n'])],
];
const both = (name, rows, options, first = []) => FORMS.map(([form, file]) => [`${name}, in ${form}`, [...first, ...file(rows)], options]);
const MARK = [0xef, 0xbb, 0xbf];
const text = (value) => JSON.stringify(value);
const BYTES = [
  ...NOT_UTF8.flatMap(([what, bad]) => [
    ...both(`not UTF-8: ${what} in a value`, [['{"id":1,"a":"x', bad, 'y"}']]),
    ...both(`not UTF-8: ${what} at the end of a value`, [['{"id":1,"a":"x', bad, '"}']]),
  ]),
  ...UTF8.flatMap(([what, good]) => both(`UTF-8: ${what} in a value`, [['{"id":1,"a":"x', good, 'y"}']])),
  ...both('not UTF-8: E9 in a name', [['{"id":1,"caf', E9, '":"x"}']]),
  ...both('not UTF-8: E9 in a value of a later row', [['{"a":"x"}'], ['{"a":"y"}'], ['{"a":"caf', E9, '"}'], ['{"a":"z"}']]),
  ...both('not UTF-8: E9 in a value inside a list', [['{"id":1,"a":["x","caf', E9, '"]}']]),
  ...both('not UTF-8: E9 in a name inside an object', [['{"id":1,"a":{"caf', E9, '":1}}']]),
  ...both('not UTF-8: E9 after a backslash in a value', [['{"id":1,"a":"x\\', E9, '"}']]),
  ...both('not UTF-8: E9 after a value, where a comma or the end of the object is looked for', [['{"id":1', E9, ',"a":"x"}']]),
  ...both('not UTF-8: E9 in white space inside an object', [['{"id":1, ', E9, ' "a":"x"}']]),
  ...both('not UTF-8: E9 after a byte order mark', [['{"id":1,"a":"caf', E9, '"}']], {}, [MARK]),
  ...both('not UTF-8: E9 as the first byte', [['{"id":1,"a":"x"}']], {}, [E9]),
  ...both('not UTF-8: E9 before the first object', [[E9, '{"id":1,"a":"x"}']]),
  ...both('not UTF-8: a character cut in two by a quote (C3 " A9)', [['{"id":1,"a":"x', [0xc3], '","b":"', [0xa9], 'y"}']]),
  ...both('not UTF-8: a character cut in two by an escape (C3 \\n A9)', [['{"id":1,"a":"x', [0xc3], '\\n', [0xa9], 'y"}']]),
  ['not UTF-8: E9 in white space between the objects of an array', ['[{"a":1},\n', E9, '\n{"a":2}]']],
  ['not UTF-8: E9 on a line of its own between the lines of JSON Lines', ['{"a":1}\n', E9, '\n{"a":2}\n']],
  ['not UTF-8: the file ends inside a character (C3), after an array', ['[{"a":1}]\n', [0xc3]]],
  ['not UTF-8: the file ends inside a character (C3), after the last line', ['{"a":1}\n', [0xc3]]],
  ['not UTF-8: the file ends inside a character (F0 9F 91), in a value', ['[{"a":"x', [0xf0, 0x9f, 0x91]]],
  ['not UTF-8: E9 after an array and a line end', ['[{"a":1}]\n', E9]],
  ['not UTF-8: E9 after the last line, with no line end', ['{"a":1}\n', E9]],
  ['not UTF-8: E9 as the only byte', [E9]],
  ['not UTF-8: Latin-1 text, a file of another encoding, an array', [[...Buffer.from('[{"id":1,"name":"Ren\u00e9e Fran\u00e7ois"},{"id":2,"name":"J\u00fcrgen"}]', 'latin1')]]],
  ['not UTF-8: Latin-1 text, a file of another encoding, JSON Lines', [[...Buffer.from('{"id":1,"name":"Ren\u00e9e Fran\u00e7ois"}\n{"id":2,"name":"J\u00fcrgen"}\n', 'latin1')]]],
  ['not UTF-8: UTF-16 with no byte order mark, and text outside ASCII', [[...Buffer.from('[{"id":1,"a":"caf\u00e9"}]', 'utf16le')]]],
  // A file in UTF-16 or UTF-32 is not UTF-8, with its byte order mark as without: no encoding is found by a mark.
  ...OTHER_ENCODINGS.flatMap(([what, encoding, mark]) => [
    [`not UTF-8: ${what} with its byte order mark (${mark}), an array`, [inEncoding('[{"id":1,"a":"caf\u00e9"}]', encoding)]],
    [`not UTF-8: ${what} with its byte order mark (${mark}), JSON Lines`, [inEncoding('{"id":1,"a":"caf\u00e9"}\n', encoding)]],
    [`not UTF-8: ${what} with its byte order mark, and only ASCII in the text, an array`, [inEncoding('[{"id":1,"a":"Ann"}]', encoding)]],
    [`not UTF-8: ${what} with its byte order mark, and only ASCII in the text, JSON Lines`, [inEncoding('{"id":1,"a":"Ann"}\n{"id":2,"a":"Bo"}\n', encoding)]],
    [`not UTF-8: the byte order mark of ${what} and nothing else`, [inEncoding('', encoding)]],
    [`columns given: not UTF-8: ${what} with its byte order mark, an array`, [inEncoding('[{"id":1,"a":"Ann"}]', encoding)], { columns: ID_A }],
    [`columns given: not UTF-8: ${what} with its byte order mark, JSON Lines`, [inEncoding('{"id":1,"a":"Ann"}\n', encoding)], { columns: ID_A }],
  ]),
  ['not UTF-8: a byte order mark of UTF-8, then one of UTF-16 (EF BB BF FF FE)', [MARK, inEncoding('[{"id":1,"a":"Ann"}]', 'utf16le')]],
  ...both('columns given: not UTF-8: E9 in a value', [['{"id":1,"a":"caf', E9, '"}']], { columns: ID_A }),
  ...both('columns given: not UTF-8: E9 in a value of a later row', [['{"id":1,"a":"x"}'], ['{"id":2,"a":"caf', E9, '"}']], { columns: ID_A }),
  ...both('columns given: not UTF-8: E9 in a name that is no column', [['{"id":1,"a":"x","caf', E9, '":2}']], { columns: ID_A }),
  ...both('UTF-8: a byte order mark, then text outside ASCII', [[`{"id":1,"name":${text('Ren\u00e9e \u{1F44B}')}}`]], {}, [MARK]),
  ...both('UTF-8: a byte order mark, then only ASCII', [['{"id":1,"a":"Ann"}'], ['{"id":2,"a":"Bo"}']], {}, [MARK]),
  ...both('UTF-8: text outside ASCII in a name, a value, a list and an object', [[`{"caf\u00e9":${text('\u65e5\u672c')},"b":[${text('\u{1F44B}')}],"c":{"\u00fc":${text('\u00e9')}}}`]]),
  ...both('UTF-8: the same characters as escapes are the same text', [['{"id":1,"a":"caf\\u00e9 \\ud83d\\udc4b"}'], [`{"id":2,"a":${text('caf\u00e9 \u{1F44B}')}}`]]),
  ...both('columns given: UTF-8: text outside ASCII', [[`{"id":1,"a":${text('caf\u00e9 \u{1F44B}')}}`]], { columns: ID_A }),
];

// Readable cases (spec 10.1): JSON text, read with the columns worked out or with them given (`columns`). An entry
// gives the columns (name, type, nullable), the number of rows, and the rows as CSV (`written`, spec 10.2, which says
// what each value was read as), or it is refused (`error`). These hold only what the JavaScript and .NET libraries
// agree on today; the open differences stay out until they are decided (numbers H-84, a value not of its column H-103,
// which files are read H-109).
const col = (name, type, nullable = true) => ({ name, type, nullable });
const READS = [
  ['types: int, float, bool and string', '[{"id":1,"score":2.5,"active":true,"name":"Ann"},{"id":2,"score":3,"active":false,"name":"Bob"}]'],
  ['types: an int then a float is a float', '[{"n":1},{"n":2.5}]'],
  ['types: int and string mixed is json', '[{"v":1},{"v":"x"}]'],
  ['types: a nested object is json', '[{"o":{"a":1,"b":[2,3]}}]'],
  ['types: a nested array is json', '[{"a":[1,2,3]}]'],
  ['nullable: a field a later row leaves out', '[{"a":1,"b":2},{"a":3}]'],
  ['nullable: an explicit null', '[{"a":1},{"a":null}]'],
  ['nullable: a field only a later row has', '[{"a":1},{"a":2,"b":3}]'],
  ['order: columns in first-seen order', '[{"b":1,"a":2},{"a":3,"b":4}]'],
  ['numbers: negative, zero and a fraction', '[{"a":-3,"b":0,"c":-0.5}]'],
  ['form: JSON Lines, two objects', '{"a":1}\n{"a":2}\n'],
  ['form: one object on a line', '{"a":1,"b":"x"}\n'],
  ['form: an array of one object', '[{"a":1}]'],
  ['an empty array is refused', '[]'],
  ['columns given: values coerced to the columns', '[{"id":1,"name":"Ann","score":2.5}]', { columns: [col('id', 'int', false), col('name', 'string', false), col('score', 'float', false)] }],
  ['columns given: a missing field is null', '[{"id":1},{"id":2,"name":"Bob"}]', { columns: [col('id', 'int', false), col('name', 'string', true)] }],
  ['columns given: a json column keeps its nesting', '[{"j":{"a":[1,2]}}]', { columns: [col('j', 'json', false)] }],
  // Left out until the libraries agree (H-109): with the columns given, the JavaScript library refuses an extra field
  // ('Row 0: unknown column ...') where .NET drops it, and reads a datetime from a string where .NET refuses it (H-85).
];

function readText([name, json, options = {}]) {
  const entry = { name, json };
  if (options.columns) entry.columns = options.columns;
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-json-'));
  const output = path.join(folder, 'out.jzm');
  try {
    fs.writeFileSync(path.join(folder, 'in.json'), json);
    importJSONFile(path.join(folder, 'in.json'), output, options);
    const reader = open(fs.readFileSync(output));
    entry.columns = reader.columns.map((c) => ({ name: c.name, type: c.type, nullable: c.nullable }));
    entry.rows = reader.rowCount;
    entry.written = toCSV(reader);
  } catch (e) {
    if (!(e instanceof JazminValidationError)) throw e;
    if (fs.existsSync(output)) throw new Error(`'${name}': a file is left of a file that was refused`);
    // A columns-given case keeps the given columns so a reader can replay it; others carry none.
    if (options.columns) entry.columns = options.columns;
    else delete entry.columns;
    entry.error = e.message;
  } finally {
    fs.rmSync(folder, { recursive: true });
  }
  return entry;
}

function read([name, parts, options = {}]) {
  const data = bytes(...parts);
  const entry = { name, hex: data.toString('hex'), ...options };
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-json-'));
  const output = path.join(folder, 'out.jzm');
  try {
    fs.writeFileSync(path.join(folder, 'in.json'), data);
    importJSONFile(path.join(folder, 'in.json'), output, options);
    const reader = open(fs.readFileSync(output));
    entry.columns = reader.columns.map((c) => ({ name: c.name, type: c.type, nullable: c.nullable }));
    entry.rows = reader.rowCount;
    entry.written = toCSV(reader);
  } catch (e) {
    if (!(e instanceof JazminValidationError)) throw e;
    if (fs.existsSync(output)) throw new Error(`'${name}': a file is left of a file that was refused`);
    entry.error = e.message;
  } finally {
    fs.rmSync(folder, { recursive: true });
  }
  // What a case is named for is what the library answers: bytes that are not UTF-8 are refused in these words, and
  // no other file is.
  const named = name.replace(/^columns given: /, '');
  if (named.startsWith('not UTF-8: ') !== (entry.error === NOT_TEXT) || (named.startsWith('UTF-8: ') && entry.error)) {
    throw new Error(`'${name}': ${entry.error ?? `read, ${JSON.stringify(entry.written)}`}`);
  }
  return entry;
}

const vectors = {
  about: 'JSON read from a file (spec 10.1). reads: each entry is JSON text (json), an array of objects or JSON Lines, read with the columns worked out or with them given (columns). '
    + 'bytes: the same, with the bytes of a file as hex (hex) in place of the text, to hold the bytes a file may have. '
    + 'Each gives columns (name, type, nullable), rows (how many) and written (the rows as CSV text, spec 10.2, which says what each value was read as), or it is refused (error: the message). '
    + 'A file is UTF-8 text, and one with bytes that are not UTF-8 is refused, wherever they stand, and is not read with U+FFFD in their place; '
    + 'a file in UTF-16 or UTF-32 is such a file, with its byte order mark as without. A byte order mark of UTF-8 at the start is passed over. '
    + 'The reads entries are what the JavaScript and .NET libraries agree on; the open differences (numbers H-84, a value not of its column H-103, which files are read H-109) are not here yet.',
  reads: READS.map(readText),
  bytes: BYTES.map(read),
};
const made = `${JSON.stringify(vectors, null, 2)}\n`;
if (process.argv.includes('--check')) {
  if (!fs.existsSync(target) || fs.readFileSync(target, 'utf8').replace(/\r\n/g, '\n') !== made) {
    console.error('spec/conformance/json.json is not what this library answers: run node scripts/make-json-vectors.mjs');
    process.exit(1);
  }
  console.log(`json.json: ${vectors.reads.length} texts and ${vectors.bytes.length} files of bytes read, as recorded`);
} else {
  fs.writeFileSync(target, made);
  console.log(`wrote ${target}: ${vectors.reads.length} texts and ${vectors.bytes.length} files of bytes read`);
}
