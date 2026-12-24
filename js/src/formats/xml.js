import fs from 'node:fs';
import { latin1Slice, utf8Slice } from '../binary.js';
import { JazminValidationError } from '../errors.js';
import { setField } from '../schema.js';
import { Utf8Check, inferTextColumns, textAs, valueToText } from './text.js';

// Canonical XML shape:
//   <jazmin><row><name>Ann</name><age>31</age></row>...</jazmin>
// Null values are omitted. Column names that are not valid XML names use <field name="...">.

const XML_NAME = /^[A-Za-z_][A-Za-z0-9_.-]*$/;
const INVALID_XML_CHARS = /[\x00-\x08\x0B\x0C\x0E-\x1F￾￿]/;

const ESCAPED = /[&<>"\r]/;

// A carriage return is written as a character reference: XML reads one that stands in the text as a line feed (XML
// 1.0, 2.11), so it would not come back. In an attribute's value a tab and a line feed are read as spaces (3.3.3), so
// they are written so too. These are the forms the .NET XML writer gives.
function escape(text) {
  if (INVALID_XML_CHARS.test(text)) throw new JazminValidationError('Value contains characters that XML 1.0 cannot represent');
  if (!ESCAPED.test(text)) return text; // most values
  return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;').replace(/\r/g, '&#xD;');
}

const escapeAttribute = (text) => escape(text).replace(/\t/g, '&#x9;').replace(/\n/g, '&#xA;');

function elementFor(name) {
  return XML_NAME.test(name) && !/^xml/i.test(name)
    ? { open: `<${name}>`, close: `</${name}>` }
    : { open: `<field name="${escapeAttribute(name)}">`, close: '</field>' };
}

/**
 * The name of the root element, or of a row's, as the caller asks for it (null and undefined: not asked, so the usual
 * name). It is written as it stands, so it has to be a name, of the kind that is read (spec 10.3): any other text
 * would make a document that is not XML, or one with other elements than the caller meant.
 */
function elementName(asked, usual) {
  const name = asked ?? usual;
  if (typeof name !== 'string' || !XML_NAME.test(name)) throw new JazminValidationError(`'${String(name)}' is not a valid XML element name`);
  return name;
}

export function* xmlPieces(columns, rows, options = {}) {
  // Refused before a row is read or a piece is written.
  const [root, rowName] = [elementName(options.root, 'jazmin'), elementName(options.row, 'row')];
  const elements = columns.map((c) => elementFor(c.name));
  yield `<?xml version="1.0" encoding="UTF-8"?>\n<${root}>\n`;
  for (const row of rows) {
    let out = `  <${rowName}>`;
    columns.forEach((c, i) => {
      const value = row[c.name] ?? null;
      if (value !== null) out += elements[i].open + escape(valueToText(c.type, value, c)) + elements[i].close;
    });
    yield `${out}</${rowName}>\n`;
  }
  yield `</${root}>\n`;
}

const notWellFormed = (what) => new JazminValidationError(`XML is not well-formed (${what})`);
const ENTITIES = new Map([['amp', '&'], ['lt', '<'], ['gt', '>'], ['quot', '"'], ['apos', "'"]]);
// A character XML 1.0 has (its production Char), by its code.
const isXmlChar = (code) => code === 0x9 || code === 0xA || code === 0xD || (code >= 0x20 && code <= 0xD7FF)
  || (code >= 0xE000 && code <= 0xFFFD) || (code >= 0x10000 && code <= 0x10FFFF);
// A character XML 1.0 has not, as it stands in text (half a surrogate pair cannot come out of UTF-8).
const NOT_XML = /[\x00-\x08\x0B\x0C\x0E-\x1F\uFFFE\uFFFF]/;
const ENTITY_NAME = /^[A-Za-z_:][\w.:-]*$/;
const CHARACTER = /^#(?:x[0-9a-fA-F]+|[0-9]+)$/;

/** What the reference with `inside` between its & and its ; stands for. */
function referenceOf(inside) {
  const entity = ENTITIES.get(inside);
  if (entity !== undefined) return entity; // most references
  if (CHARACTER.test(inside)) {
    const code = inside.charCodeAt(1) === 120 ? parseInt(inside.slice(2), 16) : parseInt(inside.slice(1), 10);
    if (!isXmlChar(code)) throw notWellFormed(`a reference to a character XML 1.0 has not: &${inside};`);
    return String.fromCodePoint(code);
  }
  if (ENTITY_NAME.test(inside)) throw new JazminValidationError(`Unknown XML entity &${inside};`);
  throw notWellFormed('an & that does not begin a reference');
}

/**
 * Text with its references resolved. An `&` that does not begin one of the five entities or a character reference is
 * not XML, and neither is a reference to a character XML has not (`&#0;`, half a pair, one past U+10FFFF): they are
 * refused, and never taken as text or made into another character.
 */
function unescape(text) {
  let amp = text.indexOf('&');
  if (amp < 0) return text;
  let out = '';
  let at = 0;
  do {
    const end = text.indexOf(';', amp + 1);
    if (end < 0) throw notWellFormed('an & that does not begin a reference');
    out += text.slice(at, amp) + referenceOf(text.slice(amp + 1, end));
    at = end + 1;
    amp = text.indexOf('&', at);
  } while (amp >= 0);
  return out + text.slice(at);
}

// Text that is not taken as it stands: it has a reference or a carriage return, or something that makes it not XML.
const NOT_PLAIN = /[&\r\x00-\x08\x0B\x0C\x0E-\x1F\uFFFE\uFFFF]|\]\]>/;
const notXmlCharacter = () => notWellFormed('a character XML 1.0 has not');

/** The character data between two tags, as an XML reader gives it. */
function characterData(text) {
  if (!NOT_PLAIN.test(text)) return text; // most text
  if (NOT_XML.test(text)) throw notXmlCharacter();
  if (text.includes(']]>')) throw notWellFormed(']]> in text');
  return unescape(lineEnds(text));
}

/** The text of a CDATA section, as an XML reader gives it. */
function cdataText(text) {
  if (NOT_XML.test(text)) throw notXmlCharacter();
  return lineEnds(text);
}

// A name that is read (spec 10.3): the letters A to Z and a to z, the digits, _ . and -, and it begins with a letter
// or _. A name with a letter outside ASCII is not read, and neither is one with a colon, which is a name with a
// namespace prefix: what such a name says is not known here, so its document is refused. Two kinds of attribute are
// passed over: a namespace declaration (xmlns:p) and an attribute of XML's own (xml:lang, xml:space).
//
// One attribute of a start tag (TAG has seen that the tag is made of these). White space is the four characters XML
// has for it, and no other that a regular expression calls so (a no-break space, a form feed).
const ATTRIBUTE = /[ \t\r\n]+((?:xmlns:|xml:)?[A-Za-z_][\w.-]*)[ \t\r\n]*=[ \t\r\n]*(?:"([^"]*)"|'([^']*)')/g;
const XML_NAMESPACE = 'http://www.w3.org/XML/1998/namespace';
const XMLNS_NAMESPACE = 'http://www.w3.org/2000/xmlns/';
const XML_SPACE = /^[ \t\r\n]*(?:default|preserve)[ \t\r\n]*$/;

/**
 * What XML says of an attribute whose name begins with `xml`: a namespace declaration (Namespaces in XML 1.0, 2.2 and
 * 3) gives a prefix a name of at least one character, leaves the prefixes `xml` and `xmlns` and their two names as
 * XML has them, and `xml:space` says default or preserve (XML 1.0, 2.10). A reader that knows namespaces refuses a
 * document where it is otherwise, and so does this one.
 */
function checkReserved(name, value) {
  if (name === 'xmlns' || name.startsWith('xmlns:')) {
    const prefix = name.slice(6); // none for the default namespace
    if (prefix !== '' && value === '') throw notWellFormed(`the namespace prefix ${prefix} declared as no name`);
    if (prefix === 'xmlns' || value === XMLNS_NAMESPACE || (value === XML_NAMESPACE) !== (prefix === 'xml')) {
      throw notWellFormed(`the namespace declaration ${name}: the prefixes xml and xmlns and their names are XML's own`);
    }
  } else if (name === 'xml:space' && !XML_SPACE.test(value)) throw notWellFormed('xml:space that says neither default nor preserve');
}

/**
 * The value of the attribute `name` among a start tag's attributes (null when it has none). Every attribute is looked
 * at: one that is there twice, or whose value is not XML, makes the document not well-formed whatever its name.
 */
function nameAttribute(attrs) {
  if (attrs === '') return null;
  let name = null;
  let first = null; // the name of the first attribute, and of those after it: a tag seldom has more than one
  let more = null;
  ATTRIBUTE.lastIndex = 0;
  for (let m; (m = ATTRIBUTE.exec(attrs));) {
    const value = attributeValue(m[2] ?? m[3]);
    if (first === null) first = m[1];
    else if (m[1] === first || (more !== null && more.includes(m[1]))) throw notWellFormed(`the attribute ${m[1]} twice`);
    else (more ??= []).push(m[1]);
    if (m[1] === 'name') name = value;
    else if (m[1].charCodeAt(0) === 120 && m[1].startsWith('xml')) checkReserved(m[1], value);
  }
  return name;
}

const nameNotRead = (name) => new JazminValidationError(`XML name '${name}' is not read: a name has the letters A-Z and a-z, digits, '_', '.' and '-', and no prefix (a column of another name is <field name="...">)`);
// What would be a name if a name had colons and characters outside ASCII, and a tag made of such names: only to say
// which name is not read, where a tag is refused.
const WIDER_NAME = /[A-Za-z_:\u0080-\uFFFF][\w.:\u0080-\uFFFF-]*/g;
const WIDER_TAG = /^<\/?[A-Za-z_:\u0080-\uFFFF][\w.:\u0080-\uFFFF-]*(?:[ \t\r\n]+[A-Za-z_:\u0080-\uFFFF][\w.:\u0080-\uFFFF-]*[ \t\r\n]*=[ \t\r\n]*(?:"[^"<]*"|'[^'<]*'))*[ \t\r\n]*\/?>$/;
const READ_NAME = /^(?:xmlns:|xml:)?[A-Za-z_][\w.-]*$/;
const ELEMENT_NAME = /^[A-Za-z_][\w.-]*$/;

/** Why the tag `text`, which TAG does not take, is refused: for a name that is not read, or as no XML. */
function refusedTag(text) {
  if (WIDER_TAG.test(text)) {
    const names = text.replace(/"[^"]*"|'[^']*'/g, '""').match(WIDER_NAME); // the element's name, then its attributes'
    const at = names.findIndex((name, i) => !(i === 0 ? ELEMENT_NAME : READ_NAME).test(name));
    if (at >= 0) return nameNotRead(names[at]);
  }
  return malformed();
}

// The XML declaration, which stands before everything else: version 1.0, then an encoding and standalone if given.
const DECLARATION = /^xml[ \t\r\n]+version[ \t\r\n]*=[ \t\r\n]*(?:"1\.0"|'1\.0')(?:[ \t\r\n]+encoding[ \t\r\n]*=[ \t\r\n]*(?:"[A-Za-z][\w.-]*"|'[A-Za-z][\w.-]*'))?(?:[ \t\r\n]+standalone[ \t\r\n]*=[ \t\r\n]*(?:"(?:yes|no)"|'(?:yes|no)'))?[ \t\r\n]*$/;
const INSTRUCTION = /^([A-Za-z_][\w.-]*)(?:[ \t\r\n]|$)/;
const WIDER_INSTRUCTION = /^([A-Za-z_:\u0080-\uFFFF][\w.:\u0080-\uFFFF-]*)(?:[ \t\r\n]|$)/;
// A line end as XML reads it (XML 1.0, 2.11): CR LF and CR in the text are a line feed, in character data and in CDATA.
// One written as a character reference (&#xD;) is not text here, and is kept.
const lineEnds = (text) => (text.includes('\r') ? text.replace(/\r\n?/g, '\n') : text);
// In an attribute's value a tab and a line end in the text are each a space, and CR LF is one (3.3.3).
const NOT_PLAIN_VALUE = /[&\t\n\r\x00-\x08\x0B\x0C\x0E-\x1F\uFFFE\uFFFF]/;
function attributeValue(text) {
  if (!NOT_PLAIN_VALUE.test(text)) return text; // most values
  if (NOT_XML.test(text)) throw notXmlCharacter();
  return unescape(/[\t\n\r]/.test(text) ? text.replace(/\r\n|[\t\n\r]/g, ' ') : text);
}
// A tag: its name, then its attributes (a name, =, a value in quotes that has no < in it), each after white space.
const TAG = /^<(\/?)([A-Za-z_][\w.-]*)((?:[ \t\r\n]+(?:xmlns:|xml:)?[A-Za-z_][\w.-]*[ \t\r\n]*=[ \t\r\n]*(?:"[^"<]*"|'[^'<]*'))*)[ \t\r\n]*(\/?)>$/;
const LT = 60;
const GT = 62;
const DOUBLE_QUOTE = 34;
const SINGLE_QUOTE = 39;
// Markup that is not an element: [what opens it, what closes it]. A document type declaration is refused where it
// opens, so it has no end here.
const MARKUP = [['<!--', '-->'], ['<?', '?>'], ['<![CDATA[', ']]>'], ['<!DOCTYPE', '>']].map(([open, close]) => [Buffer.from(open), Buffer.from(close)]);
const [[COMMENT], [INSTRUCTION_OPEN], [CDATA], [DOCTYPE]] = MARKUP;
const BYTE_ORDER_MARK = Buffer.from([0xef, 0xbb, 0xbf]);

/** Whether `bytes` at `at` starts with `prefix`: 1 it does, 0 it does not, -1 they end before that is known. */
function startsWith(bytes, at, prefix) {
  for (let k = 0; k < prefix.length; k++) {
    if (at + k >= bytes.length) return -1;
    if (bytes[at + k] !== prefix[k]) return 0;
  }
  return 1;
}

const malformed = () => new JazminValidationError('Malformed XML');

// Bytes of an element name ([A-Za-z_][\w.-]*) and of the white space ASCII XML uses.
const NAME_START = new Uint8Array(256);
const NAME_PART = new Uint8Array(256);
for (let b = 0; b < 128; b++) {
  const c = String.fromCharCode(b);
  NAME_START[b] = /[A-Za-z_]/.test(c) ? 1 : 0;
  NAME_PART[b] = /[\w.-]/.test(c) ? 1 : 0;
}
const isSpace = (b) => b === 32 || b === 9 || b === 10 || b === 13;
/** Whether the bytes from `from` to `to`, which are of a tag's name (ASCII), are the name `name`. */
function isName(name, bytes, from, to) {
  if (name.length !== to - from) return false;
  for (let k = 0; k < name.length; k++) if (name.charCodeAt(k) !== bytes[from + k]) return false;
  return true;
}
const SLASH = 47;

/**
 * Rows of the canonical XML shape (root > row > field elements) from UTF-8 bytes that arrive in blocks: push() returns
 * the rows the bytes complete, each a Map from column position to its text, and keeps an unfinished token for the next
 * block. `names` lists the columns in the order they first appear. Text is decoded from the bytes into strings of its
 * own: text cut from a larger string would keep that string alive (see csv.js). This is intentionally a small parser
 * for tabular XML, not a general XML parser.
 */
export class XmlRowParser {
  names = [];
  #index = new Map();
  #pending = null; // the bytes of an unfinished token (a copy: the caller may reuse its block)
  #held = null; // the blocks that came after them and were not looked at yet (copies too)
  #heldLength = 0;
  #depth = 0;
  #open = [null, null, null, null]; // the name of the element that is open at each depth (1 the root, 2 a row, 3 a value)
  #first = true; // whether nothing was read yet: only there may the XML declaration stand
  #begun = false; // whether the first bytes were looked at for a byte order mark
  #rooted = false; // whether the root element was come to
  #record = null;
  #rows = 0; // the rows read so far
  #fieldName = null;
  #fieldText = '';
  #next = 0; // the column after the one the row's last value was of: the column its next value is likely of

  /** The rows `block` completes; `final` marks the end of the input. */
  push(block, final = false) {
    let bytes = block;
    if (this.#pending) {
      // A token is read from its first byte. One that is longer than a block (a long value, or a tag or a comment
      // that never ends) is looked at again only when as many bytes more have come as it had: at every block, its
      // bytes would be copied and read again each time, which is four times the work for twice the bytes.
      if (!final && this.#heldLength + block.length < this.#pending.length) {
        (this.#held ??= []).push(Buffer.from(block));
        this.#heldLength += block.length;
        return [];
      }
      bytes = Buffer.concat(this.#held ? [this.#pending, ...this.#held, block] : [this.#pending, block]);
      this.#pending = null;
      this.#held = null;
      this.#heldLength = 0;
    }
    const rows = [];
    let at = 0;
    if (!this.#begun) {
      // A byte order mark before everything else is passed over; anywhere else it is text.
      const mark = startsWith(bytes, 0, BYTE_ORDER_MARK);
      if (mark < 0 && !final) {
        this.#pending = Buffer.from(bytes);
        return rows;
      }
      this.#begun = true;
      if (mark === 1) at = BYTE_ORDER_MARK.length;
    }
    while (at < bytes.length) {
      const next = this.#token(bytes, at, final, rows);
      if (next < 0) {
        if (final) throw malformed();
        // The token's bytes are kept. When they are most of what the parser joined itself, they are kept where they
        // are; otherwise as a copy, for the caller may use its block again, and a few bytes must not hold many.
        const rest = bytes.subarray(at);
        this.#pending = bytes !== block && rest.length * 2 >= bytes.length ? rest : Buffer.from(rest);
        break;
      }
      this.#first = false;
      at = next;
    }
    if (final && this.#depth !== 0) throw new JazminValidationError('XML is not well-formed (unclosed elements)');
    if (final && !this.#rooted) throw notWellFormed('no root element');
    return rows;
  }

  /** Reads the token at `at`; returns where the next one starts, or -1 when it continues past the bytes. */
  #token(bytes, at, final, rows) {
    if (bytes[at] !== LT) {
      let end = bytes.indexOf(LT, at);
      if (end < 0) {
        if (!final) return -1; // more text may follow (an entity could be split)
        end = bytes.length;
      }
      // White space between elements (indentation) needs no string.
      let k = at;
      if (this.#depth !== 3) while (k < end && isSpace(bytes[k])) k++;
      if (k < end) this.#text(characterData(utf8Slice(bytes, at, end)));
      return end;
    }
    const simple = this.#simpleTag(bytes, at, rows);
    if (simple !== 0) return simple;
    for (const [open, close] of MARKUP) {
      const opens = startsWith(bytes, at, open);
      if (opens < 0) return -1;
      if (opens === 0) continue;
      // A document type declaration is not read (spec 10.3): what it could bring in is not looked at, and the
      // document is refused where it stands, before the root or anywhere else.
      if (open === DOCTYPE) throw new JazminValidationError('XML with a document type declaration (DOCTYPE) is not read');
      const end = bytes.indexOf(close, at + open.length);
      if (end < 0) return -1;
      const inside = utf8Slice(bytes, at + open.length, end);
      if (open === CDATA) this.#text(cdataText(inside));
      else if (NOT_XML.test(inside)) throw notXmlCharacter();
      else if (open === COMMENT) {
        if (inside.includes('--') || inside.endsWith('-')) throw notWellFormed('-- in a comment');
      } else if (open === INSTRUCTION_OPEN) {
        const target = INSTRUCTION.exec(inside);
        if (!target) {
          const wider = WIDER_INSTRUCTION.exec(inside);
          throw wider ? nameNotRead(wider[1]) : notWellFormed('a processing instruction with no name');
        }
        // The XML declaration is the first thing in a document or it is not one; XML 1.0 is what is read.
        if (target[1].toLowerCase() === 'xml' && !(this.#first && DECLARATION.test(inside))) throw notWellFormed('an XML declaration that is not the first thing, or not of XML 1.0');
      }
      return end + close.length;
    }
    // An element tag: up to the first '>' outside quoted attribute values.
    let quote = 0;
    let end = at + 1;
    for (; end < bytes.length; end++) {
      const b = bytes[end];
      if (quote) {
        if (b === quote) quote = 0;
      } else if (b === DOUBLE_QUOTE || b === SINGLE_QUOTE) quote = b;
      else if (b === GT) break;
    }
    if (end === bytes.length) return -1;
    const text = utf8Slice(bytes, at, end + 1);
    const tag = TAG.exec(text);
    if (!tag) throw refusedTag(text);
    if (tag[1] && (tag[3] || tag[4])) throw malformed(); // an end tag has a name and no more
    if (tag[1]) this.#end(tag[2], rows);
    else this.#start(tag[2], tag[3], tag[4] !== '', rows);
    return end + 1;
  }

  /**
   * A tag without attributes (<name>, </name>, <name/>), read from the bytes: most tags of tabular XML. Returns where
   * the next token starts, -1 when the tag continues past the bytes, or 0 for any other tag (read with TAG).
   */
  #simpleTag(bytes, at, rows) {
    let i = at + 1;
    if (i === bytes.length) return -1;
    const closing = bytes[i] === SLASH;
    if (closing) i++;
    if (i === bytes.length) return -1;
    if (!NAME_START[bytes[i]]) return 0;
    const nameStart = i;
    while (i < bytes.length && NAME_PART[bytes[i]]) i++;
    const nameEnd = i;
    while (i < bytes.length && isSpace(bytes[i])) i++;
    if (i === bytes.length) return -1;
    let selfClosing = false;
    if (bytes[i] === SLASH) {
      if (closing) return 0; // </name/> is no tag: TAG says so
      if (i + 1 === bytes.length) return -1;
      if (bytes[i + 1] !== GT) return 0;
      selfClosing = true;
      i++;
    } else if (bytes[i] !== GT) return 0;
    // The name is most often one that is held already: in an end tag the open element's, as in XML it must be, and
    // in a start tag the name of the rows, or of the column after the last one. Then no string is made of the bytes.
    const likely = closing ? (this.#depth > 0 ? this.#open[this.#depth] : null)
      : this.#depth === 2 ? this.names[this.#next] : this.#depth === 1 ? this.#open[2] : null;
    const name = likely != null && isName(likely, bytes, nameStart, nameEnd) ? likely : latin1Slice(bytes, nameStart, nameEnd);
    if (closing) this.#end(name, rows);
    else this.#start(name, '', selfClosing, rows);
    return i + 1;
  }

  /** Text as an XML reader gives it: character data that is not white space alone outside a value, or a CDATA section. */
  #text(text) {
    if (this.#depth === 3) this.#fieldText += text;
    // Outside a field there is only white space, which is not given here; CDATA is text whatever is in it.
    else throw new JazminValidationError('Unexpected text in XML');
  }

  /** A start tag, or the tag of an empty element. */
  #start(tag, attrs, selfClosing, rows) {
    this.#depth++;
    if (this.#depth === 1) {
      // A document has one root: the rows of a second one are not this table's.
      if (this.#rooted) throw new JazminValidationError('XML is not well-formed (more than one root element)');
      this.#rooted = true;
    }
    if (this.#depth === 2) {
      this.#record = new Map();
      this.#next = 0;
    }
    const named = nameAttribute(attrs);
    if (this.#depth === 3) {
      this.#fieldName = tag === 'field' && named !== null ? named : tag;
      this.#fieldText = '';
    }
    if (this.#depth > 3) throw new JazminValidationError('XML is nested deeper than root > row > field');
    if (selfClosing) this.#ended(rows);
    else this.#open[this.#depth] = tag;
  }

  /** An end tag: it ends the element that is open, by its name. */
  #end(tag, rows) {
    if (this.#depth === 0) throw notWellFormed(`an end tag </${tag}> with no element open`);
    const open = this.#open[this.#depth];
    if (open !== tag) throw notWellFormed(`the end tag </${tag}> where </${open}> is due`);
    this.#ended(rows);
  }

  /** The element at this depth is at its end: a value of the row, or a row. */
  #ended(rows) {
    if (this.#depth === 3) {
      let at = this.#index.get(this.#fieldName);
      if (at === undefined) {
        at = this.names.length;
        this.#index.set(this.#fieldName, at);
        this.names.push(this.#fieldName);
      }
      // A column has one value in a row: of two elements, neither is the one to drop without a word (spec 10.3).
      if (this.#record.has(at)) throw new JazminValidationError(`XML row ${this.#rows + 1} has more than one element for column '${this.#fieldName}'`);
      this.#record.set(at, this.#fieldText);
      this.#next = at + 1;
    } else if (this.#depth === 2) {
      rows.push(this.#record);
      this.#rows++;
    }
    this.#depth--;
  }
}

const xmlPlace = (n, name) => `XML row ${n + 1}, column '${name}'`;

/**
 * An element's text as a value of its column (spec 10.3): the forms CSV reads a value of the type from (10.2), and no
 * others. `n` is the row, from 0. An empty element is the text of no characters, so it is no number.
 */
export const xmlValue = (column, text, n) => textAs(column, text, n, xmlPlace, 'XML');

/** A positional record of the row `n` (from 0) as an object of `columns`. */
export function xmlObject(columns, record, n) {
  const out = {};
  for (let i = 0; i < columns.length; i++) setField(out, columns[i].name, xmlValue(columns[i], record[i] ?? null, n));
  return out;
}

/** A row (column position -> text) as a positional record over the first `width` columns. */
export const xmlRecord = (row, width) => Array.from({ length: width }, (_, i) => (row.has(i) ? row.get(i) : null));

/**
 * The rows of an XML file of the canonical shape, without loading it: it is read a block at a time. Each row is a
 * Map from column position to its text; `names` (filled as rows are read) holds the columns in order of appearance.
 * A file whose bytes are not UTF-8 text is refused (spec 10.3).
 */
export function* readXmlRows(path, { blockSize = 1 << 20, names = [] } = {}) {
  const parser = new XmlRowParser();
  parser.names = names;
  const utf8 = new Utf8Check('XML');
  const fd = fs.openSync(path, 'r');
  try {
    const block = Buffer.allocUnsafe(blockSize);
    let position = 0;
    for (;;) {
      const read = fs.readSync(fd, block, 0, blockSize, position);
      position += read;
      for (const text of utf8.push(block.subarray(0, read), read === 0)) yield* parser.push(text, false);
      if (read === 0) {
        yield* parser.push(block.subarray(0, 0), true);
        return;
      }
    }
  } finally {
    fs.closeSync(fd);
  }
}

/**
 * Parses the canonical XML shape (root > row > field elements) into { columns, rows }.
 * This is intentionally a small parser for tabular XML, not a general XML parser.
 */
export function parseXml(text, { inferTypes = true } = {}) {
  // Half a surrogate pair is no character: as bytes it would become U+FFFD, another character.
  if (!text.isWellFormed()) throw notXmlCharacter();
  const parser = new XmlRowParser();
  const rows = parser.push(Buffer.from(text, 'utf8'), true);
  const positional = rows.map((row) => xmlRecord(row, parser.names.length));
  const columns = inferTextColumns(parser.names, positional, inferTypes);
  return { columns, rows: positional.map((record, n) => xmlObject(columns, record, n)) };
}
