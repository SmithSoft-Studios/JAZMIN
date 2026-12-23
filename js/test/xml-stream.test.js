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

// ---- the parser before streaming (1.1.0): the reference. It reads a whole text with regular expressions. Since
// 1.8.11 it holds the text to XML 1.0 as well (TASKS H-87), by rules that are written here again and not taken from
// the library. ----
const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" };
const notWellFormed = (what) => new Error(`XML is not well-formed (${what})`);
const noCharacter = () => notWellFormed('a character XML 1.0 has not');
/** Whether every character of the text is one XML 1.0 has (its production Char). */
function xmlCharacters(text) {
  for (const character of text) {
    const code = character.codePointAt(0);
    if (!(code === 0x9 || code === 0xA || code === 0xD || (code >= 0x20 && code <= 0xD7FF) || (code >= 0xE000 && code <= 0xFFFD) || code >= 0x10000)) return false;
  }
  return true;
}
/** Text with its references resolved: one after another, each an & to its ; with a name or a number between them. */
function referenceUnescape(text) {
  let out = '';
  let at = 0;
  for (let amp = text.indexOf('&'); amp >= 0; amp = text.indexOf('&', at)) {
    out += text.slice(at, amp);
    const end = text.indexOf(';', amp);
    const inside = end < 0 ? '' : text.slice(amp + 1, end);
    if (/^[A-Za-z_:][A-Za-z0-9_.:-]*$/.test(inside)) {
      if (!Object.hasOwn(ENTITIES, inside)) throw new Error(`Unknown XML entity &${inside};`);
      out += ENTITIES[inside];
    } else {
      const number = /^#x[0-9a-fA-F]+$/.test(inside) ? BigInt(`0x${inside.slice(2)}`) : /^#[0-9]+$/.test(inside) ? BigInt(inside.slice(1)) : null;
      if (number === null) throw notWellFormed('an & that does not begin a reference');
      if (number > 0x10FFFFn || !xmlCharacters(String.fromCodePoint(Number(number)))) throw notWellFormed(`a reference to a character XML 1.0 has not: &${inside};`);
      out += String.fromCodePoint(Number(number));
    }
    at = end + 1;
  }
  return out + text.slice(at);
}
/** The XML declaration (what stands between <? and ?>): version 1.0, then an encoding, then standalone, if given. */
function isDeclaration(inside) {
  const said = /^xml((?:[ \t\r\n]+[a-z]+[ \t\r\n]*=[ \t\r\n]*(?:"[^"]*"|'[^']*'))+)[ \t\r\n]*$/.exec(inside);
  if (!said) return false;
  const parts = [...said[1].matchAll(/([a-z]+)[ \t\r\n]*=[ \t\r\n]*(?:"([^"]*)"|'([^']*)')/g)].map((m) => [m[1], m[2] ?? m[3]]);
  const [version, ...more] = parts;
  if (version[0] !== 'version' || version[1] !== '1.0') return false;
  const order = more.map(([name]) => name).join(' ');
  if (!['', 'encoding', 'standalone', 'encoding standalone'].includes(order)) return false;
  return more.every(([name, value]) => (name === 'encoding' ? /^[A-Za-z][A-Za-z0-9._-]*$/.test(value) : value === 'yes' || value === 'no'));
}
const S = '[ \\t\\r\\n]'; // white space, as XML has it
// Since 1.8.11 (TASKS H-87): a tag is made of names that may have a colon and characters outside ASCII, so that the
// name that is not read can be said; a name that is read has neither. Of an attribute's name, xmlns: or xml: may stand
// before it.
const WIDE = '[A-Za-z_:\\u0080-\\uFFFF][A-Za-z0-9_.:\\u0080-\\uFFFF-]*';
const isRead = (name) => /^[A-Za-z_][A-Za-z0-9_.-]*$/.test(name);
const notRead = (name) => new Error(`XML name '${name}' is not read: a name has the letters A-Z and a-z, digits, '_', '.' and '-', and no prefix (a column of another name is <field name="...">)`);
const OWN_NAMES = { xml: 'http://www.w3.org/XML/1998/namespace', xmlns: 'http://www.w3.org/2000/xmlns/' };
/** What XML says of a namespace declaration and of xml:space: the fault of this attribute, or nothing. */
function ownAttributeFault(name, value) {
  const declared = /^xmlns(?::(.*))?$/.exec(name);
  if (declared) {
    const prefix = declared[1]; // undefined for the default namespace
    if (prefix !== undefined && value.length === 0) return `the namespace prefix ${prefix} declared as no name`;
    const taken = prefix === 'xmlns' || value === OWN_NAMES.xmlns || (prefix === 'xml' ? value !== OWN_NAMES.xml : value === OWN_NAMES.xml);
    return taken ? `the namespace declaration ${name}: the prefixes xml and xmlns and their names are XML's own` : null;
  }
  if (name !== 'xml:space') return null;
  const said = value.replace(/^[ \t\r\n]+/, '').replace(/[ \t\r\n]+$/, '');
  return said === 'default' || said === 'preserve' ? null : 'xml:space that says neither default nor preserve';
}
const TOKEN = new RegExp(`<!--([\\s\\S]*?)-->|<\\?([\\s\\S]*?)\\?>|(<!DOCTYPE)|<!\\[CDATA\\[([\\s\\S]*?)\\]\\]>`
  + `|<(\\/?)(${WIDE})((?:${S}+${WIDE}${S}*=${S}*(?:"[^"<]*"|'[^'<]*'))*)${S}*(\\/?)>|([^<]+)|(<)`, 'g');
const ATTRIBUTE = new RegExp(`${S}+(${WIDE})${S}*=${S}*(?:"([^"]*)"|'([^']*)')`, 'g');
const TARGET = new RegExp(`^${WIDE}(?=${S}|$)`);
function referenceParse(text, inferTypes = true) {
  const records = [];
  const names = [];
  const nameIndex = new Map();
  const open = []; // since 1.8.11: the elements that are open
  let depth = 0;
  let roots = 0;
  let record = null;
  let fieldName = null;
  let fieldText = '';
  let first = true; // since 1.8.11: only the first thing may be the XML declaration
  let match;
  if (!text.isWellFormed()) throw noCharacter(); // half a pair is no character
  TOKEN.lastIndex = text.startsWith('\uFEFF') ? 1 : 0; // a byte order mark is passed over
  for (; (match = TOKEN.exec(text)); first = false) {
    const [, comment, instruction, doctype, cdata, closing, tag, attrs, selfClosing, chars, stray] = match;
    if (stray) throw new Error('Malformed XML');
    // Since 1.8.11: a document type declaration is not read, and a comment and a processing instruction are XML.
    if (doctype) throw new Error('XML with a document type declaration (DOCTYPE) is not read');
    if (comment !== undefined) {
      if (!xmlCharacters(comment)) throw noCharacter();
      if (comment.includes('--') || comment.endsWith('-')) throw notWellFormed('-- in a comment');
      continue;
    }
    if (instruction !== undefined) {
      if (!xmlCharacters(instruction)) throw noCharacter();
      const target = TARGET.exec(instruction);
      if (!target) throw notWellFormed('a processing instruction with no name');
      if (!isRead(target[0])) throw notRead(target[0]); // since 1.8.11
      if (/^xml$/i.test(target[0]) && !(first && isDeclaration(instruction))) throw notWellFormed('an XML declaration that is not the first thing, or not of XML 1.0');
      continue;
    }
    if (cdata !== undefined) {
      if (!xmlCharacters(cdata)) throw noCharacter(); // since 1.8.11
      if (depth !== 3) throw new Error('Unexpected text in XML'); // since 1.8.11: CDATA is text whatever is in it
      fieldText += cdata.replace(/\r\n?/g, '\n'); // since 1.8.11: a line end as written is a line feed, as XML reads it
      continue;
    }
    if (chars !== undefined) {
      if (depth !== 3 && !/[^ \t\r\n]/.test(chars)) continue; // white space between elements
      // Since 1.8.11: text is XML's characters, has no ]]> in it, and its references are whole.
      if (!xmlCharacters(chars)) throw noCharacter();
      if (chars.includes(']]>')) throw notWellFormed(']]> in text');
      const read = referenceUnescape(chars.replace(/\r\n?/g, '\n')); // a line end written as a reference is kept
      if (depth !== 3) throw new Error('Unexpected text in XML');
      fieldText += read;
      continue;
    }
    // Since 1.8.11: the names of a tag are ones that are read, the element's first and then its attributes'.
    if (!isRead(tag)) throw notRead(tag);
    for (const [, name] of attrs.matchAll(ATTRIBUTE)) if (!isRead(name.replace(/^xml(?:ns)?:/, ''))) throw notRead(name);
    if (closing && (attrs || selfClosing)) throw new Error('Malformed XML'); // since 1.8.11: an end tag is a name and no more
    if (!closing) {
      depth++;
      if (depth === 1 && roots++ > 0) throw new Error('XML is not well-formed (more than one root element)'); // since 1.8.11
      if (depth === 2) record = new Map();
      // Since 1.8.11: every attribute is read (its value is XML, and it is there once), whatever its name. In an
      // attribute's value a tab and a line end as written are each a space.
      let named = null;
      const seen = [];
      for (const [, name, double, single] of attrs.matchAll(ATTRIBUTE)) {
        const written = double ?? single;
        if (!xmlCharacters(written)) throw noCharacter();
        const value = referenceUnescape(written.replace(/\r\n|[\t\r\n]/g, ' '));
        if (seen.includes(name)) throw notWellFormed(`the attribute ${name} twice`);
        seen.push(name);
        if (name === 'name') named = value;
        const fault = ownAttributeFault(name, value);
        if (fault) throw notWellFormed(fault);
      }
      if (depth === 3) {
        fieldName = tag === 'field' && named !== null ? named : tag;
        fieldText = '';
      }
      if (depth > 3) throw new Error('XML is nested deeper than root > row > field');
      if (!selfClosing) {
        open.push(tag);
        continue;
      }
    } else {
      // Since 1.8.11: an end tag ends the element that is open, by its name.
      if (open.length === 0) throw notWellFormed(`an end tag </${tag}> with no element open`);
      const due = open.pop();
      if (due !== tag) throw notWellFormed(`the end tag </${tag}> where </${due}> is due`);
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
  if (roots === 0) throw notWellFormed('no root element'); // since 1.8.11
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
const VALUES = [...FRAGMENTS.slice(8, 22), '\r', '\r\n', 'p\rq', '&#13;', '&#xD;&#xA;', '<![CDATA[p\r\nq\r]]>', ']]', ' > ', '&#x10FFFF;', '&#9;', '<!--c-d-->', '<?pi?>',
  '<![CDATA[&#0; & ]]]]><![CDATA[>]]>'];
// What is not XML (TASKS H-87): in a value, or between the elements. A document with one of these is refused.
const FAULTS = ['&', '& ', '&amp', '&#65', '&#;', '&#x;', '&#0;', '&#x1F;', '&#xD800;', '&#xFFFE;', '&#x110000;', '&#99999999999999999999;', '&constructor;', '&toString;', ']]>',
  '\x00', '\x01', '\x0B', '\uFFFE', '\uFFFF', '<![CDATA[\x01]]>', '<!-- a -- b -->', '<!--c--->', '<!--\x01-->', '<? x?>', '<?1 x?>', '<?pi \x01?>', '<?xml version="1.0"?>', '<?XML?>',
  '<!DOCTYPE j>', '<![cdata[x]]>'];
const FAULTY_TAGS = ['<c d="1" d="2">', '<c d="1" e="2" d="3"/>', '<c d="<">', "<c d='x<y'/>", '<c d="&bogus;">', '<c d="a & b"/>', '<c d="&#0;"/>', '<c d="\x01"/>', '<field name="a" name="b">',
  '<c\u00A0d="1">', '<c d="1"\u00A0/>', '<c\x0Cd="1"/>', '<c d="1"e="2"/>', '</c/>', '</c d="1">', '<c d="1" D="2"/>', '<c d="]]>"/>', '<field name="&lt;&#x10FFFF;" id="1">', '</C>'];

// Names (TASKS H-87): elements, attributes and processing instructions with a prefix or outside ASCII, which are not
// read, and the namespace declarations and attributes of XML's own, which are passed over when they are what XML says.
const NAMED = ['<p:a>1</p:a>', '<p:a/>', '<na\u00efve>1</na\u00efve>', '<\u65e5\u672c/>', '<a \u00e9="1">1</a>', '<a p:x="1">1</a>', '<a xsi:nil="true"/>', '<:a/>', '<a:/>', '<a:b:c/>', '<a :b="1"/>',
  '<?p:i x?>', '<?\u00e9 x?>', '<?xml:a?>', '</p:a>', '</na\u00efve>', '<a\u00a0b/>', '<field p:name="x">1</field>', '<xml:a/>', '<a XML:lang="en"/>', '<a xmlns:\u00e9="urn:x"/>', '<a xmlns:a:b="urn:x"/>',
  '<a xmlns:p="">1</a>', '<a xmlns:xmlns="urn:x"/>', '<a xmlns:xml="urn:x"/>', '<a xmlns:p="http://www.w3.org/XML/1998/namespace"/>', '<a xmlns="http://www.w3.org/2000/xmlns/"/>',
  '<a xmlns:p="&#104;ttp://www.w3.org/2000/xmlns/"/>', '<a xml:space="bogus">1</a>', '<a xml:space=""/>', '<a xml:space="\u00a0preserve"/>', '<a xmlns:p="urn:x" xmlns:p="urn:y"/>',
  '<a xmlns:p="urn:x">1</a>', '<a xmlns="urn:x" xmlns:q="urn:y"/>', '<a xmlns="">1</a>', '<a xml:lang="en">1</a>', '<a xml:space=" preserve&#10;"> </a>', '<a xml:space="default"/>',
  '<a xmlns:xml="http://www.w3.org/XML/1998/namespace">1</a>', '<a xml:id="i" xml:nonsense="1"/>', '<field xmlns:name="urn:x" name="n">1</field>', '<?xml-stylesheet x?>'];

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
      // Now and then the end tag of another element, or of another case.
      const end = rnd() < 0.03 ? pick(['b', 'A', 'row', 'jazmin']) : name;
      xml += rnd() < 0.15 ? `<${name}/>` : `<${name}>${pick(VALUES)}${rnd() < 0.3 ? pick(VALUES) : ''}${rnd() < 0.1 ? pick(VALUES) : ''}${rnd() < 0.04 ? pick(FAULTS) : ''}</${end}>`;
    }
    if (rnd() < 0.2) xml += pick(FRAGMENTS);
    if (rnd() < 0.06) xml += pick(FAULTY_TAGS);
    xml += '</row>';
    if (rnd() < 0.04) xml += pick(FAULTS);
  }
  if (rnd() < 0.3) xml += pick(FRAGMENTS);
  if (rnd() < 0.05) xml += pick(FAULTS);
  xml = rnd() < 0.9 ? `${xml}</jazmin>\n` : xml;
  // And what may not stand before or after the root.
  if (rnd() < 0.04) xml = pick([' ', '\n', '<!-- c -->', '&#32;', 'x', '<![CDATA[]]>']) + xml;
  if (rnd() < 0.04) xml += pick(['<?xml version="1.0"?>', '<!DOCTYPE j>', '&#32;', '<!-- c -->', '<?pi x?>', '</jazmin>', '<a/>']);
  // And now and then something with a name in it: in the first row, or where a row would be.
  if (rnd() < 0.2) {
    const named = pick(NAMED);
    xml = xml.includes('<row>') ? xml.replace('<row>', () => `<row>${named}`) : xml.replace('<jazmin>', () => `<jazmin>${named}`);
  }
  return xml;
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
  const counts = { read: 0 };
  for (let seed = 1; seed <= 8000; seed++) {
    const rnd = random(seed);
    const text = randomXml(rnd);
    const expected = outcome(() => referenceParse(text));
    assert.deepEqual(outcome(() => parseXml(text)), expected, `seed ${seed}: ${JSON.stringify(text)}`);
    assert.deepEqual(outcome(() => parseInPieces(text, rnd, 6)), expected, `seed ${seed} in pieces: ${JSON.stringify(text)}`);
    const kind = expected.error ? expected.error.replace(/: &.*|<\/.*|'.*| [a-z:]+ twice.*|(?<=the namespace (?:prefix|declaration)) .*/, '') : 'read';
    counts[kind] = (counts[kind] ?? 0) + 1;
  }
  // The documents are of every kind: many that are read, and each way of not being XML that the parser knows.
  assert.ok(counts.read >= 2000, `${counts.read} documents were read`);
  for (const kind of ['Malformed XML', 'Unexpected text in XML', 'XML is nested deeper than root > row > field', 'XML is not well-formed (unclosed elements)',
    'XML is not well-formed (more than one root element)', 'XML with a document type declaration (DOCTYPE) is not read', 'Unknown XML entity &bogus;',
    'XML is not well-formed (an & that does not begin a reference)', 'XML is not well-formed (a reference to a character XML 1.0 has not', 'XML is not well-formed (a character XML 1.0 has not)',
    'XML is not well-formed (]]> in text)', 'XML is not well-formed (-- in a comment)', 'XML is not well-formed (a processing instruction with no name)',
    'XML is not well-formed (an XML declaration that is not the first thing, or not of XML 1.0)', 'XML is not well-formed (the attribute', 'XML is not well-formed (the end tag ',
    'XML is not well-formed (an end tag ', 'XML name ', 'XML is not well-formed (the namespace prefix', 'XML is not well-formed (the namespace declaration',
    'XML is not well-formed (xml:space that says neither default nor preserve)']) {
    assert.ok(counts[kind] >= 5, `${counts[kind] ?? 0} documents were refused for: ${kind} (${JSON.stringify(counts)})`);
  }
  assert.ok(counts['XML name '] >= 300, `${counts['XML name ']} documents were refused for a name that is not read`);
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
  // A file of no characters, or of a byte order mark alone, is no document: it has no root element.
  assert.throws(() => [...readXmlRows(xmlFile(''), { blockSize: 1 })], refused('XML is not well-formed (no root element)'));
  assert.throws(() => [...readXmlRows(xmlFile('\uFEFF'), { blockSize: 1 })], refused('XML is not well-formed (no root element)'));
});

// ---- text that is not XML 1.0 is refused (TASKS H-87, spec 10.3) ----
test('each fault of XML is refused in words of its own, as text and as a file read in blocks of any size', () => {
  const one = (fields) => `<jazmin><row>${fields}</row></jazmin>`;
  const nameNotRead = (name) => `XML name '${name}' is not read: a name has the letters A-Z and a-z, digits, '_', '.' and '-', and no prefix (a column of another name is <field name="...">)`;
  const ownName = (attribute) => `XML is not well-formed (the namespace declaration ${attribute}: the prefixes xml and xmlns and their names are XML's own)`;
  const xmlSpace = 'XML is not well-formed (xml:space that says neither default nor preserve)';
  const row = one('<a>1</a>');
  const noReference = 'XML is not well-formed (an & that does not begin a reference)';
  const noCharacter = 'XML is not well-formed (a character XML 1.0 has not)';
  const declaration = 'XML is not well-formed (an XML declaration that is not the first thing, or not of XML 1.0)';
  for (const [xml, message] of [
    [one('<a>x & y</a>'), noReference], [one('<a>x&amp y</a>'), noReference], [one('<a>&#65</a>'), noReference], [one('<a>&#;</a>'), noReference], [one('<a>x&</a>'), noReference],
    [one('<a k="a & b">1</a>'), noReference], [`&#32;${row}`, 'Unexpected text in XML'], [`${row}&#32;`, 'Unexpected text in XML'],
    // A character reference is digits to its end, and of the base it says: neither &#65a; nor &#x41g; is an A.
    [one('<a>&#65a;</a>'), noReference], [one('<a>&#x41g;</a>'), noReference], [one('<a>&#65 ;</a>'), noReference], [one('<a>&#X41;</a>'), noReference], [one('<a>&#-65;</a>'), noReference],
    [one('<a>&nbsp;</a>'), 'Unknown XML entity &nbsp;'], [one('<a>&AMP;</a>'), 'Unknown XML entity &AMP;'],
    // An entity is one of the five by its name, and never a member that every object has.
    [one('<a>&constructor;</a>'), 'Unknown XML entity &constructor;'], [one('<a>&toString;</a>'), 'Unknown XML entity &toString;'],
    [one('<a>&__proto__;</a>'), 'Unknown XML entity &__proto__;'], [one('<field name="&hasOwnProperty;">1</field>'), 'Unknown XML entity &hasOwnProperty;'],
    [one('<a>&#0;</a>'), 'XML is not well-formed (a reference to a character XML 1.0 has not: &#0;)'],
    [one('<a>&#x1F;</a>'), 'XML is not well-formed (a reference to a character XML 1.0 has not: &#x1F;)'],
    [one('<a>&#xD800;</a>'), 'XML is not well-formed (a reference to a character XML 1.0 has not: &#xD800;)'],
    [one('<a>&#xFFFE;</a>'), 'XML is not well-formed (a reference to a character XML 1.0 has not: &#xFFFE;)'],
    // Past the last character there is: this was a RangeError, which is no error of the library.
    [one('<a>&#x110000;</a>'), 'XML is not well-formed (a reference to a character XML 1.0 has not: &#x110000;)'],
    [one('<a>&#99999999999999999999;</a>'), 'XML is not well-formed (a reference to a character XML 1.0 has not: &#99999999999999999999;)'],
    [one('<field name="a&#0;b">1</field>'), 'XML is not well-formed (a reference to a character XML 1.0 has not: &#0;)'],
    [one('<a>x\x00y</a>'), noCharacter], [one('<a>x\x01y</a>'), noCharacter], [one('<a>x\uFFFEy</a>'), noCharacter], [one('<a><![CDATA[\x0B]]></a>'), noCharacter],
    [one('<a>x\x08y</a>'), noCharacter], [one('<a>x\x0Ey</a>'), noCharacter], [one('<a>x\x1Fy</a>'), noCharacter], [one('<a k="\x1F">1</a>'), noCharacter], [one('<field name="a\uFFFEb">1</field>'), noCharacter],
    [one('<field name="a\x01b">1</field>'), noCharacter], [one('<a k="\uFFFF">1</a>'), noCharacter], [`<!--\x01-->${row}`, noCharacter], [`<?pi \x01?>${row}`, noCharacter],
    [one('<a>x]]>y</a>'), 'XML is not well-formed (]]> in text)'],
    [`<!-- a -- b -->${row}`, 'XML is not well-formed (-- in a comment)'], [one('<a>1<!--c---></a>'), 'XML is not well-formed (-- in a comment)'],
    [`<? x?>${row}`, 'XML is not well-formed (a processing instruction with no name)'], [`<?1pi x?>${row}`, 'XML is not well-formed (a processing instruction with no name)'],
    [one('<a x="1" x="2">1</a>'), 'XML is not well-formed (the attribute x twice)'], [one('<field name="a" name="b">1</field>'), 'XML is not well-formed (the attribute name twice)'],
    ['<jazmin a="1" b="2" a="1"><row><a>1</a></row></jazmin>', 'XML is not well-formed (the attribute a twice)'],
    [one('<a x="1" y="2" y="3">1</a>'), 'XML is not well-formed (the attribute y twice)'], [one('<a x="1" y="2" z="3" w="4" z="5">1</a>'), 'XML is not well-formed (the attribute z twice)'],
    [one('<a>1</ab>'), 'XML is not well-formed (the end tag </ab> where </a> is due)'], [one('<ab>1</a>'), 'XML is not well-formed (the end tag </a> where </ab> is due)'],
    ['<jazmin><row><a>1</a></row><rows><a>2</a></row></jazmin>', 'XML is not well-formed (the end tag </row> where </rows> is due)'],
    [one('<a>1</b>'), 'XML is not well-formed (the end tag </b> where </a> is due)'], [one('<a>1</A>'), 'XML is not well-formed (the end tag </A> where </a> is due)'],
    ['<jazmin><row><a>1</a></line></jazmin>', 'XML is not well-formed (the end tag </line> where </row> is due)'],
    ['<jazmin><row><a>1</a></row></data>', 'XML is not well-formed (the end tag </data> where </jazmin> is due)'],
    [`${row}</jazmin>`, 'XML is not well-formed (an end tag </jazmin> with no element open)'], ['</jazmin>', 'XML is not well-formed (an end tag </jazmin> with no element open)'],
    [`<?xml version="1.1"?>${row}`, declaration], [`<?xml version="1.00"?>${row}`, declaration], [`<?xml encoding="UTF-8"?>${row}`, declaration], [`<?xml?>${row}`, declaration],
    [`<?xml version='1.1'?>${row}`, declaration], [`<?xml version='1.00'?>${row}`, declaration], [`<?xml version='1.0' encoding='8859'?>${row}`, declaration], [`<?xml version='1.0' standalone='maybe'?>${row}`, declaration],
    [`<?xml version="1.0' ?>${row}`, declaration], [`<?xml version="1.0" encoding="utf-8\n"?>${row}`, declaration],
    [`<?xml version="1.0" encoding=""?>${row}`, declaration], [`<?xml version="1.0" standalone="maybe"?>${row}`, declaration], [`<?xml\u00A0version="1.0"?>${row}`, 'XML is not well-formed (a processing instruction with no name)'],
    [` <?xml version="1.0"?>${row}`, declaration], [`\n<?xml version="1.0"?>${row}`, declaration], [`<!-- c --><?xml version="1.0"?>${row}`, declaration],
    [`<?xml version="1.0"?><?xml version="1.0"?>${row}`, declaration], [`${row}<?xml version="1.0"?>`, declaration], [`<?XML version="1.0"?>${row}`, declaration],
    [`<!DOCTYPE jazmin>${row}`, 'XML with a document type declaration (DOCTYPE) is not read'], ['<jazmin><!DOCTYPE jazmin><row><a>1</a></row></jazmin>', 'XML with a document type declaration (DOCTYPE) is not read'],
    [`<!DOCTYPE jazmin [<!ENTITY e SYSTEM "file:///etc/passwd">]>${one('<a>&e;</a>')}`, 'XML with a document type declaration (DOCTYPE) is not read'], [`${row}<!DOCTYPE`, 'XML with a document type declaration (DOCTYPE) is not read'],
    ['', 'XML is not well-formed (no root element)'], [' \n', 'XML is not well-formed (no root element)'], ['<!-- c -->', 'XML is not well-formed (no root element)'],
    ['<?xml version="1.0"?>', 'XML is not well-formed (no root element)'], ['\uFEFF', 'XML is not well-formed (no root element)'],
    [one('<a b="x<y">1</a>'), 'Malformed XML'], [one("<a b='x<y'>1</a>"), 'Malformed XML'], [one('<a>1</a/>'), 'Malformed XML'], [one('<a>1</a b="1">'), 'Malformed XML'],
    [one('<a\u00A0b="1">1</a>'), 'Malformed XML'], [one('<a b="1"\u2028c="2">1</a>'), 'Malformed XML'], [one('<a\x0Cb="1">1</a>'), 'Malformed XML'], [one('<a 1b="x">1</a>'), 'Malformed XML'],
    // A name that is not read (TASKS H-87): with a prefix, or with a character outside ASCII; of an element, of an
    // attribute, of a processing instruction. The first such name of a tag is the one that is said.
    [one('<p:a>1</p:a>'), nameNotRead('p:a')], ['<jazmin xmlns:p="urn:x"><row><p:a>1</p:a></row></jazmin>', nameNotRead('p:a')], [one('<p:a/>'), nameNotRead('p:a')], [one('<a>1</p:a>'), nameNotRead('p:a')],
    ['<p:jazmin><row><a>1</a></row></p:jazmin>', nameNotRead('p:jazmin')], ['<jazmin><p:row><a>1</a></p:row></jazmin>', nameNotRead('p:row')], ['<jazmin><p:row/></jazmin>', nameNotRead('p:row')],
    [one('<a>1</a><p:field name="x">2</p:field>'), nameNotRead('p:field')], [one('<xml:a>1</xml:a>'), nameNotRead('xml:a')], [one('<:a/>'), nameNotRead(':a')], [one('<a:/>'), nameNotRead('a:')],
    [one('<a:b:c/>'), nameNotRead('a:b:c')], [one('<a>1</a><b>2</b><c:d>3</c:d>'), nameNotRead('c:d')],
    [one('<na\u00efve>1</na\u00efve>'), nameNotRead('na\u00efve')], [one('<\u65e5\u672c/>'), nameNotRead('\u65e5\u672c')], [one('<a\u00e9>1</a\u00e9>'), nameNotRead('a\u00e9')],
    ['<d\u00e4ta><row><a>1</a></row></d\u00e4ta>', nameNotRead('d\u00e4ta')], ['<jazmin><r\u00e5d><a>1</a></r\u00e5d></jazmin>', nameNotRead('r\u00e5d')], [one('<\u{1F600}/>'), nameNotRead('\u{1F600}')],
    [one('<a\u00a0b/>'), nameNotRead('a\u00a0b')], [one('<a\u2028b>1</a\u2028b>'), nameNotRead('a\u2028b')],
    ['<jazmin><row><field name="na\u00efve">1</field></row><row><na\u00efve>2</na\u00efve></row></jazmin>', nameNotRead('na\u00efve')],
    [one('<a p:x="1">1</a>'), nameNotRead('p:x')], [one('<a xsi:nil="true"/>'), nameNotRead('xsi:nil')], [one('<field p:name="x">1</field>'), nameNotRead('p:name')],
    [one('<field name="x" p:name="y">1</field>'), nameNotRead('p:name')], ['<jazmin p:n="1"><row><a>1</a></row></jazmin>', nameNotRead('p:n')], ['<jazmin><row p:n="1"><a>1</a></row></jazmin>', nameNotRead('p:n')],
    [one('<a \u00e9="1">1</a>'), nameNotRead('\u00e9')], [one('<a b="1" c\u00e9="2">1</a>'), nameNotRead('c\u00e9')], [one('<a :b="1"/>'), nameNotRead(':b')], [one('<a b:="1"/>'), nameNotRead('b:')],
    [one('<a XML:lang="en">1</a>'), nameNotRead('XML:lang')], [one('<a XMLNS:p="urn:x">1</a>'), nameNotRead('XMLNS:p')], [one('<a xmlns:a:b="urn:x">1</a>'), nameNotRead('xmlns:a:b')],
    [one('<a xmlns:\u00e9="urn:x">1</a>'), nameNotRead('xmlns:\u00e9')], [one('<a xml:\u00e9="1">1</a>'), nameNotRead('xml:\u00e9')], [one('<a xml:a:b="1">1</a>'), nameNotRead('xml:a:b')],
    [one('<a xml:xmlns:p="1">1</a>'), nameNotRead('xml:xmlns:p')], [one('<a xmlns:xml:space="preserve">1</a>'), nameNotRead('xmlns:xml:space')],
    // The name is said before what else is wrong with the tag; a tag that is no tag at all stays that.
    [one('<p:a b="1" b="2">1</p:a>'), nameNotRead('p:a')], [one('<a b="&bogus;" p:c="1">1</a>'), nameNotRead('p:c')], [one('<a>1</p:a b="1">'), nameNotRead('p:a')], [one('<p:a b="<">1</p:a>'), 'Malformed XML'],
    // A name is looked for in the tag and not in the values of its attributes.
    [one('<a b="\u00e9:x" c=\'q:r \u00e9\' p:d="1">1</a>'), nameNotRead('p:d')], [one('<a b="p:c = \'x\'" \u00e9="1">1</a>'), nameNotRead('\u00e9')],
    [one('<a>1</a><?p:i x?>'), nameNotRead('p:i')], [`<?\u00e9?>${row}`, nameNotRead('\u00e9')], [`${row}<?na\u00efve x?>`, nameNotRead('na\u00efve')], [one('<a>1<?a\u00e9?>2</a>'), nameNotRead('a\u00e9')],
    [`<?xml:a?>${row}`, nameNotRead('xml:a')], [`<?:?>${row}`, nameNotRead(':')], [`<?xml version="1.0"?><?p:xml version="1.0"?>${row}`, nameNotRead('p:xml')],
    // What XML says of its own names holds: a namespace declaration, and xml:space.
    [one('<a xmlns:p="">1</a>'), 'XML is not well-formed (the namespace prefix p declared as no name)'], [one('<a xmlns:xml="">1</a>'), 'XML is not well-formed (the namespace prefix xml declared as no name)'],
    [one("<a xmlns:p=''>1</a>"), 'XML is not well-formed (the namespace prefix p declared as no name)'],
    [one('<a xmlns:xmlns="urn:x">1</a>'), ownName('xmlns:xmlns')], [one('<a xmlns:xmlns="http://www.w3.org/2000/xmlns/">1</a>'), ownName('xmlns:xmlns')], [one('<a xmlns:xml="urn:x">1</a>'), ownName('xmlns:xml')],
    [one('<a xmlns:xml="http://www.w3.org/2000/xmlns/">1</a>'), ownName('xmlns:xml')], [one('<a xmlns:p="http://www.w3.org/XML/1998/namespace">1</a>'), ownName('xmlns:p')],
    [one('<a xmlns="http://www.w3.org/XML/1998/namespace">1</a>'), ownName('xmlns')], [one('<a xmlns:p="http://www.w3.org/2000/xmlns/">1</a>'), ownName('xmlns:p')],
    [one('<a xmlns="http://www.w3.org/2000/xmlns/">1</a>'), ownName('xmlns')], [one('<a xmlns:p="&#104;ttp://www.w3.org/2000/xmlns/">1</a>'), ownName('xmlns:p')],
    ['<jazmin xmlns:q="http://www.w3.org/XML/1998/namespace"><row><a>1</a></row></jazmin>', ownName('xmlns:q')], [one('<a b="1" c="2" xmlns:xmlns="urn:x">1</a>'), ownName('xmlns:xmlns')],
    [one('<a xml:space="bogus">1</a>'), xmlSpace], [one('<a xml:space="">1</a>'), xmlSpace], [one('<a xml:space="PRESERVE">1</a>'), xmlSpace], [one('<a xml:space="\u00a0preserve">1</a>'), xmlSpace],
    [one('<a xml:space="default preserve">1</a>'), xmlSpace], [one('<a xml:space="preserve&#160;">1</a>'), xmlSpace], [one('<a xml:space="p reserve">1</a>'), xmlSpace], ['<jazmin xml:space="keep"/>', xmlSpace],
    [one('<a xml:space="preserv">1</a>'), xmlSpace], [one('<a xml:space="xdefault">1</a>'), xmlSpace], [one('<a xml:space="\u2003default">1</a>'), xmlSpace], [one('<a xml:space="default\u0085">1</a>'), xmlSpace],
    [one('<a xml:lang="en" xml:lang="fr">1</a>'), 'XML is not well-formed (the attribute xml:lang twice)'], [one('<a xmlns:p="urn:x" xmlns:p="urn:x">1</a>'), 'XML is not well-formed (the attribute xmlns:p twice)'],
  ]) {
    assert.throws(() => parseXml(xml), refused(message), JSON.stringify(xml));
    assert.throws(() => referenceParse(xml), { message }, `${JSON.stringify(xml)}: the reference`);
    const out = tmp('out.jzm');
    assert.throws(() => importXMLFile(xmlFile(xml), out), refused(message), `${JSON.stringify(xml)}, as a file`);
    assert.equal(fs.existsSync(out), false, 'no file is left of text that was refused');
    for (const blockSize of [1, 2, 3, 7]) assert.throws(() => [...readXmlRows(xmlFile(xml), { blockSize })], refused(message), `${JSON.stringify(xml)}, block ${blockSize}`);
  }
  // Half a surrogate pair in a string is no character: as bytes it would be read as U+FFFD, another character.
  for (const half of ['x\uD83Dy', 'x\uDC4By', '\uD83D']) {
    assert.throws(() => parseXml(one(`<a>${half}</a>`)), refused(noCharacter));
    assert.throws(() => fromXML(one(`<a>${half}</a>`), null), refused(noCharacter));
  }
  assert.deepEqual(parseXml(one('<a>\uD83D\uDC4B</a>')).rows, [{ a: '\uD83D\uDC4B' }]);
});

test('every text of the XML vectors that is not XML is refused in the same words wherever its bytes are cut', () => {
  const vectors = JSON.parse(fs.readFileSync(new URL('../../spec/conformance/xml.json', import.meta.url), 'utf8'));
  // And every text with a name that is not read (TASKS H-87), which both libraries refuse in the same words.
  const faults = vectors.reads.filter((entry) => entry.refused || entry.error?.startsWith('XML name '));
  let cuts = 0;
  for (const { name, xml } of faults) {
    const whole = outcome(() => parseXml(xml));
    assert.ok(whole.error, `${name} is refused`);
    assert.deepEqual(outcome(() => referenceParse(xml)), whole, `${name}: the reference`);
    const bytes = Buffer.from(xml, 'utf8');
    const inBlocks = (blocks) => outcome(() => {
      const parser = new XmlRowParser();
      for (const block of blocks) parser.push(block);
      return parser.push(Buffer.alloc(0), true).length;
    });
    // Two blocks, cut at every byte; and three, of which the middle one is a single byte.
    for (let cut = 0; cut <= bytes.length; cut++, cuts++) {
      assert.deepEqual(inBlocks([bytes.subarray(0, cut), bytes.subarray(cut)]), whole, `${name}, cut at ${cut}`);
      if (cut < bytes.length) assert.deepEqual(inBlocks([bytes.subarray(0, cut), bytes.subarray(cut, cut + 1), bytes.subarray(cut + 1)]), whole, `${name}, a byte alone at ${cut}`);
    }
    assert.deepEqual(inBlocks(Array.from(bytes, (_, i) => bytes.subarray(i, i + 1))), whole, `${name}, a byte at a time`);
  }
  assert.ok(faults.length >= 270 && cuts >= 13000, `${faults.length} texts, cut ${cuts} times`);
  assert.ok(faults.filter((entry) => entry.error).length >= 75, 'the texts with a name that is not read');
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

// ---- a token longer than a block (TASKS H-91) ----

/** The bytes Buffer.concat copied while `run` ran: what the parser copies of a token that is not at its end yet. */
function copiedBy(run) {
  const concat = Buffer.concat;
  let copied = 0;
  Buffer.concat = (...args) => {
    const joined = concat.apply(Buffer, args);
    copied += joined.length;
    return joined;
  };
  try {
    run();
  } finally {
    Buffer.concat = concat;
  }
  return copied;
}

test('a token longer than a block is looked at again when it has doubled, and not at every block', () => {
  const block = Buffer.alloc(1024, 'x');
  const blocks = 2000;
  const length = blocks * block.length;
  // A value of 2000 blocks is read whole. Its bytes were copied at every block: a thousand times over.
  const rows = [];
  const forValue = copiedBy(() => {
    const parser = new XmlRowParser();
    rows.push(...parser.push(Buffer.from('<jazmin><row><a>')));
    for (let i = 0; i < blocks; i++) rows.push(...parser.push(block));
    rows.push(...parser.push(Buffer.from('</a></row></jazmin>'), true));
  });
  assert.equal(rows.length, 1);
  assert.equal(rows[0].get(0), 'x'.repeat(length));
  assert.ok(forValue <= 5 * length, `${forValue} bytes copied for a value of ${length}`);
  // A tag, a comment, a processing instruction and a CDATA section with no end: refused at the end, with as little copied.
  for (const start of ['<jazmin><row a="', '<jazmin><!-- ', '<jazmin><?pi ', '<jazmin><row><a><![CDATA[']) {
    const copied = copiedBy(() => {
      const parser = new XmlRowParser();
      parser.push(Buffer.from(start));
      for (let i = 0; i < blocks; i++) assert.deepEqual(parser.push(block), []);
      assert.throws(() => parser.push(Buffer.alloc(0), true), refused('Malformed XML'));
    });
    assert.ok(copied <= 5 * length, `${JSON.stringify(start)}: ${copied} bytes copied for a token of ${length}`);
  }
});

test('rows before and after a long value are the same rows, in blocks of any size', () => {
  const long = `${'p&amp;q '.repeat(700)}<![CDATA[${'<y>'.repeat(300)}]]>${'é日本 '.repeat(200)}`;
  const xml = `<?xml version="1.0"?>\n<jazmin>\n<row><a>1</a><b>x</b></row>\n<row><a>2</a><field name="long one">${long}</field><b>y</b></row>\n`
    + `<!-- ${'c '.repeat(900)}-->\n<row long="${'v'.repeat(1500)}"><b>z</b><a>3</a></row>\n`
    + `${Array.from({ length: 600 }, (_, n) => `<row><a>${n + 4}</a></row>\n`).join('')}</jazmin>\n`;
  const bytes = Buffer.from(xml, 'utf8');
  const atOnce = new XmlRowParser();
  const whole = atOnce.push(bytes, true).map((row) => [...row]);
  assert.deepEqual(atOnce.names, ['a', 'b', 'long one']);
  assert.equal(whole.length, 603);
  assert.deepEqual(whole.slice(0, 4).map((row) => row.map(([at]) => at)), [[0, 1], [0, 2, 1], [1, 0], [0]]);
  assert.equal(whole[1][1][1], `${'p&q '.repeat(700)}${'<y>'.repeat(300)}${'é日本 '.repeat(200)}`);
  for (const size of [1, 2, 3, 7, 64, 100, 1000, 4096, bytes.length]) {
    const parser = new XmlRowParser();
    const rows = [];
    // The block is used again for the next bytes, as a file's is: the parser keeps none of it.
    const block = Buffer.alloc(size);
    for (let at = 0; at < bytes.length; at += size) {
      const read = bytes.copy(block, 0, at, Math.min(at + size, bytes.length));
      rows.push(...parser.push(block.subarray(0, read)));
      block.fill(0x21);
    }
    // Every row is out before the end is said. A long token is looked at again when as many bytes more have come as
    // it had, so what follows it is kept back for that long and no longer: here far more bytes follow.
    assert.equal(rows.length, 603, `blocks of ${size}: the rows that were read before the end`);
    rows.push(...parser.push(Buffer.alloc(0), true));
    assert.deepEqual(rows.map((row) => [...row]), whole, `blocks of ${size}`);
    assert.deepEqual(parser.names, atOnce.names, `blocks of ${size}`);
  }
  // And a document that is cut off inside the long value is refused, in blocks of any size.
  const cut = bytes.subarray(0, bytes.indexOf('<![CDATA[') + 400);
  for (const size of [1, 7, 100, 1000]) {
    const parser = new XmlRowParser();
    for (let at = 0; at < cut.length; at += size) parser.push(Buffer.from(cut.subarray(at, at + size)));
    assert.throws(() => parser.push(Buffer.alloc(0), true), refused('Malformed XML'), `blocks of ${size}`);
  }
});

// ---- a table XML cannot hold (TASKS H-87 point 5): the .NET library gives the same error, in the same words ----

test('toXML says what is wrong when a value or a name has a character XML has not, and a name with a line feed is a field', () => {
  const tableOf = (columns, row) => {
    const file = tmp('table.jzm');
    write(file, [row], { columns });
    return open(file);
  };
  const message = 'Value contains characters that XML 1.0 cannot represent';
  for (const text of ['a\u0001b', '\u0000', 'a\u0008', 'a\u000Bb', '\u000C', '\u000Eb', 'a\u001F', '\uFFFE', 'a\uFFFFb']) {
    assert.throws(() => toXML(tableOf([{ name: 'v', type: 'string' }], { v: text })), refused(message), JSON.stringify(text));
    assert.throws(() => toXML(tableOf([{ name: text, type: 'string' }], { [text]: 'x' })), refused(message), `a column named ${JSON.stringify(text)}`);
  }
  // Every character XML has is written, and comes back: the ones beside those that are refused, too.
  const kept = 'tab\there\nline\rreturn \u0020\u007F\u0085\u2028\uD7FF\uE000\uFFFD \uD83D\uDC4B\uDBFF\uDFFF';
  const columns = [{ name: 'v', type: 'string' }, { name: kept, type: 'string' }];
  assert.deepEqual(parseXml(toXML(tableOf(columns, { v: kept, [kept]: 'x' })), { inferTypes: false }).rows, [{ v: kept, [kept]: 'x' }]);
  // A name that ends with a line feed is no XML name.
  const xml = toXML(tableOf([{ name: 'a\n', type: 'string' }, { name: 'b', type: 'string' }], { 'a\n': '1', b: '2' }));
  assert.ok(xml.includes('<field name="a&#xA;">1</field>') && xml.includes('<b>2</b>'), xml);
  assert.deepEqual(parseXml(xml, { inferTypes: false }).rows, [{ 'a\n': '1', b: '2' }]);
});
