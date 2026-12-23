// Writes spec/conformance/xml.json: the shared vectors for XML (spec 10.3), with this library's answers. Run it after
// adding a case below; js/test/xml-vectors.test.js then holds this library to the file, and the .NET library runs the
// same file. (The Rust core does not read XML.)
//
//   node scripts/make-xml-vectors.mjs            writes the file
//   node scripts/make-xml-vectors.mjs --check    fails when the file is not what this library answers
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';
import { JazminValidationError, fromXML, importXMLFile, open, toCSV, toXML, write } from '../src/index.js';
import { comparableXml } from '../test/conformance-helpers.js';
import { REFUSED, TAKEN } from './value-texts.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const target = path.resolve(here, '../../spec/conformance/xml.json');

const doc = (rows) => `<jazmin>${rows}</jazmin>`;
const one = (fields) => doc(`<row>${fields}</row>`);
const column = (type, name = 'v') => [{ name, type, nullable: true }];
const ID_NAME = [{ name: 'id', type: 'int', nullable: true }, { name: 'name', type: 'string', nullable: true }];

// Each case: XML text, and how it is read. `columns` given: each element names one of them and its text is read as
// the column's type (the library does that for a file, importXMLFile, so those cases are read from one). `wellFormed:
// false`: text that is not well-formed XML, which every library refuses in the words of its own parser.
const READS = [
  // The shape: a root, a row for each of its elements, a column for each element of a row.
  ['plain', '<?xml version="1.0" encoding="UTF-8"?>\n<jazmin>\n  <row><id>1</id><name>Ann</name><score>2.5</score><active>true</active></row>\n  <row><id>2</id><name>Bob</name><score>-3</score><active>FALSE</active></row>\n</jazmin>\n'],
  ['a column whose name is no XML name is a field with its name', one('<id>1</id><field name="first name">Bob</field><field name=\'x y\'>2</field>')],
  ['the name of a field is read with its entities', one('<field name="a&amp;b &#65;&#x42;">1</field>')],
  ['a field with no name is the column field', one('<field>Bob</field>')],
  ['another attribute of a field, and attributes of the root and the rows, are not looked at', '<jazmin version="1"><row n="1"><a type="int">x</a><field kind="k" name="b">y</field></row></jazmin>'],
  ['a byte order mark is passed over', `\uFEFF${one('<id>1</id><name>Zo\u00eb</name>')}`],
  ['the root and the rows may have any name', '<data><item><id>1</id></item><line><id>2</id></line></data>'],
  ['names are compared exactly: these are two columns', one('<a>1</a><A>2</A>')],
  ['no rows', '<jazmin/>'],
  ['no rows, and white space', '<jazmin>\n</jazmin>\n'],
  ['only rows with no elements', doc('<row/><row></row>')],
  ['a row with no elements is a row of nulls', doc('<row><id>1</id></row><row/><row></row>')],
  ['a column that first comes in a later row is nullable', doc('<row><id>1</id></row><row><id>2</id><name>x</name></row>')],
  ['the columns are in the order they first come in', doc('<row><b>1</b></row><row><a>x</a><b>2</b></row><row><c>true</c><a>y</a></row>')],
  // Null and the empty text: a null is an element left out, and an empty element is the text of no characters.
  ['an empty element is the empty text, not a null', doc('<row><id>1</id><n/></row><row><id>2</id><n></n></row><row><id>3</id></row>')],
  ['an empty element among numbers makes the column text', doc('<row><n>1</n></row><row><n/></row>')],
  ['white space is part of a value', doc('<row><a>  x  </a><b>   </b><c>\n</c><d>x\ny</d><e>x\ty</e></row>')],
  // A row has one value for a column.
  ['a row with an element twice', one('<id>1</id><name>x</name><id>2</id>')],
  ['a row with an element twice, the same value', one('<id>1</id><id>1</id>')],
  ['a later row with an element twice', doc('<row><id>1</id></row><row><id>2</id></row><row><id>3</id><name>x</name><name>y</name></row>')],
  ['an element and a field of its name are one column twice', one('<id>1</id><field name="id">2</field>')],
  ['columns given: a row with an element twice', doc('<row><id>1</id></row><row><id>2</id><id>3</id></row>'), { columns: ID_NAME }],
  // Types are worked out as for CSV (spec 10.2).
  ['types: int, float (int with float), bool, string', doc('<row><a>1</a><b>1</b><c>true</c><d>x</d></row><row><a>-2</a><b>2.5</b><c>False</c><d>1</d></row><row><a>007</a><b>1e3</b><c>TRUE</c><d>true</d></row>')],
  ['what is no number is text', one('<a>+1</a><b>1.2.3</b><c>0x10</c><d>1e</d><e>NaN</e><f> 5 </f><g>\n  5\n</g>')],
  ['one value of another type makes the column text', doc('<row><a>1.5</a><b>true</b><c>1</c></row><row><a>.</a><b>1</b><c>true</c></row>')],
  ['leading zeros kept without type inference', doc('<row><zip>0042</zip><n>1</n></row><row><zip>0007</zip><n>true</n></row>'), { inferTypes: false }],
  ['a large whole number', doc('<row><n>9007199254740993</n></row><row><n>-9223372036854775808</n></row><row><n>9223372036854775807</n></row>')],
  ['a whole number past 64 bits is refused', doc('<row><n>1</n></row><row><n>99999999999999999999</n></row>')],
  ['a whole number past 64 bits among floats is a float', doc('<row><n>1.5</n></row><row><n>99999999999999999999</n></row>')],
  ['digits of another script are text', one('<n>\u0665</n><f>\u0661.\u0665</f>')],
  // What an element's text is made of.
  ['the five entities and character references', one('<a>&amp;&lt;&gt;&quot;&apos;</a><b>&#65;&#x42;&#x1F44B;</b><c>a > b</c>')],
  ['CDATA is text as it stands, and joins the text around it', one('<a><![CDATA[a<b&amp;c]]></a><b>x<![CDATA[<]]>y</b><c><![CDATA[  ]]></c><d><![CDATA[]]></d>')],
  ['comments and processing instructions are passed over', '<!-- c --><jazmin><!-- c --><row><a>x<!--c-->y</a><?pi y?><b>x<?pi y?>z</b></row><!-- c --><?pi y?><row><a>p</a></row></jazmin><!-- c -->'],
  ['text of other scripts and beyond the BMP', one('<name>na\u00efve caf\u00e9 \u2014 \u2615</name><field name="\u540d\u524d">\u{1F44B}\u{1F3FD}</field>')],
  // Line ends, as XML 1.0 reads them (its section 2.11): CR LF and CR in the text are a line feed, in a value and in
  // CDATA. A carriage return that is meant is written as a character reference, which is kept: a writer writes &#xD;.
  ['CR LF and CR in the text are read as a line feed', one('<a>x\r\ny\rz\n\r\r\n</a><b><![CDATA[x\r\ny\rz]]></b><c>\r</c><d>\r\n</d>')],
  ['a carriage return written as a character reference is kept', one('<a>x&#xD;\ny&#13;z&#xd;&#xA;</a><b>&#13;</b><c>&#xD;\r\n</c>')],
  ['line ends between elements are white space', '<jazmin>\r\n  <row>\r\n    <a>1</a>\r    <b>2</b>\r\n  </row>\r</jazmin>\r\n'],
  // In an attribute's value a tab, a line feed and a carriage return in the text are each a space (section 3.3.3), and
  // CR LF is one; written as character references they are kept.
  ['a tab and a line end in the name of a field are each a space', one('<field name="a\tb\nc\rd\r\ne">1</field>')],
  ['a tab and a line end in the name of a field, written as character references, are kept', one('<field name="a&#x9;b&#xA;c&#xD;d&#13;&#10;e">1</field>')],
  // What is not the shape.
  ['text between rows', doc('<row><a>1</a></row>text<row><a>2</a></row>')],
  ['text before the first row', doc('text<row><a>1</a></row>')],
  ['text after the last row', doc('<row><a>1</a></row>text')],
  ['text between the elements of a row', one('<a>1</a>text<b>2</b>')],
  ['text after the last element of a row', one('<a>1</a>text')],
  ['CDATA between rows', doc('<row><a>1</a></row><![CDATA[x]]><row><a>2</a></row>')],
  ['an element in a value', one('<a>x<b>y</b></a>')],
  ['an empty element in a value', one('<a>x<b/>y</a>')],
  // Not well-formed: refused, in the words of the library's parser.
  ['not well-formed: the root is not ended', '<jazmin><row><a>1</a></row>', { wellFormed: false }],
  ['not well-formed: a row is not ended', '<jazmin><row><a>1</a></jazmin>', { wellFormed: false }],
  ['not well-formed: an element is not ended', '<jazmin><row><a>1</row></jazmin>', { wellFormed: false }],
  ['not well-formed: a tag is not ended', '<jazmin><row><a>1</a></row><row', { wellFormed: false }],
  ['not well-formed: no XML at all', 'id,name\n1,x\n', { wellFormed: false }],
  ['not well-formed: text after the root', `${one('<a>1</a>')}text`, { wellFormed: false }],
  ['not well-formed: text after the root and a line end', `${one('<a>1</a>')}\n text`, { wellFormed: false }],
  ['not well-formed: a second root', `${one('<a>1</a>')}\n${one('<a>2</a>')}`, { wellFormed: false }],
  ['not well-formed: a second root after one with no rows', `<jazmin/>\n${one('<a>2</a>')}`, { wellFormed: false }],
  ['not well-formed: an end tag too many', `${one('<a>1</a>')}</jazmin>`, { wellFormed: false }],
  ['not well-formed: a byte order mark that is not at the start', `\n\uFEFF${one('<id>1</id>')}`, { wellFormed: false }],
  ['not well-formed: a name that starts with a digit', one('<1a>1</1a>'), { wellFormed: false }],
  ['not well-formed: an attribute with no quotes', one('<field name=n>1</field>'), { wellFormed: false }],
  ['not well-formed: an entity that is not one of the five', one('<a>&nbsp;</a>'), { wellFormed: false }],
  // The columns given.
  [
    'columns given: every type that text holds',
    doc('<row><when>2026-03-14T22:00:00.000Z</when><id>7</id><amount>12.50</amount><photo>AQID</photo><extra>{"a":[1,null]}</extra><name>Ann</name><ok>true</ok><ratio>0.5</ratio></row><row/>'
      + '<row><ratio>1e3</ratio><when>2020-01-01T00:00:00.000Z</when><id>-1</id><amount>-0.01</amount><photo/><extra>[]</extra><name/><ok>FALSE</ok></row>'),
    {
      columns: [
        { name: 'id', type: 'int', nullable: true }, { name: 'name', type: 'string', nullable: true }, { name: 'ratio', type: 'float', nullable: true },
        { name: 'ok', type: 'bool', nullable: true }, { name: 'amount', type: 'decimal', nullable: true }, { name: 'when', type: 'datetime', nullable: true },
        { name: 'photo', type: 'binary', nullable: true }, { name: 'extra', type: 'json', nullable: true },
      ],
    },
  ],
  ['columns given: one that no row has is null', doc('<row><id>1</id></row><row><id>2</id></row>'), { columns: ID_NAME }],
  ['columns given: an element that is not one of them', one('<id>1</id><nme>x</nme>'), { columns: ID_NAME }],
  ['columns given: text that looks like a number stays text', doc('<row><code>0042</code></row><row><code>true</code></row>'), { columns: column('string', 'code') }],
  ['columns given: no rows', '<jazmin/>', { columns: ID_NAME }],
  ['columns given: a list column is not read from XML', one('<v>[1]</v>'), { columns: [{ name: 'v', type: 'list', nullable: true, item: { type: 'int' } }] }],
  ['columns given: an object column is not read from XML', one('<v>{"a":1}</v>'), { columns: [{ name: 'v', type: 'object', nullable: true, fields: [{ name: 'a', type: 'int' }] }] }],
];

// With the columns given, an element's text is read as its column's type by the rule CSV has (spec 10.2), and text
// that is not of the type is refused: it is never made into another value, and never into null. What each type is read
// from, in one case for a type; then one case for each text that is refused, in the row after a value that is read.
const escape = (text) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;');
const shown = (text) => (text.length > 40 ? `${text.slice(0, 12)}... (${text.length} characters)` : JSON.stringify(text));
const rows = (texts) => doc(texts.map((text) => `<row><v>${escape(text)}</v></row>`).join(''));
for (const [type, texts] of Object.entries(TAKEN)) {
  READS.push([`columns given: what ${type === 'int' ? 'an' : 'a'} ${type} is read from`, rows(texts), { columns: column(type) }]);
}
for (const [type, texts] of Object.entries(REFUSED)) {
  for (const text of texts) READS.push([`columns given: ${type}: ${shown(text)} is refused`, rows([TAKEN[type][0], text]), { columns: column(type) }]);
}

// What is written: a table of string columns (the names) and its rows, a value for each column, null for none. The
// XML an implementation writes for it is compared in the form the suite compares XML in (README, "The XML of a
// shape"), which takes the text as an XML reader gives it: so a carriage return has to be written as a character
// reference, and in the name of a field a tab and a line feed too. Read again, the XML gives the same rows.
const WRITES = [
  ['the characters XML escapes', ['a'], [['a & b < c > d "e" \'f\''], ['&amp; &#65; ]]> <![CDATA[x]]>']]],
  ['a null is left out, and a text of no characters is an empty element', ['a', 'b'], [['x', null], [null, ''], [null, null], ['', '']]],
  ['a carriage return is written as a character reference', ['a', 'b'], [['one\r\ntwo\rthree', '\r'], ['\r\n', 'end\r'], ['\r\r\n\n\r', '\rstart']]],
  ['a tab and a line feed are written as they are', ['a', 'b'], [['one\ntwo\tthree', '\n'], ['\t', ' \n\t ']]],
  ['spaces at the ends of a value are kept', ['a'], [['  x  '], [' '], ['\tx\n']]],
  ['text beyond ASCII', ['a'], [['na\u00efve \u4e2d\u6587 \ud83d\udc4b \u00a0\u0085\u2028\ufffd']]],
  ['a column whose name is not an XML name is a field with the name', ['first name', 'xmlId', '1st', 'a&b<c>"d\'e', '\u00e9', 'dotted.name-1_x'],
    [['1', '2', '3', '4', '5', '6']]],
  ['a tab and a line end in the name of a field are character references', ['a\tb\nc\rd\r\ne', '\r', ' x '], [['1', '2', '3']]],
];

const sameRows = (reader, names, rows, how) => assert.deepEqual([...reader.rows()].map((row) => names.map((n) => row[n] ?? null)), rows, how);

function written([name, names, rows]) {
  const columns = names.map((n) => ({ name: n, type: 'string', nullable: true }));
  const xml = toXML(open(write(null, rows.map((row) => Object.fromEntries(names.map((n, i) => [n, row[i]]))), { columns })));
  // Read again it is the same rows: as text, and as a file with the columns given.
  sameRows(open(fromXML(xml, null, { inferTypes: false })), names, rows, `${name}: read again as text`);
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-xml-'));
  try {
    fs.writeFileSync(path.join(folder, 'in.xml'), xml);
    sameRows(open(importXMLFile(path.join(folder, 'in.xml'), null, { columns })), names, rows, `${name}: read again as a file`);
  } finally {
    fs.rmSync(folder, { recursive: true });
  }
  return { name, columns: names, rows, xml: comparableXml(xml) };
}

function read([name, xml, { wellFormed = true, ...options } = {}]) {
  const entry = { name, xml, ...options };
  try {
    let reader;
    if (options.columns) {
      const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-xml-'));
      fs.writeFileSync(path.join(folder, 'in.xml'), xml);
      try {
        importXMLFile(path.join(folder, 'in.xml'), path.join(folder, 'out.jzm'), options);
        reader = open(fs.readFileSync(path.join(folder, 'out.jzm')));
      } finally {
        fs.rmSync(folder, { recursive: true });
      }
    } else reader = open(fromXML(xml, null, options));
    if (!wellFormed) throw new Error(`'${name}' was read`);
    entry.columns = reader.columns.map((c) => ({ name: c.name, type: c.type, nullable: c.nullable }));
    entry.rows = reader.rowCount;
    entry.written = toCSV(reader);
  } catch (e) {
    if (!(e instanceof JazminValidationError)) throw e;
    if (wellFormed) entry.error = e.message;
    else entry.refused = true;
  }
  return entry;
}

const vectors = {
  about: 'XML (spec 10.3). reads: each entry is XML text (xml), read with or without type inference (inferTypes, true when not given) or with the columns given (columns). It gives columns (name, type, nullable), rows (how many) and written (the rows as CSV text, spec 10.2, which says what each value was read as); or error (the text is refused: the message, which every library gives word for word); or refused (the text is not well-formed XML: every library refuses it, each in the words of its own parser). '
    + 'writes: each entry is a table of string columns (columns: their names) and its rows (rows: a text for each column, null for none), and xml is the XML written for it, in the form the suite compares XML in (README, "The XML of a shape"). '
    + 'Read again, the XML an implementation wrote gives the same rows.',
  reads: READS.map(read),
  writes: WRITES.map(written),
};
const text = `${JSON.stringify(vectors, null, 2)}\n`;
if (process.argv.includes('--check')) {
  if (fs.readFileSync(target, 'utf8').replace(/\r\n/g, '\n') !== text) {
    console.error('spec/conformance/xml.json is not what this library answers: run node scripts/make-xml-vectors.mjs');
    process.exit(1);
  }
  console.log(`xml.json: ${vectors.reads.length} texts read, ${vectors.writes.length} tables written, as recorded`);
} else {
  fs.writeFileSync(target, text);
  console.log(`wrote ${target}: ${vectors.reads.length} texts read, ${vectors.writes.length} tables written`);
}
