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
import { NOT_UTF8, OTHER_ENCODINGS, UTF8, bytes, inEncoding } from './utf8-bytes.mjs';
import { REFUSED, TAKEN } from './value-texts.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const target = path.resolve(here, '../../spec/conformance/xml.json');

const doc = (rows) => `<jazmin>${rows}</jazmin>`;
const one = (fields) => doc(`<row>${fields}</row>`);
const column = (type, name = 'v') => [{ name, type, nullable: true }];
const ID_NAME = [{ name: 'id', type: 'int', nullable: true }, { name: 'name', type: 'string', nullable: true }];
const value = (text) => one(`<a>${text}</a>`);
const NOT_XML = { wellFormed: false };

// Each case: XML text, and how it is read. `columns` given: each element names one of them and its text is read as
// the column's type (the library does that for a file, importXMLFile, so those cases are read from one). `wellFormed:
// false`: text that is not well-formed XML, or that has a document type declaration, which every library refuses in
// the words of its own parser.
const READS = [
  // The shape: a root, a row for each of its elements, a column for each element of a row.
  ['plain', '<?xml version="1.0" encoding="UTF-8"?>\n<jazmin>\n  <row><id>1</id><name>Ann</name><score>2.5</score><active>true</active></row>\n  <row><id>2</id><name>Bob</name><score>-3</score><active>FALSE</active></row>\n</jazmin>\n'],
  ['a column whose name is no XML name is a field with its name', one('<id>1</id><field name="first name">Bob</field><field name=\'x y\'>2</field>')],
  ['the name of a field is read with its entities', one('<field name="a&amp;b &#65;&#x42;">1</field>')],
  ['a field with no name is the column field', one('<field>Bob</field>')],
  ['another attribute of a field, and attributes of the root and the rows, are not looked at', '<jazmin version="1"><row n="1"><a type="int">x</a><field kind="k" name="b">y</field></row></jazmin>'],
  ['a name on an element that is not a field is not its column', one('<a name="x">1</a><item name="y">2</item><Field name="z">3</Field><fields name="w">4</fields>')],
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
  // Not well-formed, and read by the JavaScript library up to 1.8.10 (TASKS H-87): as other text than the document
  // says, or as if the fault were not there. References first: an & begins one, which ends with a ; and names one of
  // the five entities or a character XML has.
  ['not well-formed: an & that begins no reference', value('x & y'), NOT_XML],
  ['not well-formed: an & at the end of a value', value('x&'), NOT_XML],
  ['not well-formed: an entity with no ;', value('x&amp y'), NOT_XML],
  ['not well-formed: a character reference with no ;', value('&#65'), NOT_XML],
  ['not well-formed: a character reference with no digits', value('&#;'), NOT_XML],
  ['not well-formed: a character reference in hexadecimal with no digits', value('&#x;'), NOT_XML],
  ['not well-formed: a character reference with X for x', value('&#X41;'), NOT_XML],
  ['not well-formed: a space in a reference', value('& amp;'), NOT_XML],
  ['not well-formed: an entity in other case than its own', value('&AMP;'), NOT_XML],
  ['not well-formed: an entity named as every object has a member', value('x&constructor;y'), NOT_XML],
  ['not well-formed: an entity named toString', value('&toString;'), NOT_XML],
  ['not well-formed: an entity named __proto__', value('&__proto__;'), NOT_XML],
  ['not well-formed: an entity that is not one, in the name of a field', one('<field name="a&constructor;b">1</field>'), NOT_XML],
  ['not well-formed: an entity that is not one, in an attribute that is not looked at', one('<a kind="&bogus;">1</a>'), NOT_XML],
  ['not well-formed: an & that begins no reference, in an attribute of the root', '<jazmin kind="a & b"><row><a>1</a></row></jazmin>', NOT_XML],
  ['not well-formed: a reference to the character 0', value('x&#0;y'), NOT_XML],
  ['not well-formed: a reference to a control character', value('&#1;'), NOT_XML],
  ['not well-formed: a reference to a control character, in hexadecimal', value('&#x1F;'), NOT_XML],
  ['not well-formed: a reference to U+FFFE', value('&#xFFFE;'), NOT_XML],
  ['not well-formed: a reference to U+FFFF', value('&#xFFFF;'), NOT_XML],
  ['not well-formed: a reference to half a pair', value('&#xD800;'), NOT_XML],
  ['not well-formed: a reference to the second half of a pair', value('&#xDFFF;'), NOT_XML],
  ['not well-formed: a reference past U+10FFFF', value('&#x110000;'), NOT_XML],
  ['not well-formed: a reference of very many digits', value('&#99999999999999999999;'), NOT_XML],
  ['not well-formed: a letter after the digits of a reference', value('&#65a;'), NOT_XML],
  ['not well-formed: a letter that is no digit in a hexadecimal reference', value('&#x41g;'), NOT_XML],
  ['not well-formed: a space before the ; of a reference', value('&#65 ;'), NOT_XML],
  ['not well-formed: a reference to the character 0, in the name of a field', one('<field name="a&#0;b">1</field>'), NOT_XML],
  ['not well-formed: a reference before the root', '&#32;<jazmin/>', NOT_XML],
  ['not well-formed: a reference after the root', `${one('<a>1</a>')}&#32;`, NOT_XML],
  // Characters XML 1.0 has not, as they stand.
  ['not well-formed: the character 0 in a value', value('x\u0000y'), NOT_XML],
  ['not well-formed: a control character in a value', value('x\u0001y'), NOT_XML],
  ['not well-formed: a form feed in a value', value('x\u000Cy'), NOT_XML],
  ['not well-formed: U+FFFE in a value', value('x\uFFFEy'), NOT_XML],
  ['not well-formed: U+FFFF in a value', value('x\uFFFFy'), NOT_XML],
  ['not well-formed: the last control character before the tab in a value', value('x\u0008y'), NOT_XML],
  ['not well-formed: the first control character after the carriage return in a value', value('x\u000Ey'), NOT_XML],
  ['not well-formed: the last control character in a value', value('x\u001Fy'), NOT_XML],
  ['not well-formed: U+FFFE in the name of a field', one('<field name="a\uFFFEb">1</field>'), NOT_XML],
  ['not well-formed: the last control character in an attribute that is not looked at', one('<a kind="\u001F">1</a>'), NOT_XML],
  ['not well-formed: a control character in the name of a field', one('<field name="a\u0001b">1</field>'), NOT_XML],
  ['not well-formed: a control character in an attribute that is not looked at', one('<a kind="\u0001">1</a>'), NOT_XML],
  ['not well-formed: a control character between rows', doc('<row><a>1</a></row>\u0001<row><a>2</a></row>'), NOT_XML],
  ['not well-formed: a control character in CDATA', value('<![CDATA[x\u0001y]]>'), NOT_XML],
  ['not well-formed: a control character in a comment', `<!-- \u0001 -->${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a control character in a processing instruction', `<?pi \u0001?>${one('<a>1</a>')}`, NOT_XML],
  // Text, comments and processing instructions.
  ['not well-formed: ]]> in a value', value('x]]>y'), NOT_XML],
  ['not well-formed: two hyphens in a comment', `<!-- a -- b -->${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a comment that ends with three hyphens', one('<a>1<!--c---></a>'), NOT_XML],
  ['not well-formed: a processing instruction with no name', `<? x?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a processing instruction whose name starts with a digit', `<?1pi x?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: CDATA in lower case', value('<![cdata[x]]>'), NOT_XML],
  // Tags.
  ['not well-formed: an attribute twice', one('<a x="1" x="2">1</a>'), NOT_XML],
  ['not well-formed: an attribute twice with one value', one('<a x="1" x="1"/>'), NOT_XML],
  ['not well-formed: an attribute twice on the root', '<jazmin a="1" a="2"><row><a>1</a></row></jazmin>', NOT_XML],
  ['not well-formed: an attribute twice on a row', doc('<row n="1" n="2"><a>1</a></row>'), NOT_XML],
  ['not well-formed: the second of three attributes twice', one('<a x="1" y="2" y="3">1</a>'), NOT_XML],
  ['not well-formed: the first attribute again after two others', one('<a x="1" y="2" z="3" x="4">1</a>'), NOT_XML],
  ['not well-formed: the third attribute again after a fourth', one('<a x="1" y="2" z="3" w="4" z="5">1</a>'), NOT_XML],
  ['not well-formed: the name of a field twice', one('<field name="a" name="b">1</field>'), NOT_XML],
  ['not well-formed: < in the name of a field', one('<field name="a<b">1</field>'), NOT_XML],
  ['not well-formed: < in an attribute in single quotes', one("<a kind='x<y'>1</a>"), NOT_XML],
  ['not well-formed: an attribute with no value', one('<a b>1</a>'), NOT_XML],
  ['not well-formed: two attributes with no space between them', one('<a b="1"c="2">1</a>'), NOT_XML],
  ['not well-formed: an attribute whose name starts with a digit', one('<a 1b="x">1</a>'), NOT_XML],
  ['not well-formed: a space before the name of a tag', one('< a>1</a>'), NOT_XML],
  ['not well-formed: a no-break space between the attributes of a tag', one('<a\u00A0b="1">1</a>'), NOT_XML],
  ['not well-formed: a no-break space at the end of a tag', one('<a b="1"\u00A0>1</a>'), NOT_XML],
  ['not well-formed: a line separator between the attributes of a tag', one('<a b="1"\u2028c="2">1</a>'), NOT_XML],
  ['not well-formed: a form feed for white space in a tag', one('<a\u000Cb="1">1</a>'), NOT_XML],
  ['not well-formed: a value ended by the tag of another element', one('<a>1</b>'), NOT_XML],
  ['not well-formed: a value ended by a tag of another case', one('<a>1</A>'), NOT_XML],
  ['not well-formed: a value ended by a tag whose name begins with its own', one('<a>1</ab>'), NOT_XML],
  ['not well-formed: a value ended by a tag whose name is the start of its own', one('<ab>1</a>'), NOT_XML],
  ['not well-formed: a row ended by the tag of another element', '<jazmin><row><a>1</a></line></jazmin>', NOT_XML],
  ['not well-formed: the root ended by the tag of another element', '<jazmin><row><a>1</a></row></data>', NOT_XML],
  ['not well-formed: end tags in the wrong order', '<jazmin><row><a>1</row></a></jazmin>', NOT_XML],
  ['not well-formed: an end tag with a slash at its end', one('<a>1</a/>'), NOT_XML],
  ['not well-formed: an end tag with an attribute', one('<a>1</a b="1">'), NOT_XML],
  ['not well-formed: an end tag for an empty element', one('<a/></a>'), NOT_XML],
  // The XML declaration: the first thing in the document, and of XML 1.0.
  ['not well-formed: a declaration of XML 1.1', `<?xml version="1.1"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration of XML 2.0', `<?xml version="2.0"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration with a version that is not 1.0 as written', `<?xml version="1.00"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration with no version', `<?xml encoding="UTF-8"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration with nothing in it', `<?xml?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration with its encoding before its version', `<?xml encoding="UTF-8" version="1.0"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration with an encoding of no characters', `<?xml version="1.0" encoding=""?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration with an encoding that is no name', `<?xml version="1.0" encoding="8859"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration that is standalone maybe', `<?xml version="1.0" standalone="maybe"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration of XML 1.1, in single quotes', `<?xml version='1.1'?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration with a version that is not 1.0 as written, in single quotes', `<?xml version='1.00'?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration with an encoding that is no name, in single quotes', `<?xml version='1.0' encoding='8859'?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration that is standalone maybe, in single quotes', `<?xml version='1.0' standalone='maybe'?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration with something else in it', `<?xml version="1.0" kind="x"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration with a no-break space for white space', `<?xml\u00A0version="1.0"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration after white space', ` <?xml version="1.0"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration after a line end', `\n<?xml version="1.0"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration after a comment', `<!-- c --><?xml version="1.0"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration twice', `<?xml version="1.0"?><?xml version="1.0"?>${one('<a>1</a>')}`, NOT_XML],
  ['not well-formed: a declaration in the root', '<jazmin><?xml version="1.0"?><row><a>1</a></row></jazmin>', NOT_XML],
  ['not well-formed: a declaration after the root', `${one('<a>1</a>')}<?xml version="1.0"?>`, NOT_XML],
  ['not well-formed: a processing instruction named XML', `<?XML version="1.0"?>${one('<a>1</a>')}`, NOT_XML],
  // A document has a root element.
  ['not well-formed: no characters at all', '', NOT_XML],
  ['not well-formed: white space alone', ' \n\t ', NOT_XML],
  ['not well-formed: a comment alone', '<!-- c -->', NOT_XML],
  ['not well-formed: a declaration alone', '<?xml version="1.0"?>\n', NOT_XML],
  ['not well-formed: no root, with the columns given', '<!-- c -->', { columns: ID_NAME, wellFormed: false }],
  // A document type declaration is not read, wherever it stands and whatever it says (spec 10.3): what it declares
  // (entities, attributes that elements have without saying so) would make the document mean other text.
  ['a document type declaration is refused', `<!DOCTYPE jazmin>${one('<a>1</a>')}`, NOT_XML],
  ['a document type declaration after the XML declaration is refused', `<?xml version="1.0"?>\n<!DOCTYPE jazmin>\n${one('<a>1</a>')}`, NOT_XML],
  ['a document type declaration that names a file is refused', `<!DOCTYPE jazmin SYSTEM "jazmin.dtd">${one('<a>1</a>')}`, NOT_XML],
  ['a document type declaration with an entity of its own is refused', `<!DOCTYPE jazmin [<!ENTITY e "x">]>${one('<a>&e;</a>')}`, NOT_XML],
  ['a document type declaration that gives a field its name is refused', `<!DOCTYPE jazmin [<!ATTLIST field name CDATA "n">]>${one('<field>1</field>')}`, NOT_XML],
  ['a document type declaration in the root is refused', '<jazmin><!DOCTYPE jazmin><row><a>1</a></row></jazmin>', NOT_XML],
  ['a document type declaration after the root is refused', `${one('<a>1</a>')}<!DOCTYPE jazmin>`, NOT_XML],
  // Well-formed, and read: what looks like one of the faults above and is none.
  ['> in a value, and ]] with no > after it', value('a > b ]] > c ]]&gt; d')],
  [']]> and > in the name of a field', one('<field name="a]]>b">1</field>')],
  ['a reference to < in the name of a field', one('<field name="a&lt;b&#60;c">1</field>')],
  ['character references to characters XML has', value('&#x9;|&#xA;|&#x7F;|&#x80;|&#x9F;|&#xFFFD;|&#x10FFFF;|&#x00041;|&#0065;|&#xd7ff;|&#xE000;')],
  ['characters XML has, as they stand', value('\u007F\u0080\u0085\u2028\uFFFD\uE000\u{10FFFF}')],
  ['CDATA of no characters, CDATA with ]] in it, and what would be no text outside one', one('<a><![CDATA[]]></a><b><![CDATA[x]]]]><![CDATA[>y]]></b><c><![CDATA[&#1; &bogus; & <x> -- ]]></c>')],
  ['comments of few characters, and a hyphen in one', `<!----><!-- - --><!--a-b-->${one('<a>1</a>')}`],
  ['a processing instruction with a name and no more, and one that names a stylesheet', `<?xml version="1.0"?><?xml-stylesheet href="x.xsl" type="text/xsl"?><?pi?>${one('<a>1<?pi?></a>')}`],
  ['a comment and a processing instruction after the root', `${one('<a>1</a>')}\n<!-- c -->\n<?pi x?>\n`],
  ['white space in tags', '<jazmin ><row\n><a\t>1</a ><b x = "1"\ny=\'2\' >2</b\r\n></row ></jazmin >'],
  ['attributes whose names differ by case are two', one('<a x="1" X="2">1</a>')],
  ['four attributes, each once', one('<a x="1" y="1" z="1" w="1">1</a>')],
  ['a reference to the first character past U+FFFF', value('&#x10000;|&#65536;')],
  ['a tab alone in the name of a field is a space', one('<field name="a\tb">1</field>')],
  ['columns whose names begin with the name of another, in any order', doc('<row><a>1</a><ab>2</ab><abc>3</abc></row><row><abc>4</abc><ab>5</ab><a>6</a></row><row><ab>7</ab></row><row><abc>8</abc></row>')],
  ['rows of another name whose name begins with the name of the rows before', '<jazmin><row><a>1</a></row><rows><a>2</a></rows><ro><a>3</a></ro></jazmin>'],
  ['names with a dot, a hyphen, a digit and an underscore', one('<a.b>1</a.b><a-b>2</a-b><_a>3</_a><a1>4</a1>')],
  ['a declaration with an encoding and standalone', `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>${one('<a>1</a>')}`],
  ['a declaration in single quotes, with spaces and a line end in it', `<?xml version = '1.0'\n encoding='utf-8' ?>${one('<a>1</a>')}`],
  ['a byte order mark, then a declaration', `\uFEFF<?xml version="1.0"?>${one('<a>1</a>')}`],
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

// Names (spec 10.3). A name that is read has the letters A to Z and a to z, the digits, _ . and -, and no prefix: a
// document with a name of an element, an attribute or a processing instruction that is otherwise is refused, and never
// read as if the name were another (up to 1.8.10 the JavaScript library made <p:a> the column p:a and the .NET library
// the column a, and only the .NET library read a name with a letter outside ASCII: TASKS H-87). A namespace
// declaration (xmlns, xmlns:p) and an attribute of XML's own (xml:lang) are passed over, when they are what XML says
// they are. Where the name is one that XML has, both libraries refuse it in the same words; where it is not (or its
// prefix was not declared), each in the words of its parser.
const P = ' xmlns:p="urn:x"';
const XSI = ' xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"';
const XML_NAME = 'http://www.w3.org/XML/1998/namespace';
const XMLNS_NAME = 'http://www.w3.org/2000/xmlns/';
const root = (attributes, fields = '<a>1</a>') => `<jazmin${attributes}><row>${fields}</row></jazmin>`;
READS.push(
  ['names: every ASCII character a name has, in elements', '<_r.o-o_t><Row-1><a.b-c_d9>1</a.b-c_d9><_>2</_><A>3</A></Row-1></_r.o-o_t>'],
  ['names: every ASCII character a name has, in attributes and processing instructions', `<?_a.b-c9 x?>${one('<a _b.c-d9="1" E="2">1</a><?B?>')}`],
  ['names: an element whose name begins with xml, and one named xmlns', one('<xmlThing>1</xmlThing><XML>2</XML><xml>3</xml><xmlns>4</xmlns>')],
  ['names: a processing instruction whose name begins with xml', one('<a>1</a><?xml-stylesheet href="x"?><?XmLx?>')],
  // An element with a prefix.
  ['names: an element with a prefix that is declared on the root', root(P, '<p:a>1</p:a>')],
  ['names: an element with a prefix that is declared on itself', one('<p:a xmlns:p="urn:x">1</p:a>')],
  ['names: an empty element with a prefix', root(P, '<p:a/>')],
  ['names: a row with a prefix', `<jazmin${P}><p:row><a>1</a></p:row></jazmin>`],
  ['names: the root with a prefix', '<p:jazmin xmlns:p="urn:x"><row><a>1</a></row></p:jazmin>'],
  ['names: two prefixes and one local name are not one column twice, nor two columns', root(`${P} xmlns:q="urn:y"`, '<p:a>1</p:a><q:a>2</q:a>')],
  ['names: a prefix and none and one local name', root(P, '<a>2</a><p:a>1</p:a>')],
  ['names: a field with a prefix', root(P, '<p:field name="x">1</p:field>')],
  ['names: an element with the prefix xml', one('<xml:a>1</xml:a>')],
  ['names: an element with the prefix xmlns', one('<xmlns:a>1</xmlns:a>')],
  ['names: an element with a prefix in a later row, after a field of the name', `<jazmin${P}><row><field name="p:a">1</field></row><row><p:a>2</p:a></row></jazmin>`],
  ['names: an element with a prefix that is not declared', one('<p:a>1</p:a>'), NOT_XML],
  ['names: the root with a prefix that is not declared', '<p:jazmin><row><a>1</a></row></p:jazmin>', NOT_XML],
  ['names: an end tag with a prefix its start tag has not', root(P, '<a>1</p:a>'), NOT_XML],
  ['names: an element with two colons', root(' xmlns:a="urn:x"', '<a:b:c>1</a:b:c>'), NOT_XML],
  ['names: an element with a colon first', one('<:a>1</:a>'), NOT_XML],
  ['names: an element with a colon last', root(' xmlns:a="urn:x"', '<a:>1</a:>'), NOT_XML],
  ['names: an element that is a colon', one('<:>1</:>'), NOT_XML],
  // The default namespace gives no element a prefix: the columns are the elements' names.
  ['names: the default namespace on the root', root(' xmlns="urn:x"')],
  ['names: the default namespace on a row and on a value, and taken away', '<jazmin xmlns="urn:w"><row xmlns="urn:x"><a xmlns="urn:y">1</a><b xmlns="">2</b></row></jazmin>'],
  // A column with a name that is not read is a field with the name.
  ['names: a field named with a prefix, and with letters outside ASCII', one('<field name="p:a">1</field><field name="na\u00efve">2</field><field name="\u65e5\u672c">3</field><field name="a\u00a0b">4</field>')],
  ['names: an element outside ASCII in a later row, after a field of the name', doc('<row><field name="na\u00efve">1</field></row><row><na\u00efve>2</na\u00efve></row>')],
);
// A name with a character outside ASCII: of an element (a value, an empty one, a row, the root), of an attribute, of a
// processing instruction, and as the prefix a namespace declaration declares.
for (const [what, name, isName] of [['a letter outside ASCII', 'na\u00efve', true], ['only letters outside ASCII', '\u65e5\u672c', true], ['one letter outside ASCII', '\u00e9', true],
  ['a middle dot', 'a\u00b7b', true], ['a combining mark', 'a\u0301', true], ['a digit outside ASCII', 'a\u0663', true],
  ['a character that is in no name', 'a\u00d7b', false], ['a letter outside the first plane', '\u{1d49c}', false], ['a no-break space', 'a\u00a0b', false]]) {
  const how = isName ? undefined : NOT_XML; // what XML 1.0 (fourth edition) has no name for, a parser refuses in its own words
  READS.push(
    [`names: an element with ${what}`, one(`<${name}>1</${name}>`), how],
    [`names: an empty element with ${what}`, one(`<a>1</a><${name}/>`), how],
    [`names: a row with ${what}`, doc(`<${name}><a>1</a></${name}>`), how],
    [`names: the root with ${what}`, `<${name}><row><a>1</a></row></${name}>`, how],
    [`names: an attribute with ${what}`, one(`<a ${name}="1">1</a>`), how],
    [`names: an attribute of the root with ${what}`, root(` ${name}="1"`), how],
    [`names: a processing instruction with ${what}`, one(`<a>1</a><?${name} x?>`), how],
    [`names: a namespace declaration whose prefix has ${what}`, root(` xmlns:${name}="urn:x"`), how],
  );
}
READS.push(
  // Namespace declarations are passed over; what Namespaces in XML says of them holds.
  ['names: namespace declarations on the root', root(`${XSI} xmlns:xsd="http://www.w3.org/2001/XMLSchema"`)],
  ['names: namespace declarations on a row, on a value and on a field, and one prefix again', `<jazmin${P}><row xmlns:p="urn:y"><a xmlns:q="urn:z">1</a><field xmlns:name="urn:x" name="b">2</field></row></jazmin>`],
  ['names: a prefix that begins with xml, and one in other case', root(' xmlns:xmlfoo="urn:x" xmlns:XML="urn:y"')],
  ['names: a prefix declared as a space', root(' xmlns:p=" " xmlns:q="&#32;"')],
  ['names: the prefix xml declared as its own name', root(` xmlns:xml="${XML_NAME}"`)],
  ['names: a name like the name of xml: a space more, other case, a line feed', root(` xmlns:p="${XML_NAME} " xmlns:q="${XML_NAME.toUpperCase()}" xmlns:r="${XML_NAME}\n"`)],
  ['names: a prefix declared as no name', root(' xmlns:p=""'), NOT_XML],
  ['names: the prefix xmlns declared', root(' xmlns:xmlns="urn:x"'), NOT_XML],
  ['names: the prefix xmlns declared as its own name', root(` xmlns:xmlns="${XMLNS_NAME}"`), NOT_XML],
  ['names: the prefix xml declared as another name', root(' xmlns:xml="urn:x"'), NOT_XML],
  ['names: the prefix xml declared as no name', root(' xmlns:xml=""'), NOT_XML],
  ['names: another prefix declared as the name of xml', root(` xmlns:p="${XML_NAME}"`), NOT_XML],
  ['names: the default namespace declared as the name of xml', root(` xmlns="${XML_NAME}"`), NOT_XML],
  ['names: another prefix declared as the name of xmlns', root(` xmlns:p="${XMLNS_NAME}"`), NOT_XML],
  ['names: the default namespace declared as the name of xmlns', root(` xmlns="${XMLNS_NAME}"`), NOT_XML],
  ['names: the name of xmlns written with a character reference', root(' xmlns:p="&#104;ttp://www.w3.org/2000/xmlns/"'), NOT_XML],
  ['names: the name of xml on a value', one(`<a xmlns:p='${XML_NAME}'>1</a>`), NOT_XML],
  ['names: one prefix declared twice in a tag', root(' xmlns:p="urn:x" xmlns:p="urn:y"'), NOT_XML],
  ['names: the default namespace declared twice in a tag', root(' xmlns="urn:x" xmlns="urn:y"'), NOT_XML],
  ['names: a declaration with two colons', root(' xmlns:a:b="urn:x"'), NOT_XML],
  ['names: a declaration with no prefix after its colon', root(' xmlns:="urn:x"'), NOT_XML],
  ['names: XMLNS in capitals declares nothing', root(' XMLNS:p="urn:x"'), NOT_XML],
  // An attribute with a prefix says something of its element that is not read here (xsi:nil: this is a null).
  ['names: xsi:nil on an empty element is not read as the empty text', root(XSI, '<a xsi:nil="true"/>')],
  ['names: xsi:type', root(XSI, '<a xsi:type="xsd:int">1</a>')],
  ['names: an attribute with a prefix that is declared on its element', one('<a p:x="1" xmlns:p="urn:x">1</a>')],
  ['names: an attribute with a prefix on a row', `<jazmin${P}><row p:n="1"><a>1</a></row></jazmin>`],
  ['names: an attribute with a prefix on the root', root(`${P} p:n="1"`)],
  ['names: a name with a prefix on a field is not its name', root(P, '<field p:name="x">1</field>')],
  ['names: a name with a prefix and a name on a field', root(P, '<field p:name="x" name="y">1</field>')],
  ['names: xsi:nil with no declaration', one('<a xsi:nil="true"/>'), NOT_XML],
  ['names: two prefixes of one namespace on one attribute name', root(`${P} xmlns:q="urn:x"`, '<a p:x="1" q:x="2">1</a>'), NOT_XML],
  ['names: an attribute with two colons', root(' xmlns:a="urn:x"', '<a a:b:c="1">1</a>'), NOT_XML],
  ['names: an attribute with a colon first', one('<a :b="1">1</a>'), NOT_XML],
  ['names: an attribute with a colon last', root(' xmlns:b="urn:x"', '<a b:="1">1</a>'), NOT_XML],
  ['names: an attribute that is a colon', one('<a :="1">1</a>'), NOT_XML],
  // The attributes of XML's own are passed over; xml:space says default or preserve.
  ['names: xml:lang, xml:id, xml:base and another of the prefix xml', one('<a xml:lang="en" xml:id="x" xml:base="http://e/" xml:nonsense="1">1</a><b xml:lang="">2</b>')],
  ['names: xml:space on an element changes none of its text', one('<a xml:space="preserve"> </a><b xml:space="default"> </b><field xml:space="preserve" name="c"> x </field>')],
  ['names: xml:space on the root, and white space between the rows', '<jazmin xml:space="preserve">\n <row>\n  <a>1</a>\n </row>\n</jazmin>'],
  ['names: xml:space with white space around, as written and by reference', one('<a xml:space=" preserve ">1</a><b xml:space="&#9;default&#10;&#13;">2</b><c xml:space="\tpreserve\r\n">3</c><d xml:space="&#x70;reserve">4</d>')],
  ['names: xml:name on a field is not its name', one('<field xml:name="b">1</field>')],
  ['names: xml:space of another value', one('<a xml:space="bogus">1</a>'), NOT_XML],
  ['names: xml:space of another value on the root', root(' xml:space="keep"'), NOT_XML],
  ['names: xml:space of no characters', one('<a xml:space="">1</a>'), NOT_XML],
  ['names: xml:space in capitals', one('<a xml:space="PRESERVE">1</a>'), NOT_XML],
  ['names: xml:space with a no-break space', one('<a xml:space="\u00a0preserve">1</a>'), NOT_XML],
  ['names: xml:space that says both', one('<a xml:space="default preserve">1</a>'), NOT_XML],
  ['names: xml:lang twice', one('<a xml:lang="en" xml:lang="fr">1</a>'), NOT_XML],
  ['names: XML in capitals is a prefix like any other', one('<a XML:lang="en">1</a>'), NOT_XML],
  // A processing instruction's name.
  ['names: processing instructions everywhere', `<?a x?>${doc('<?b?><row><?c?><a>1<?d?>2</a><?e?></row><?f?>')}<?g?>`],
  ['names: a processing instruction outside ASCII before the root', `<?na\u00efve x?>${one('<a>1</a>')}`],
  ['names: a processing instruction outside ASCII after the declaration', `<?xml version="1.0"?><?na\u00efve?>${one('<a>1</a>')}`],
  ['names: a processing instruction outside ASCII after the root', `${one('<a>1</a>')}<?na\u00efve x?>`],
  ['names: a processing instruction outside ASCII after the root and a line end', `${one('<a>1</a>')}\n<!-- c -->\n<?na\u00efve x?>\n`],
  ['names: a processing instruction outside ASCII after a root with no rows', '<jazmin/><?na\u00efve x?>'],
  ['names: a processing instruction outside ASCII in a value', one('<a>1<?na\u00efve x?>2</a>')],
  ['names: a processing instruction outside ASCII between rows', doc('<row><a>1</a></row><?na\u00efve?><row><a>2</a></row>')],
  ['names: a processing instruction outside ASCII before the first row and after the last', doc('<?na\u00efve?><row><a>1</a></row>')],
  ['names: a processing instruction outside ASCII after the last element of a row', doc('<row><a>1</a><?na\u00efve?></row>')],
  ['names: a processing instruction with a colon', one('<a>1</a><?a:b x?>'), NOT_XML],
  ['names: a processing instruction with a colon before the root', `<?a:b x?>${one('<a>1</a>')}`, NOT_XML],
  ['names: a processing instruction with a colon after the root', `${one('<a>1</a>')}<?a:b x?>`, NOT_XML],
  ['names: a processing instruction with a colon in a value', one('<a>1<?a:b x?>2</a>'), NOT_XML],
  ['names: a processing instruction named xml with a prefix', one('<a>1</a><?p:xml?>'), NOT_XML],
  // With the columns given, the names are checked as without.
  ['columns given: an element with a prefix', root(P, '<id>1</id><p:name>x</p:name>'), { columns: ID_NAME }],
  ['columns given: an element with a letter outside ASCII', one('<id>1</id><n\u00e4me>x</n\u00e4me>'), { columns: ID_NAME }],
  ['columns given: an attribute with a prefix', root(XSI, '<id>1</id><name xsi:nil="true"/>'), { columns: ID_NAME }],
);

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

// Each case: the bytes of a file, and how it is read. A file is UTF-8 text (spec 10.3): one with bytes that are not is
// refused, wherever they stand (in a comment too, which is not looked at), and is not read with U+FFFD in their place.
// The encoding that an XML declaration names is not used.
const E9 = [0xe9];
const ID_A = [{ name: 'id', type: 'int' }, { name: 'a', type: 'string' }];
const BYTES = [
  ...NOT_UTF8.flatMap(([what, bad]) => [
    [`not UTF-8: ${what} in a value`, ['<jazmin><row><id>1</id><a>x', bad, 'y</a></row></jazmin>']],
    [`not UTF-8: ${what} at the end of a value`, ['<jazmin><row><id>1</id><a>x', bad, '</a></row></jazmin>']],
  ]),
  ...UTF8.map(([what, good]) => [`UTF-8: ${what} in a value`, ['<jazmin><row><id>1</id><a>x', good, 'y</a></row></jazmin>']]),
  ['not UTF-8: E9 in the name of a field', ['<jazmin><row><field name="caf', E9, '">1</field></row></jazmin>']],
  ['not UTF-8: E9 in an attribute that is passed over', ['<jazmin><row><a k="', E9, '">1</a></row></jazmin>']],
  ['not UTF-8: E9 in a comment', ['<jazmin><!-- caf', E9, ' --><row><a>1</a></row></jazmin>']],
  ['not UTF-8: E9 in a comment before the root', ['<!-- caf', E9, ' --><jazmin><row><a>1</a></row></jazmin>']],
  ['not UTF-8: E9 in a comment after the root', ['<jazmin><row><a>1</a></row></jazmin><!-- ', E9, ' -->']],
  ['not UTF-8: E9 in a processing instruction', ['<jazmin><?pi caf', E9, '?><row><a>1</a></row></jazmin>']],
  ['not UTF-8: E9 in CDATA', ['<jazmin><row><a><![CDATA[caf', E9, ']]></a></row></jazmin>']],
  ['not UTF-8: E9 in a value of a later row', ['<jazmin><row><a>x</a></row><row><a>y</a></row><row><a>caf', E9, '</a></row><row><a>z</a></row></jazmin>']],
  ['not UTF-8: E9 in white space between rows', ['<jazmin><row><a>1</a></row>\n', E9, '\n<row><a>2</a></row></jazmin>']],
  ['not UTF-8: E9 after a byte order mark', [[0xef, 0xbb, 0xbf], '<jazmin><row><a>caf', E9, '</a></row></jazmin>']],
  ['not UTF-8: the file ends inside a character (C3)', ['<jazmin><row><a>1</a></row></jazmin>\n', [0xc3]]],
  ['not UTF-8: E9 after the root and a line end', ['<jazmin><row><a>1</a></row></jazmin>\n', E9]],
  ['not UTF-8: E9 as the first byte', [E9, '<jazmin><row><a>1</a></row></jazmin>']],
  ['not UTF-8: E9 as the only byte', [E9]],
  ['not UTF-8: a character cut in two by a tag (C3 </a> A9)', ['<jazmin><row><a>x', [0xc3], '</a><b>', [0xa9], 'y</b></row></jazmin>']],
  ['not UTF-8: ISO-8859-1 declared, and text in it', ['<?xml version="1.0" encoding="ISO-8859-1"?><jazmin><row><a>caf', E9, '</a></row></jazmin>']],
  ['not UTF-8: windows-1252 declared, and text in it', ['<?xml version="1.0" encoding="windows-1252"?><jazmin><row><a>', [0x93], 'x', [0x94], '</a></row></jazmin>']],
  ['not UTF-8: UTF-16 with no byte order mark', [[...Buffer.from('<jazmin><row><a>caf\u00e9</a></row></jazmin>', 'utf16le')]]],
  ['not UTF-8: Latin-1 text, a file of another encoding', [[...Buffer.from('<jazmin><row><id>1</id><name>Ren\u00e9e Fran\u00e7ois</name></row><row><id>2</id><name>J\u00fcrgen</name></row></jazmin>', 'latin1')]]],
  // A file in UTF-16 or UTF-32 is not UTF-8, with its byte order mark as without: no encoding is found by a mark,
  // nor by what the declaration names.
  ...OTHER_ENCODINGS.flatMap(([what, encoding, mark]) => [
    [`not UTF-8: ${what} with its byte order mark (${mark})`, [inEncoding('<jazmin><row><id>1</id><a>caf\u00e9</a></row></jazmin>', encoding)]],
    [`not UTF-8: ${what} with its byte order mark, and only ASCII in the text`, [inEncoding('<jazmin><row><id>1</id><a>Ann</a></row></jazmin>', encoding)]],
    [`not UTF-8: the byte order mark of ${what} and nothing else`, [inEncoding('', encoding)]],
    [`columns given: not UTF-8: ${what} with its byte order mark`, [inEncoding('<jazmin><row><id>1</id><a>Ann</a></row></jazmin>', encoding)], { columns: ID_A }],
  ]),
  ['not UTF-8: UTF-16 with its byte order mark, which its declaration names too', [inEncoding('<?xml version="1.0" encoding="UTF-16"?><jazmin><row><id>1</id><a>caf\u00e9</a></row></jazmin>', 'utf16le')]],
  ['not UTF-8: a byte order mark of UTF-8, then one of UTF-16 (EF BB BF FF FE)', [[0xef, 0xbb, 0xbf], inEncoding('<jazmin><row><id>1</id><a>Ann</a></row></jazmin>', 'utf16le')]],
  ['columns given: not UTF-8: E9 in a value', ['<jazmin><row><id>1</id><a>caf', E9, '</a></row></jazmin>'], { columns: ID_A }],
  ['columns given: not UTF-8: E9 in a value of a later row', ['<jazmin><row><id>1</id><a>x</a></row><row><id>2</id><a>caf', E9, '</a></row></jazmin>'], { columns: ID_A }],
  ['columns given: not UTF-8: E9 in a comment', ['<jazmin><row><id>1</id><a>x</a></row><!--', E9, '--></jazmin>'], { columns: ID_A }],
  ['not UTF-8: E9 in a value, with the types not worked out', ['<jazmin><row><id>1</id><a>caf', E9, '</a></row></jazmin>'], { inferTypes: false }],
  ['UTF-8: a byte order mark, then text outside ASCII', [[0xef, 0xbb, 0xbf], '<jazmin><row><id>1</id><name>Ren\u00e9e \u{1F44B}</name></row></jazmin>']],
  ['UTF-8: text outside ASCII in a comment, an attribute, CDATA and the name of a field', ['<jazmin><!-- caf\u00e9 --><row k="\u65e5\u672c"><field name="caf\u00e9"><![CDATA[\u{1F44B}]]></field></row></jazmin>']],
  ['UTF-8: ISO-8859-1 declared, and text that is UTF-8', ['<?xml version="1.0" encoding="ISO-8859-1"?><jazmin><row><a>caf\u00e9</a></row></jazmin>']],
  ['UTF-8: ISO-8859-1 declared, and only ASCII', ['<?xml version="1.0" encoding="ISO-8859-1"?><jazmin><row><a>cafe</a></row></jazmin>']],
  ['columns given: UTF-8: text outside ASCII', ['<jazmin><row><id>1</id><a>caf\u00e9 \u{1F44B}</a></row></jazmin>'], { columns: ID_A }],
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
  // The bytes of a file are given as a list of parts, and stand in the entry as hex.
  const data = typeof xml === 'string' ? null : bytes(...xml);
  const entry = data ? { name, hex: data.toString('hex'), ...options } : { name, xml, ...options };
  try {
    let reader;
    if (data || options.columns) {
      const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'jazmin-xml-'));
      fs.writeFileSync(path.join(folder, 'in.xml'), data ?? xml);
      try {
        importXMLFile(path.join(folder, 'in.xml'), path.join(folder, 'out.jzm'), options);
        reader = open(fs.readFileSync(path.join(folder, 'out.jzm')));
      } catch (e) {
        if (fs.existsSync(path.join(folder, 'out.jzm'))) throw new Error(`'${name}': a file is left of a file that was refused`);
        throw e;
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
  about: 'XML (spec 10.3). reads: each entry is XML text (xml), read with or without type inference (inferTypes, true when not given) or with the columns given (columns). It gives columns (name, type, nullable), rows (how many) and written (the rows as CSV text, spec 10.2, which says what each value was read as); or error (the text is refused: the message, which every library gives word for word); or refused (the text is not well-formed XML, or it has a document type declaration, or a name that is not read which a parser that knows namespaces refuses first: every library refuses it, each in the words of its own parser). '
    + 'bytes: each entry is the bytes of a file (hex), read as the entries of reads are, with the same answers: a file is UTF-8 text, and one with bytes that are not UTF-8 is refused, wherever they stand, and is not read with U+FFFD in their place; a file in UTF-16 or UTF-32 is such a file, with its byte order mark as without; the encoding an XML declaration names is not used. '
    + 'writes: each entry is a table of string columns (columns: their names) and its rows (rows: a text for each column, null for none), and xml is the XML written for it, in the form the suite compares XML in (README, "The XML of a shape"). '
    + 'Read again, the XML an implementation wrote gives the same rows.',
  reads: READS.map(read),
  bytes: BYTES.map(read),
  writes: WRITES.map(written),
};
const text = `${JSON.stringify(vectors, null, 2)}\n`;
if (process.argv.includes('--check')) {
  if (fs.readFileSync(target, 'utf8').replace(/\r\n/g, '\n') !== text) {
    console.error('spec/conformance/xml.json is not what this library answers: run node scripts/make-xml-vectors.mjs');
    process.exit(1);
  }
  console.log(`xml.json: ${vectors.reads.length} texts read, ${vectors.bytes.length} files of bytes read, ${vectors.writes.length} tables written, as recorded`);
} else {
  fs.writeFileSync(target, text);
  console.log(`wrote ${target}: ${vectors.reads.length} texts read, ${vectors.bytes.length} files of bytes read, ${vectors.writes.length} tables written`);
}
