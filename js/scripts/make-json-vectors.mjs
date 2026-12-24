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
  about: 'JSON read from a file (spec 10.1). bytes: each entry is the bytes of a file (hex), an array of objects or JSON Lines, read with the columns worked out or with them given (columns). '
    + 'It gives columns (name, type, nullable), rows (how many) and written (the rows as CSV text, spec 10.2, which says what each value was read as), or it is refused (error: the message). '
    + 'A file is UTF-8 text, and one with bytes that are not UTF-8 is refused, wherever they stand, and is not read with U+FFFD in their place; '
    + 'a file in UTF-16 or UTF-32 is such a file, with its byte order mark as without. A byte order mark of UTF-8 at the start is passed over.',
  bytes: BYTES.map(read),
};
const made = `${JSON.stringify(vectors, null, 2)}\n`;
if (process.argv.includes('--check')) {
  if (!fs.existsSync(target) || fs.readFileSync(target, 'utf8').replace(/\r\n/g, '\n') !== made) {
    console.error('spec/conformance/json.json is not what this library answers: run node scripts/make-json-vectors.mjs');
    process.exit(1);
  }
  console.log(`json.json: ${vectors.bytes.length} files of bytes read, as recorded`);
} else {
  fs.writeFileSync(target, made);
  console.log(`wrote ${target}: ${vectors.bytes.length} files of bytes read`);
}
