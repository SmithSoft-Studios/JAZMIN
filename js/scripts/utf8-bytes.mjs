// Bytes that are not UTF-8 text, and bytes at the edges of UTF-8 that are: what the CSV and the XML vectors put in a
// file (spec 10.2, 10.3). A file that is read is UTF-8 text; one with bytes that are not is refused, where decoding it
// the usual way would put U+FFFD in place of each and import other text than the file holds.

/** Each: what it is, and the bytes. No UTF-8 text has them. */
export const NOT_UTF8 = [
  ['a byte of Latin-1 (E9)', [0xe9]],
  ['two quotes of Windows-1252 (93 94)', [0x93, 0x94]],
  ['a byte from inside a character, alone (80)', [0x80]],
  ['a character of two bytes cut short (C3)', [0xc3]],
  ['a character of three bytes cut short (E2 82)', [0xe2, 0x82]],
  ['a character of four bytes cut short (F0 9F 98)', [0xf0, 0x9f, 0x98]],
  ['a character of two bytes whose second is none (C3 28)', [0xc3, 0x28]],
  ['a character of three bytes whose third is none (E2 82 28)', [0xe2, 0x82, 0x28]],
  ['a longer form of an ASCII character (C0 AF)', [0xc0, 0xaf]],
  ['a longer form of an ASCII character (C1 BF)', [0xc1, 0xbf]],
  ['U+0000 in two bytes, as Java writes it (C0 80)', [0xc0, 0x80]],
  ['a longer form in three bytes (E0 80 AF)', [0xe0, 0x80, 0xaf]],
  ['a longer form in four bytes (F0 80 80 AF)', [0xf0, 0x80, 0x80, 0xaf]],
  ['half a surrogate pair (ED A0 80)', [0xed, 0xa0, 0x80]],
  ['the other half of a pair (ED BF BF)', [0xed, 0xbf, 0xbf]],
  ['a surrogate pair as two characters of three bytes (ED A0 BD ED B8 80)', [0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80]],
  ['past the last character, U+10FFFF (F4 90 80 80)', [0xf4, 0x90, 0x80, 0x80]],
  ['a first byte past the last there is (F5 80 80 80)', [0xf5, 0x80, 0x80, 0x80]],
  ['a form of five bytes (F8 88 80 80 80)', [0xf8, 0x88, 0x80, 0x80, 0x80]],
  ['a byte no UTF-8 has (FE)', [0xfe]],
  ['a byte no UTF-8 has (FF)', [0xff]],
];

/** Each: what it is, and the bytes. They are UTF-8 text, and are read as the characters they are. */
export const UTF8 = [
  ['the first character of two bytes (C2 80)', [0xc2, 0x80]],
  ['the last character of two bytes (DF BF)', [0xdf, 0xbf]],
  ['the first character of three bytes (E0 A0 80)', [0xe0, 0xa0, 0x80]],
  ['the last character before the surrogates (ED 9F BF)', [0xed, 0x9f, 0xbf]],
  ['the first character after the surrogates (EE 80 80)', [0xee, 0x80, 0x80]],
  ['U+FFFD itself (EF BF BD)', [0xef, 0xbf, 0xbd]],
  ['a byte order mark that is not first (EF BB BF)', [0xef, 0xbb, 0xbf]],
  ['the first character of four bytes (F0 90 80 80)', [0xf0, 0x90, 0x80, 0x80]],
  ['the last character, U+10FFFF (F4 8F BF BF)', [0xf4, 0x8f, 0xbf, 0xbf]],
  ['text of three scripts and a character of four bytes', [...Buffer.from('na\u00efve \u65e5\u672c\u8a9e \u0440\u0443\u0441 \u{1F44B}', 'utf8')]],
];

/** The encodings a file is not read in: what each is, its name here, and the bytes of its byte order mark. */
export const OTHER_ENCODINGS = [
  ['UTF-16 little-endian', 'utf16le', 'FF FE'],
  ['UTF-16 big-endian', 'utf16be', 'FE FF'],
  ['UTF-32 little-endian', 'utf32le', 'FF FE 00 00'],
  ['UTF-32 big-endian', 'utf32be', '00 00 FE FF'],
];

/**
 * Text in UTF-16 or UTF-32 (`encoding`: a name of OTHER_ENCODINGS), as a list of bytes that begins with the
 * encoding's byte order mark. Such a file is not UTF-8: no encoding is found by a mark (spec 10.2).
 */
export function inEncoding(text, encoding) {
  const [wide, big] = [encoding.startsWith('utf32'), encoding.endsWith('be')];
  const units = [0xfeff, ...(wide ? Array.from(text, (character) => character.codePointAt(0)) : Array.from({ length: text.length }, (_, i) => text.charCodeAt(i)))];
  const size = wide ? 4 : 2;
  const out = Buffer.alloc(units.length * size);
  units.forEach((unit, i) => {
    if (wide && big) out.writeUInt32BE(unit, i * size);
    else if (wide) out.writeUInt32LE(unit, i * size);
    else if (big) out.writeUInt16BE(unit, i * size);
    else out.writeUInt16LE(unit, i * size);
  });
  return [...out];
}

/** The bytes of the parts, one after another: text as UTF-8, a list as the bytes it lists. */
export const bytes = (...parts) => Buffer.concat(parts.map((part) => (typeof part === 'string' ? Buffer.from(part, 'utf8') : Buffer.from(part))));
