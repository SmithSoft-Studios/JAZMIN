// Streaming XML import (TASKS C-2): rows read a block at a time must be exactly those of the whole text, as the parser
// before streaming read them, and a file imported with importXMLFile() must equal fromXML() of its text.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { JazminValidationError, fromXML, importXMLFile, open, readXmlRows, toCSV, toXML, write } from '../src/index.js';
import { XmlRowParser, parseXml, xmlObject, xmlRecord } from '../src/formats/xml.js';
import { inferTextColumns } from '../src/formats/text.js';
import { comparableXml } from './conformance-helpers.js';
import '../browser/jazmin-browser.js';

const { JazminBrowser } = globalThis;

/** Positional text rows as objects of `columns`, each value read as its column's type (spec 10.3). */
const toObjects = (columns, rows) => rows.map((row, n) => xmlObject(columns, row, n));

const tmp = (name) => path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-xml-')), name);

// ---- the parser before streaming (1.1.0): the reference ----
const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" };
function referenceUnescape(text) {
  return text.replace(/&(#x[0-9a-fA-F]+|#\d+|\w+);/g, (m, e) => {
    if (e[0] === '#') return String.fromCodePoint(e[1] === 'x' ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10));
    if (!(e in ENTITIES)) throw new Error(`Unknown XML entity &${e};`);
    return ENTITIES[e];
  });
}
const TOKEN = /<!--[\s\S]*?-->|<\?[\s\S]*?\?>|<!DOCTYPE[^>]*>|<!\[CDATA\[([\s\S]*?)\]\]>|<(\/?)([A-Za-z_][\w.:-]*)((?:\s+[\w.:-]+\s*=\s*(?:"[^"]*"|'[^']*'))*)\s*(\/?)>|([^<]+)|(<)/g;
const NAME_ATTR = /\bname\s*=\s*(?:"([^"]*)"|'([^']*)')/;
function referenceParse(text, inferTypes = true) {
  const records = [];
  const names = [];
  const nameIndex = new Map();
  let depth = 0;
  let roots = 0;
  let record = null;
  let fieldName = null;
  let fieldText = '';
  let match;
  TOKEN.lastIndex = text.startsWith('\uFEFF') ? 1 : 0; // a byte order mark is passed over
  while ((match = TOKEN.exec(text))) {
    const [, cdata, closing, tag, attrs, selfClosing, chars, stray] = match;
    if (stray) throw new Error('Malformed XML');
    if (cdata !== undefined || chars !== undefined) {
      // Since 1.8.11: a line end as written is a line feed, as XML reads it; one written as a reference is kept.
      if (depth === 3) fieldText += cdata !== undefined ? cdata.replace(/\r\n?/g, '\n') : referenceUnescape(chars.replace(/\r\n?/g, '\n'));
      else if (cdata !== undefined || /[^ \t\r\n]/.test(chars)) throw new Error('Unexpected text in XML'); // since 1.8.11: CDATA too
      continue;
    }
    if (!tag) continue;
    if (!closing) {
      depth++;
      if (depth === 1 && roots++ > 0) throw new Error('XML is not well-formed (more than one root element)'); // since 1.8.11
      if (depth === 2) record = new Map();
      if (depth === 3) {
        const m = tag === 'field' ? NAME_ATTR.exec(attrs) : null;
        // Since 1.8.11: in an attribute's value a tab and a line end as written are each a space.
        fieldName = m ? referenceUnescape((m[1] ?? m[2]).replace(/\r\n|[\t\r\n]/g, ' ')) : tag;
        fieldText = '';
      }
      if (depth > 3) throw new Error('XML is nested deeper than root > row > field');
      if (!selfClosing) continue;
    }
    if (depth === 3) {
      if (!nameIndex.has(fieldName)) {
        nameIndex.set(fieldName, names.length);
        names.push(fieldName);
      }
      // Since 1.8.11: a row has one element for a column.
      if (record.has(nameIndex.get(fieldName))) throw new Error(`XML row ${records.length + 1} has more than one element for column '${fieldName}'`);
      record.set(nameIndex.get(fieldName), fieldText);
    } else if (depth === 2) {
      records.push(record);
    }
    depth--;
  }
  if (depth !== 0) throw new Error('XML is not well-formed (unclosed elements)');
  const positional = records.map((r) => names.map((_, i) => (r.has(i) ? r.get(i) : null)));
  const columns = inferTextColumns(names, positional, inferTypes);
  return { columns, rows: toObjects(columns, positional) };
}
// ---- end of the reference ----

function random(seed) {
  let s = seed >>> 0;
  return () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) / 2 ** 32);
}

const FRAGMENTS = ['<a>', '</a>', '<b>', '</b>', '<a/>', '<field name="x y">', '</field>', "<field name='q&amp;r'>", 'text', ' ', '\n', '42',
  '2.5', 'true', '&amp;', '&lt;', '&#233;', '&#x1F600;', '&bogus;', 'é', '日本', '<![CDATA[x<y]]>', '<!-- c > d -->', '<?pi x?>',
  '<!DOCTYPE j>', '<', '>', '"', "'", '<row>', '</row>', '<row/>', '<c d="e>f">', '</c>', '<field name="x\r\ny\tz\rw&#13;&#10;">', '\r', '\r\n'];
// What a value is made of: text, references, CDATA, and line ends in every form.
const VALUES = [...FRAGMENTS.slice(8, 22), '\r', '\r\n', 'p\rq', '&#13;', '&#xD;&#xA;', '<![CDATA[p\r\nq\r]]>'];

/** Random XML: mostly a document of the canonical shape, with fragments (some invalid) mixed in. */
function randomXml(rnd) {
  const pick = (list) => list[Math.floor(rnd() * list.length)];
  let xml = rnd() < 0.3 ? '<?xml version="1.0"?>\n' : '';
  xml += '<jazmin>';
  for (let r = Math.floor(rnd() * 4); r > 0; r--) {
    xml += '<row>';
    const names = ['a', 'b', 'c'];
    for (let f = Math.floor(rnd() * 4); f > 0; f--) {
      const name = rnd() < 0.05 ? pick(['a', 'b', 'c']) : names.splice(Math.floor(rnd() * names.length), 1)[0];
      xml += rnd() < 0.15 ? `<${name}/>` : `<${name}>${pick(VALUES)}${rnd() < 0.3 ? pick(VALUES) : ''}${rnd() < 0.1 ? pick(VALUES) : ''}</${name}>`;
    }
    if (rnd() < 0.2) xml += pick(FRAGMENTS);
    xml += '</row>';
  }
  if (rnd() < 0.3) xml += pick(FRAGMENTS);
  return rnd() < 0.9 ? `${xml}</jazmin>\n` : xml;
}

const outcome = (fn) => {
  try {
    return { result: fn() };
  } catch (error) {
    return { error: error.message };
  }
};

/** parseXml() with the bytes pushed in pieces of 1 to `max` bytes. */
function parseInPieces(text, rnd, max) {
  const bytes = Buffer.from(text, 'utf8');
  const parser = new XmlRowParser();
  const rows = [];
  for (let at = 0; at < bytes.length;) {
    const size = 1 + Math.floor(rnd() * max);
    rows.push(...parser.push(bytes.subarray(at, at + size)));
    at += size;
  }
  rows.push(...parser.push(Buffer.alloc(0), true));
  const positional = rows.map((row) => xmlRecord(row, parser.names.length));
  const columns = inferTextColumns(parser.names, positional, true);
  return { columns, rows: toObjects(columns, positional) };
}

test('rows from XML in pieces of any size equal those of the whole text, as the reference parser reads them', () => {
  for (let seed = 1; seed <= 4000; seed++) {
    const rnd = random(seed);
    const text = randomXml(rnd);
    const expected = outcome(() => referenceParse(text));
    assert.deepEqual(outcome(() => parseXml(text)), expected, `seed ${seed}: ${JSON.stringify(text)}`);
    assert.deepEqual(outcome(() => parseInPieces(text, rnd, 6)), expected, `seed ${seed} in pieces: ${JSON.stringify(text)}`);
  }
});

test('a file read in small blocks gives the same rows: tags, entities, CDATA and multi-byte characters split', () => {
  const text = '﻿<?xml version="1.0" encoding="UTF-8"?>\n<!-- a > comment -->\n<jazmin>\n  <row><name>Ann &amp; Bob</name><city>Zürich 日本</city>'
    + '<field name="two words">x</field></row>\n  <row><name><![CDATA[<raw> & text]]></name><age>31</age></row>\n  <row/>\n</jazmin>\n';
  const file = tmp('split.xml');
  fs.writeFileSync(file, text);
  const expected = referenceParse(text);
  for (const blockSize of [1, 2, 3, 5, 7, 64, 1 << 20]) {
    const names = [];
    const rows = [...readXmlRows(file, { blockSize, names })].map((row) => xmlRecord(row, names.length));
    const columns = inferTextColumns(names, rows, true);
    assert.deepEqual({ columns, rows: toObjects(columns, rows) }, expected, `block ${blockSize}`);
  }
});

test('importXMLFile() gives what fromXML() gives for the same text', () => {
  const rows = Array.from({ length: 2500 }, (_, i) => ({
    id: i, amount: i % 7 === 0 ? null : i * 1.25, active: i % 2 === 0, label: i % 5 === 0 ? null : `L & ${i % 9} <x>`, 'two words': `w${i}`,
  }));
  const text = toXML(open(write(null, rows)));
  const file = tmp('rows.xml');
  fs.writeFileSync(file, text);
  const expected = open(fromXML(text, null, { chunkRows: 256 }));
  const actual = open(importXMLFile(file, null, { chunkRows: 256 }));
  assert.deepEqual(actual.columns, expected.columns);
  assert.deepEqual([...actual.rows()], [...expected.rows()]);
  // A column that first appears after some rows is nullable, as fromXML() infers it.
  const late = tmp('late.xml');
  fs.writeFileSync(late, '<jazmin><row><a>1</a></row><row><a>2</a><b>x</b></row></jazmin>');
  assert.deepEqual(open(importXMLFile(late, null)).columns, open(fromXML(fs.readFileSync(late, 'utf8'), null)).columns);
});

test('importXMLFile() with columns reads each value as its column type: an XML export imports back exactly', () => {
  const columns = [
    { name: 'id', type: 'int' }, { name: 'at', type: 'datetime' }, { name: 'price', type: 'decimal' },
    { name: 'ok', type: 'bool' }, { name: 'data', type: 'binary' }, { name: 'meta', type: 'json' }, { name: 'ratio', type: 'float' },
  ];
  const rows = Array.from({ length: 300 }, (_, i) => ({
    id: i, at: i % 4 === 0 ? null : new Date(Date.UTC(2026, 0, 1) + i * 60_000), price: `${i}.05`, ok: i % 3 === 0,
    data: Buffer.from([i & 255, 7]), meta: { i, tags: ['a', '<b>'] }, ratio: i / 8,
  }));
  const reader = open(write(null, rows, { columns }));
  const file = tmp('export.xml');
  fs.writeFileSync(file, toXML(reader));
  const back = open(importXMLFile(file, null, { columns: reader.columns }));
  assert.deepEqual([...back.rows()], [...reader.rows()]);
});

test('importXMLFile() reports what is wrong with the file', () => {
  const file = (text) => {
    const f = tmp('bad.xml');
    fs.writeFileSync(f, text);
    return f;
  };
  assert.throws(() => importXMLFile(file('<jazmin><row><a>1</a></row>'), null), /not well-formed/);
  assert.throws(() => importXMLFile(file('<jazmin><row><a><b>1</b></a></row></jazmin>'), null), /nested deeper/);
  assert.throws(() => importXMLFile(file('<jazmin><row><a>&nope;</a></row></jazmin>'), null), /Unknown XML entity/);
  assert.throws(() => importXMLFile(file('<jazmin><row><a>1</a></row><!-- unclosed'), null), /Malformed XML/);
  assert.throws(() => importXMLFile(file('<jazmin><row><c>1</c></row></jazmin>'), null, { columns: [{ name: 'a', type: 'int' }] }),
    /XML element 'c' is not one of the columns given/);
});

// ---- one value for a column in a row, and a value of its column's type (TASKS H-80, spec 10.3) ----
const refused = (message) => (error) => error instanceof JazminValidationError && error.message === message;
const xmlFile = (text) => {
  const f = tmp('in.xml');
  fs.writeFileSync(f, text);
  return f;
};

test('a row with two elements for one column is refused with its row, on every way in, and no file is left', () => {
  const twice = '<jazmin><row><id>1</id><name>x</name></row><row><id>2</id><name>y</name><id>3</id></row></jazmin>';
  const wrong = refused("XML row 2 has more than one element for column 'id'");
  const columns = [{ name: 'id', type: 'int' }, { name: 'name', type: 'string' }];
  assert.throws(() => parseXml(twice), wrong);
  assert.throws(() => fromXML(twice, null), wrong);
  assert.throws(() => fromXML(twice, null, { inferTypes: false }), wrong);
  for (const options of [{}, { columns }]) {
    const out = tmp('out.jzm');
    assert.throws(() => importXMLFile(xmlFile(twice), out, options), wrong);
    assert.equal(fs.existsSync(out), false, 'no file is left of text that was refused');
  }
  // Wherever the bytes are cut, and whether the second is an element of the name or a field with it.
  for (const blockSize of [1, 2, 3, 7, 1 << 20]) assert.throws(() => [...readXmlRows(xmlFile(twice), { blockSize })], wrong, `block ${blockSize}`);
  assert.throws(() => parseXml('<jazmin><row><a b>1</a b><field name="a b">2</field></row></jazmin>'), /Malformed XML/);
  assert.throws(() => parseXml('<jazmin><row><field name="a b">1</field><field name=\'a b\'>2</field></row></jazmin>'),
    refused("XML row 1 has more than one element for column 'a b'"));
  assert.throws(() => parseXml('<jazmin><row><id/><id/></row></jazmin>'), refused("XML row 1 has more than one element for column 'id'"));
  // The same name in two rows is what a table is.
  assert.equal(parseXml('<jazmin><row><id>1</id></row><row><id>2</id></row></jazmin>').rows.length, 2);
});

test('an XML value that is not of its column\'s type is refused with its row and column, on every way in', () => {
  const columns = (type) => ({ columns: [{ name: 'v', type }, { name: 'a', type: 'int' }] });
  const out = tmp('out.jzm');
  // An empty element is the text of no characters: no number, no date, no JSON. It was read as 0 in a number column.
  for (const [type, wanted] of [
    ['int', 'a whole number that an int holds'], ['float', 'a number'], ['bool', 'true or false'], ['decimal', 'a decimal, such as -12.50'],
    ['datetime', 'a date and time, such as 2026-03-14T22:00:00.000Z'], ['json', 'JSON text'],
  ]) {
    for (const empty of ['<v/>', '<v></v>', '<v><![CDATA[]]></v>']) {
      assert.throws(() => importXMLFile(xmlFile(`<jazmin><row><a>1</a></row><row><a>2</a>${empty}</row></jazmin>`), out, columns(type)),
        refused(`XML row 2, column 'v': not ${wanted}`), `${type} ${empty}`);
      assert.equal(fs.existsSync(out), false, 'no file is left of text that was refused');
    }
  }
  // In a string column it is the empty text, and in a binary column no bytes; an element left out is a null.
  const kept = open(importXMLFile(xmlFile('<jazmin><row><s/><b/></row><row/></jazmin>'), null,
    { columns: [{ name: 's', type: 'string' }, { name: 'b', type: 'binary' }] }));
  assert.deepEqual([...kept.rows()], [{ s: '', b: Buffer.alloc(0) }, { s: null, b: null }]);
  // Text that is of another type, by the rule CSV has: never another value.
  for (const [type, text, wanted] of [
    ['int', '1.5', 'a whole number that an int holds'], ['int', ' 5 ', 'a whole number that an int holds'], ['int', '+5', 'a whole number that an int holds'],
    ['float', '1,5', 'a number'], ['float', 'abc', 'a number'], ['bool', 'yes', 'true or false'], ['decimal', '1e3', 'a decimal, such as -12.50'],
    ['datetime', '2026-02-30', 'a date and time, such as 2026-03-14T22:00:00.000Z'], ['datetime', '2026-03-14T22:00:00', 'a date and time, such as 2026-03-14T22:00:00.000Z'],
    ['binary', '!!', 'bytes as Base64 text'], ['binary', 'AQ ID', 'bytes as Base64 text'], ['json', '{', 'JSON text'],
  ]) {
    assert.throws(() => importXMLFile(xmlFile(`<jazmin><row><a>1</a></row><row><v>${text}</v></row></jazmin>`), out, columns(type)),
      refused(`XML row 2, column 'v': not ${wanted}`), `${type} ${text}`);
    assert.equal(fs.existsSync(out), false);
  }
  // With the columns worked out, every value is of its column's type but a whole number that 64 bits do not hold.
  const large = '<jazmin><row><n>1</n></row><row><n>2</n></row><row><n>99999999999999999999</n></row></jazmin>';
  const tooLarge = refused("XML row 3, column 'n': not a whole number that an int holds");
  assert.throws(() => parseXml(large), tooLarge);
  assert.throws(() => fromXML(large, null), tooLarge);
  assert.throws(() => importXMLFile(xmlFile(large), out), tooLarge);
  assert.equal(fs.existsSync(out), false);
  // A list or an object column is not read from XML: said by its name, at its first value.
  const list = { columns: [{ name: 'v', type: 'list', item: { type: 'int' } }] };
  assert.throws(() => importXMLFile(xmlFile('<jazmin><row><v>[1,2]</v></row></jazmin>'), null, list),
    refused("XML column 'v': a list or an object column is not read from XML"));
});

test('text outside a value is refused, CDATA too; a byte order mark is passed over at the start only', () => {
  const stray = refused('Unexpected text in XML');
  for (const text of [
    '<jazmin><row><a>1</a></row>x<row><a>2</a></row></jazmin>', '<jazmin><row><a>1</a></row><![CDATA[x]]><row><a>2</a></row></jazmin>',
    '<jazmin><row><a>1</a></row><![CDATA[ ]]></jazmin>', '<jazmin><row><a>1</a><![CDATA[]]></row></jazmin>', '<jazmin><row><a>1</a>\u00a0</row></jazmin>',
    '<jazmin><row><a>1</a></row></jazmin>x', '\n\uFEFF<jazmin><row><a>1</a></row></jazmin>', '<jazmin>\uFEFF<row><a>1</a></row></jazmin>',
  ]) {
    assert.throws(() => parseXml(text), stray, JSON.stringify(text));
    for (const blockSize of [1, 2, 5, 1 << 20]) assert.throws(() => [...readXmlRows(xmlFile(text), { blockSize })], stray, `${JSON.stringify(text)}, block ${blockSize}`);
  }
  // A document has one root: the rows of a second one were read as more rows of the table.
  for (const text of ['<jazmin><row><a>1</a></row></jazmin><jazmin><row><a>2</a></row></jazmin>', '<jazmin/>\n<jazmin><row><a>2</a></row></jazmin>', '<a/><b/>']) {
    assert.throws(() => parseXml(text), refused('XML is not well-formed (more than one root element)'), text);
    for (const blockSize of [1, 3, 1 << 20]) {
      assert.throws(() => [...readXmlRows(xmlFile(text), { blockSize })], refused('XML is not well-formed (more than one root element)'), `${text}, block ${blockSize}`);
    }
  }
  const marked = '\uFEFF<jazmin><row><a>1</a></row></jazmin>';
  assert.deepEqual(parseXml(marked).rows, [{ a: 1 }]);
  for (const blockSize of [1, 2, 3, 4, 1 << 20]) assert.equal([...readXmlRows(xmlFile(marked), { blockSize })].length, 1, `block ${blockSize}`);
  assert.deepEqual([...readXmlRows(xmlFile(''), { blockSize: 1 })], []);
  assert.deepEqual([...readXmlRows(xmlFile('\uFEFF'), { blockSize: 1 })], []);
});

test('a line end is read as XML reads it, however the bytes are cut; one written as a character reference is kept', () => {
  // CR LF and CR as written are a line feed, in text and in CDATA (XML 1.0, 2.11). A CR at the end of text and a LF
  // at the start of the CDATA after it are two line ends: they are not next to each other in the document.
  const text = '<jazmin>\r\n<row>\r<a>x\r\ny\rz\n\r\r\n</a><b><![CDATA[x\r\ny\rz]]></b><c>p\r<![CDATA[\nq]]>\r</c><d>&#13;\n&#xD;&#xA;\r&#10;</d>'
    + '<field name="one\r\ntwo\tthree\rfour\nfive">1</field><field name=\'kept&#13;&#10;&#9;\'>2</field></row>\r\n</jazmin>\r\n';
  const expected = { a: 'x\ny\nz\n\n\n', b: 'x\ny\nz', c: 'p\n\nq\n', d: '\r\n\r\n\n\n', 'one two three four five': '1', 'kept\r\n\t': '2' };
  assert.deepEqual([...open(fromXML(text, null, { inferTypes: false })).rows()], [expected]);
  assert.deepEqual(referenceParse(text, false).rows, [expected]);
  const file = xmlFile(text);
  for (const blockSize of [1, 2, 3, 5, 7, 1 << 20]) {
    const names = [];
    const rows = [...readXmlRows(file, { blockSize, names })].map((row) => xmlRecord(row, names.length));
    assert.deepEqual(rows.map((row) => Object.fromEntries(names.map((n, i) => [n, row[i]]))), [expected], `block ${blockSize}`);
  }
  assert.deepEqual([...open(importXMLFile(file, null, { columns: Object.keys(expected).map((name) => ({ name, type: 'string' })) })).rows()], [expected]);
});

test('an export writes a carriage return as a character reference, and in the name of a field a tab and a line feed too', async () => {
  const columns = [{ name: 'text', type: 'string' }, { name: 'a\tb\nc\rd', type: 'string', nullable: true }];
  const rows = [{ text: 'one\r\ntwo\rthree\nfour\tfive', 'a\tb\nc\rd': '\r' }, { text: 'no line end & <none>', 'a\tb\nc\rd': null }];
  const bytes = write(null, rows, { columns });
  const field = '<field name="a&#x9;b&#xA;c&#xD;d">';
  // The table: what any XML reader gives for this text is the values, carriage returns and all.
  const table = toXML(open(bytes));
  assert.equal(table, '<?xml version="1.0" encoding="UTF-8"?>\n<jazmin>\n'
    + `  <row><text>one&#xD;\ntwo&#xD;three\nfour\tfive</text>${field}&#xD;</field></row>\n`
    + '  <row><text>no line end &amp; &lt;none&gt;</text></row>\n</jazmin>\n');
  assert.equal(table.includes('\r'), false);
  assert.deepEqual([...open(fromXML(table, null, { inferTypes: false })).rows()], rows);
  assert.deepEqual([...open(importXMLFile(xmlFile(table), null, { columns })).rows()], rows);
  // An export shape: the same forms, in a value, in a literal and in a name.
  const shape = { rows: { $rows: { text: 'text', 'a\tb\nc\rd': 'a\tb\nc\rd' } }, note: { $value: 'x\ry' }, '\r': { $value: 1 } };
  const shaped = toXML(open(bytes), { shape });
  assert.equal(shaped.includes('\r'), false);
  assert.equal(comparableXml(shaped), '<export><rows><item><text>one\r\ntwo\rthree\nfour\tfive</text><field name="a\tb\nc\rd">\r</field></item>'
    + '<item><text>no line end &amp; &lt;none&gt;</text></item></rows><note>x\ry</note><field name="\r">1</field></export>');
  for (const written of ['<text>one&#xD;\ntwo&#xD;three\nfour\tfive</text>', `${field}&#xD;</field>`, '<note>x&#xD;y</note>', '<field name="&#xD;">1</field>']) {
    assert.ok(shaped.includes(written), `${written} in ${JSON.stringify(shaped)}`);
  }
  // The browser library writes the same text, of the table and of the shape.
  const browser = await JazminBrowser.open(bytes);
  assert.equal(await JazminBrowser.toXML(browser), table);
  assert.equal(await JazminBrowser.toXML(browser, { shape }), shaped);
});

test('every table of the XML vectors is written as recorded by the browser library too, and read again in blocks of any size', async () => {
  const vectors = JSON.parse(fs.readFileSync(new URL('../../spec/conformance/xml.json', import.meta.url), 'utf8'));
  for (const entry of vectors.writes) {
    const columns = entry.columns.map((name) => ({ name, type: 'string', nullable: true }));
    const bytes = write(null, entry.rows.map((row) => Object.fromEntries(entry.columns.map((n, i) => [n, row[i]]))), { columns });
    const xml = toXML(open(bytes));
    assert.equal(comparableXml(xml), entry.xml, entry.name);
    assert.equal(await JazminBrowser.toXML(await JazminBrowser.open(bytes)), xml, `${entry.name}: the browser library`);
    const file = xmlFile(xml);
    for (const blockSize of [1, 2, 3, 7, 1 << 20]) {
      const names = [];
      const read = [...readXmlRows(file, { blockSize, names })].map((row) => xmlRecord(row, names.length));
      assert.deepEqual(read.map((row) => entry.columns.map((n) => row[names.indexOf(n)] ?? null)), entry.rows, `${entry.name}, block ${blockSize}`);
    }
  }
  assert.ok(vectors.writes.length >= 8, `${vectors.writes.length} tables were written`);
});

test('every XML vector that works its columns out gives the same answer as text and as a file', () => {
  const vectors = JSON.parse(fs.readFileSync(new URL('../../spec/conformance/xml.json', import.meta.url), 'utf8'));
  let compared = 0;
  for (const entry of vectors.reads) {
    if (entry.columns && !('rows' in entry) && !entry.error) continue;
    if (entry.name.startsWith('columns given')) continue;
    const options = 'inferTypes' in entry ? { inferTypes: entry.inferTypes } : {};
    const out = tmp('out.jzm');
    const answer = (run) => {
      try {
        const reader = run();
        return { columns: reader.columns.map((c) => ({ name: c.name, type: c.type, nullable: c.nullable })), rows: reader.rowCount, written: toCSV(reader) };
      } catch (error) {
        assert.ok(error instanceof JazminValidationError, `${entry.name}: ${error}`);
        return entry.refused ? { refused: true } : { error: error.message };
      }
    };
    const expected = entry.refused ? { refused: true } : entry.error ? { error: entry.error } : { columns: entry.columns, rows: entry.rows, written: entry.written };
    assert.deepEqual(answer(() => open(fromXML(entry.xml, null, options))), expected, `${entry.name}, as text`);
    assert.deepEqual(answer(() => open(importXMLFile(xmlFile(entry.xml), out, options) ?? fs.readFileSync(out))), expected, `${entry.name}, as a file`);
    if (!('rows' in entry)) assert.equal(fs.existsSync(out), false, `${entry.name}: no file is left`);
    compared++;
  }
  assert.ok(compared >= 50, `${compared} vectors were read both ways`);
});
