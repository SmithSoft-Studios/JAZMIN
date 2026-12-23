// Shared conversions between typed values and their text form (used by CSV and XML).
import { isUtf8 } from 'node:buffer';
import { isDecimalText } from '../decimal.js';
import { JazminValidationError } from '../errors.js';

/**
 * How many bytes the character has that begins at `from` and is cut by the end of the bytes at `to`, one to three
 * bytes on; 0 when the bytes there cannot begin a character (they are then not UTF-8, whatever follows). The bytes
 * after the first are ones that stand inside a character (80 to BF).
 */
function cutCharacter(bytes, from, to) {
  const first = bytes[from];
  if (first < 0xc2 || first > 0xf4) return 0; // C0, C1 and F5 to FF begin no character
  const length = first >= 0xf0 ? 4 : first >= 0xe0 ? 3 : 2;
  if (to - from >= length) return 0; // whole, or more bytes than it has
  if (to - from > 1) {
    // The second byte of some characters has a narrower range: no longer form than the shortest (E0, F0), no
    // surrogate (ED), nothing past U+10FFFF (F4).
    const second = bytes[from + 1];
    if (second < (first === 0xe0 ? 0xa0 : first === 0xf0 ? 0x90 : 0x80) || second > (first === 0xed ? 0x9f : first === 0xf4 ? 0x8f : 0xbf)) return 0;
  }
  return length;
}

/**
 * Holds the bytes of a file that is read to UTF-8 (spec 10.2, 10.3), a block at a time. Decoded the usual way, a byte
 * that is none of UTF-8 becomes U+FFFD, and a file saved in another encoding is imported as other text than it holds,
 * with no error: such a file is refused. A character that the end of a block cuts is held until its other bytes come,
 * so what is read is only ever bytes that were looked at, and the answer is the same wherever the blocks end. Bytes
 * are refused as soon as they cannot be UTF-8, as a strict decoder refuses them: only that the input ends inside a
 * character is known at its end.
 */
export class Utf8Check {
  #format;
  #held = Buffer.alloc(4); // the first bytes of a character that the end of a block cut
  #have = 0;
  #want = 0; // how many bytes more that character has

  /** `format`: what the file is, for the message ('CSV', 'XML'). */
  constructor(format) {
    this.#format = format;
  }

  /**
   * The bytes that `block` makes ready to be read, in order: the character that the end of the block before cut (a
   * copy), and `block` up to a character that its own end cuts. Throws when the bytes cannot be UTF-8 text; `final`
   * marks the end of the input.
   */
  push(block, final = false) {
    const ready = [];
    let from = 0;
    let to = block.length;
    if (this.#want > 0) {
      from = Math.min(this.#want, to);
      block.copy(this.#held, this.#have, 0, from);
      this.#have += from;
      this.#want -= from;
      if (this.#want === 0) {
        const character = Buffer.from(this.#held.subarray(0, this.#have));
        if (!isUtf8(character)) throw this.#refused();
        ready.push(character);
      } else {
        // Still cut: the bytes that came must be ones a character has after its first.
        for (let i = this.#have - from; i < this.#have; i++) if ((this.#held[i] & 0xc0) !== 0x80) throw this.#refused();
        if (cutCharacter(this.#held, 0, this.#have) === 0) throw this.#refused();
      }
    }
    if (this.#want === 0) {
      // The first byte of a character says how many bytes it has. When it is one of the block's last three and
      // they are too few, the character is cut: it is held, and looked at when the rest has come.
      for (let i = to - 1; i >= from && i >= to - 3; i--) {
        const byte = block[i];
        if (byte < 0x80) break;
        if (byte < 0xc0) continue; // a byte inside a character
        const length = cutCharacter(block, i, to);
        if (length > 0) {
          block.copy(this.#held, 0, i, to);
          this.#have = to - i;
          this.#want = length - this.#have;
          to = i;
        }
        break;
      }
      const text = block.subarray(from, to);
      if (!isUtf8(text)) throw this.#refused();
      if (text.length > 0) ready.push(text);
    }
    if (final && this.#want > 0) throw this.#refused(); // the input ends inside a character
    return ready;
  }

  #refused() {
    return new JazminValidationError(`${this.#format} is not UTF-8 text`);
  }
}

/** Text form of a non-null value (lists and objects, given their `column` definition, as JSON). */
export function valueToText(type, value, column) {
  switch (type) {
    case 'datetime': return value.toISOString();
    case 'binary': return Buffer.from(value).toString('base64');
    case 'json': return JSON.stringify(value);
    case 'list':
    case 'object': return nestedJson(column, value);
    default: return String(value);
  }
}

/**
 * JSON literal for a value (exact for int and decimal, which may exceed double precision). A list or object needs its
 * `column` definition: its items and fields are written in the forms of their types (spec 10.1).
 */
export function valueToJson(type, value, column) {
  if (value === null || value === undefined) return 'null';
  switch (type) {
    case 'int':
    case 'decimal': return String(value);
    case 'float': return Number.isFinite(value) ? JSON.stringify(value) : 'null';
    case 'datetime': return JSON.stringify(value.toISOString());
    case 'binary': return JSON.stringify(Buffer.from(value).toString('base64'));
    case 'list':
    case 'object': return nestedJson(column, value);
    default: return JSON.stringify(value);
  }
}

/** A list or object value as JSON: every field in position order, nulls written. */
export function nestedJson(column, value) {
  if (value === null || value === undefined) return 'null';
  if (column.type === 'list') {
    let out = '[';
    for (let i = 0; i < value.length; i++) out += (i ? ',' : '') + valueToJson(column.item.type, value[i], column.item);
    return `${out}]`;
  }
  if (column.type === 'object') {
    let out = '{';
    column.fields.forEach((f, i) => {
      out += `${i ? ',' : ''}${JSON.stringify(f.name)}:${valueToJson(f.type, Object.hasOwn(value, f.name) ? value[f.name] : null, f)}`;
    });
    return `${out}}`;
  }
  return valueToJson(column.type, value, column);
}

const INT = /^-?\d+$/;
const FLOAT = /^-?(\d+\.?\d*|\.\d+)([eE][-+]?\d+)?$/;
const BOOL = /^(true|false)$/i;

/** The type a present text value is inferred as: int, float, bool, or string. */
export const textType = (v) => (INT.test(v) ? 'int' : FLOAT.test(v) ? 'float' : BOOL.test(v) ? 'bool' : 'string');

const digitsEnd = (bytes, i, end) => {
  while (i < end && bytes[i] >= 48 && bytes[i] <= 57) i++;
  return i;
};

/** textType() of a value from its UTF-8 bytes, without decoding it (the same answers, checked by a test). */
export function textTypeOfBytes(bytes, start, end) {
  let i = start < end && bytes[start] === 45 ? start + 1 : start; // '-'
  const whole = digitsEnd(bytes, i, end);
  if (whole > i && whole === end) return 'int';
  // float: -?(\d+\.?\d*|\.\d+)([eE][-+]?\d+)?
  let float = true;
  if (whole > i) {
    i = whole;
    if (i < end && bytes[i] === 46) i = digitsEnd(bytes, i + 1, end);
  } else if (i < end && bytes[i] === 46 && digitsEnd(bytes, i + 1, end) > i + 1) i = digitsEnd(bytes, i + 1, end);
  else float = false;
  if (float && i < end && (bytes[i] === 101 || bytes[i] === 69)) {
    i++;
    if (i < end && (bytes[i] === 43 || bytes[i] === 45)) i++;
    const exponent = digitsEnd(bytes, i, end);
    float = exponent > i;
    i = exponent;
  }
  if (float && i === end) return 'float';
  // bool: true or false, in any case (ASCII letters differ from their capitals by 0x20 only)
  const n = end - start;
  if (n === 4 || n === 5) {
    const word = n === 4 ? 'true' : 'false';
    let k = 0;
    while (k < n && (bytes[start + k] | 0x20) === word.charCodeAt(k)) k++;
    if (k === n) return 'bool';
  }
  return 'string';
}

/**
 * Infers column types from text records (positional; null or a missing field = absent), one record at a time, so a
 * file can be read without loading it. A column is int/float/bool only when every present value matches; otherwise
 * it stays string.
 */
export class TextColumnInference {
  #names;
  #inferTypes;
  #types;
  #nullable;

  constructor(names, inferTypes = true) {
    this.#names = names;
    this.#inferTypes = inferTypes;
    this.#types = new Array(names.length).fill(null);
    this.#nullable = new Array(names.length).fill(false);
  }

  add(record) {
    for (let i = 0; i < this.#names.length; i++) {
      const v = record[i];
      if (v === null || v === undefined) this.#nullable[i] = true;
      else if (this.#types[i] !== 'string') this.#merge(i, this.#inferTypes ? textType(v) : 'string'); // a string column stays one
    }
  }

  /** add() for a record whose present values are given as their types (textType), as the CSV file reader finds them. */
  addTypes(types) {
    for (let i = 0; i < this.#names.length; i++) {
      const t = types[i];
      if (t === null || t === undefined) this.#nullable[i] = true;
      else if (this.#types[i] !== 'string') this.#merge(i, this.#inferTypes ? t : 'string');
    }
  }

  /** A column first seen after `nullable` (some records came before it): XML rows name their columns. */
  grow(name, nullable) {
    this.#names = [...this.#names, name];
    this.#types.push(null);
    this.#nullable.push(nullable);
  }

  get width() {
    return this.#names.length;
  }

  #merge(i, t) {
    const type = this.#types[i];
    if (type === null) this.#types[i] = t;
    else if (type !== t) this.#types[i] = (type === 'int' && t === 'float') || (type === 'float' && t === 'int') ? 'float' : 'string';
  }

  columns() {
    return this.#names.map((name, i) => ({ name, type: this.#types[i] ?? 'string', nullable: this.#nullable[i] }));
  }
}

/** inferTextColumns for records that are all at hand (see TextColumnInference). */
export function inferTextColumns(names, rows, inferTypes) {
  const inference = new TextColumnInference(names, inferTypes);
  for (const row of rows) inference.add(row);
  return inference.columns();
}

const INT64_MIN = -(2n ** 63n);
const INT64_MAX = 2n ** 63n - 1n;

/** Where the digits 0 to 9 that begin at `i` end. */
function digitsEndOf(text, i) {
  for (const n = text.length; i < n; i++) {
    const c = text.charCodeAt(i);
    if (c < 48 || c > 57) break;
  }
  return i;
}

// What INT and FLOAT say, read a character at a time: a value of a file of any size goes through one of these.
function isIntText(text) {
  const start = text.charCodeAt(0) === 45 ? 1 : 0; // '-'
  return start < text.length && digitsEndOf(text, start) === text.length;
}

function isFloatText(text) {
  const n = text.length;
  let i = text.charCodeAt(0) === 45 ? 1 : 0;
  const whole = digitsEndOf(text, i);
  if (whole > i) {
    i = whole;
    if (text.charCodeAt(i) === 46) i = digitsEndOf(text, i + 1); // '.'
  } else if (text.charCodeAt(i) === 46 && digitsEndOf(text, i + 1) > i + 1) i = digitsEndOf(text, i + 1);
  else return false;
  const e = text.charCodeAt(i);
  if (e === 101 || e === 69) {
    const sign = text.charCodeAt(++i);
    if (sign === 43 || sign === 45) i++;
    const exponent = digitsEndOf(text, i);
    if (exponent === i) return false;
    i = exponent;
  }
  return i === n;
}

/** The two digits at `at` as a number, or -1. */
function twoDigits(text, at) {
  const a = text.charCodeAt(at) - 48;
  const b = text.charCodeAt(at + 1) - 48;
  return a >= 0 && a <= 9 && b >= 0 && b <= 9 ? a * 10 + b : -1; // past the end, neither is a digit
}

const DAYS_IN_MONTH = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

/**
 * A date and time as CSV has it (spec 10.2), in milliseconds since 1970, or undefined for any other text: a date
 * (`2026-03-14`, `2026-03`, `2026`), which is midnight UTC, and after it, if any, `T`, a time (`22:00`,
 * `22:00:00`, `22:00:00.000`) and `Z` or an offset (`+02:00`). A time with no `Z` and no offset is not one: what
 * it means would depend on the computer's time zone. The day is one its month has.
 */
export function dateTimeMs(text) {
  const n = text.length;
  const century = twoDigits(text, 0);
  const years = twoDigits(text, 2);
  if (century < 0 || years < 0) return undefined;
  const year = century * 100 + years;
  let at = 4;
  let month = 1;
  let day = 1;
  if (text.charCodeAt(at) === 45) { // '-'
    month = twoDigits(text, at + 1);
    at += 3;
    if (text.charCodeAt(at) === 45) {
      day = twoDigits(text, at + 1);
      at += 3;
    }
  }
  if (month < 1 || month > 12 || day < 1) return undefined;
  if (day > DAYS_IN_MONTH[month - 1] && !(day === 29 && month === 2 && year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0))) return undefined;
  // Days since 1970-01-01 (the civil-from-days arithmetic, with March as the first month of the year).
  const y = month <= 2 ? year - 1 : year;
  const era = Math.floor(y / 400);
  const yearOfEra = y - era * 400;
  const dayOfYear = Math.floor((153 * ((month + 9) % 12) + 2) / 5) + day - 1;
  const ms = (era * 146097 + yearOfEra * 365 + Math.floor(yearOfEra / 4) - Math.floor(yearOfEra / 100) + dayOfYear - 719468) * 86400000;
  if (at === n) return ms;
  const hour = twoDigits(text, at + 1);
  const minute = twoDigits(text, at + 4);
  if (text.charCodeAt(at) !== 84 || text.charCodeAt(at + 3) !== 58 || hour < 0 || hour > 23 || minute < 0 || minute > 59) return undefined; // 'T', ':'
  at += 6;
  let second = 0;
  let millis = 0;
  if (text.charCodeAt(at) === 58) {
    second = twoDigits(text, at + 1);
    if (second < 0 || second > 59) return undefined;
    at += 3;
    if (text.charCodeAt(at) === 46) { // '.': a fraction is of a second, so there is none with no seconds
      const end = digitsEndOf(text, at + 1);
      const digits = end - at - 1;
      if (digits < 1 || digits > 9) return undefined;
      // Digits after the third are dropped: a value in a file has whole milliseconds.
      for (let i = 0; i < 3; i++) millis = millis * 10 + (i < digits ? text.charCodeAt(at + 1 + i) - 48 : 0);
      at = end;
    }
  }
  let offset = 0;
  const zone = text.charCodeAt(at);
  if (zone === 90) at++; // 'Z'
  else if (zone === 43 || zone === 45) {
    const hours = twoDigits(text, at + 1);
    const minutes = twoDigits(text, at + 4);
    if (text.charCodeAt(at + 3) !== 58 || hours < 0 || hours > 23 || minutes < 0 || minutes > 59) return undefined;
    offset = (hours * 60 + minutes) * (zone === 45 ? -1 : 1);
    at += 6;
  } else return undefined;
  return at === n ? ms + ((hour * 60 + minute - offset) * 60 + second) * 1000 + millis : undefined;
}

// The value of a character of Base64 text, in either alphabet of RFC 4648, or -1.
const BASE64_VALUES = new Int8Array(128).fill(-1);
for (let i = 0; i < 64; i++) BASE64_VALUES['ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'.charCodeAt(i)] = i;
BASE64_VALUES[45] = 62; // '-'
BASE64_VALUES[95] = 63; // '_'

/**
 * The bytes of Base64 text as CSV has it (spec 10.2), or undefined for any other text: either alphabet of RFC 4648,
 * with its padding or with none. Nothing is passed over, as Buffer.from(text, 'base64') alone passes over what is
 * not Base64: white space, a character of neither alphabet, padding that is not the text's own, and a last
 * character with bits that no encoder leaves set.
 */
export function base64Bytes(text) {
  let end = text.length;
  while (end > 0 && text.charCodeAt(end - 1) === 61) end--; // '='
  const padding = text.length - end;
  if (padding > 2 || (padding > 0 && text.length % 4 !== 0) || end % 4 === 1) return undefined;
  let last = 0;
  for (let i = 0; i < end; i++) {
    const c = text.charCodeAt(i);
    if (c > 127 || (last = BASE64_VALUES[c]) < 0) return undefined;
  }
  if (end % 4 !== 0 && (last & (end % 4 === 2 ? 15 : 3)) !== 0) return undefined;
  return Buffer.from(text, 'base64');
}

/**
 * Text as a value of a column of a known type (spec 10.2): the forms of that type and no others. Text that is not of
 * the type is refused, and never made into another value (Number('') is 0, and Date.parse reads much that is no
 * date). `place(n, name)` names the record and the column for the error, and `format` what the text is of.
 */
export function textAs(column, text, n, place, format = 'CSV') {
  if (text === null || text === undefined) return null;
  const not = (wanted) => new JazminValidationError(`${place(n, column.name)}: not ${wanted}`);
  switch (column.type) {
    case 'string': return text;
    case 'int': {
      if (!isIntText(text)) throw not('a whole number that an int holds');
      const number = Number(text);
      if (Number.isSafeInteger(number)) return number;
      const whole = BigInt(text);
      if (whole < INT64_MIN || whole > INT64_MAX) throw not('a whole number that an int holds');
      return whole;
    }
    case 'float':
      if (isFloatText(text)) return Number(text); // every int is one of these too
      if (text === 'NaN') return NaN;
      if (text === 'Infinity') return Infinity;
      if (text === '-Infinity') return -Infinity;
      throw not('a number');
    case 'bool':
      if (text === 'true') return true;
      if (text === 'false') return false;
      if (!BOOL.test(text)) throw not('true or false');
      return text.length === 4;
    case 'decimal':
      if (!isDecimalText(text)) throw not('a decimal, such as -12.50');
      return text; // the writer reads it from its text
    case 'datetime': {
      const ms = dateTimeMs(text);
      if (ms === undefined) throw not('a date and time, such as 2026-03-14T22:00:00.000Z');
      return ms;
    }
    case 'binary': {
      const bytes = base64Bytes(text);
      if (!bytes) throw not('bytes as Base64 text');
      return bytes;
    }
    case 'json':
      try {
        return JSON.parse(text); // the text null is a null: a json column has no other null
      } catch {
        throw not('JSON text');
      }
    default:
      throw new JazminValidationError(`${format} column '${column.name}': a list or an object column is not read from ${format}`);
  }
}
