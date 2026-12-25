import zlib from 'node:zlib';
import { crc32 } from './binary.js';
import { CODEC, ENVELOPE_SIZE, SECTION_ENCRYPTED } from './constants.js';
import { JazminError, JazminFormatError, JazminKeyError, JazminValidationError } from './errors.js';
import { decrypt, encrypt, opens } from './keys.js';

const MAX_SECTION = 0xffffffff;
const MAX_PREALLOCATE = 64 * 1024 * 1024; // a damaged length cannot reserve more than this up front

function compress(codecId, raw, level, outputSize) {
  // outputSize: one output buffer of that size instead of 16 KB pieces joined into a copy (same bytes).
  const size = outputSize ? { chunkSize: Math.max(outputSize, 64) } : {};
  switch (codecId) {
    case CODEC.none:
      return raw;
    case CODEC.deflate:
      return zlib.deflateRawSync(raw, { level: level ?? 6, ...size });
    case CODEC.brotli:
      return zlib.brotliCompressSync(raw, {
        ...size,
        params: {
          [zlib.constants.BROTLI_PARAM_QUALITY]: level ?? 6,
          [zlib.constants.BROTLI_PARAM_SIZE_HINT]: raw.length,
        },
      });
    default:
      throw new JazminValidationError(`Unknown codec id ${codecId}`);
  }
}

// Node.js releases with the fix for CVE-2026-111497, an out-of-bounds write in the Brotli decoder (October 2026), by
// release line. Lines not listed are end of life and were never fixed (20.x and older, 23.x, 25.x); later lines have it.
const BROTLI_FIXED = new Map([[22, [22, 23, 4]], [24, [24, 22, 1]], [26, [26, 12, 1]]]);
const LAST_FIXED_LINE = 26;
let brotliChecked = false;

/**
 * Throws a JazminValidationError on a Node.js release whose Brotli decoder has CVE-2026-111497: a file from someone else
 * can hold Brotli sections built to reach that flaw. JAZMIN_ALLOW_BROTLI=1 says the fix was backported into the build
 * (some Linux distributions keep the version number). Internal: exported for tests.
 */
export function checkBrotliDecoder(version = process.versions.node, env = process.env) {
  if (env.JAZMIN_ALLOW_BROTLI === '1') return;
  const [major, minor, patch] = version.split('.').map(Number);
  const fixed = BROTLI_FIXED.get(major);
  const safe = major > LAST_FIXED_LINE || (fixed !== undefined && (minor > fixed[1] || (minor === fixed[1] && patch >= fixed[2])));
  if (!safe) {
    throw new JazminValidationError(`This file has Brotli sections, and the Brotli decoder of Node.js ${version} has a security flaw `
      + '(CVE-2026-111497) that a file made to exploit it can reach. Update Node.js to 22.23.4, 24.22.1 or 26.15.1 or later. '
      + 'If your build has the fix backported, set JAZMIN_ALLOW_BROTLI=1');
  }
}

function decompress(codecId, body, rawLength) {
  // One output buffer of the known size: no 16 KB pieces joined into a second copy (less garbage, faster). Output
  // beyond the declared length stops decompression, so a damaged length or payload cannot exhaust memory.
  const options = { chunkSize: Math.max(Math.min(rawLength + 1, MAX_PREALLOCATE), 64), maxOutputLength: Math.max(rawLength, 1) };
  switch (codecId) {
    case CODEC.none: return body;
    case CODEC.deflate: return zlib.inflateRawSync(body, options);
    case CODEC.brotli:
      if (!brotliChecked) {
        checkBrotliDecoder();
        brotliChecked = true;
      }
      return zlib.brotliDecompressSync(body, options);
    default: throw new JazminFormatError(`Unsupported codec id ${codecId}`);
  }
}

function aad(fileId, envelope, sectionId) {
  return Buffer.concat([fileId, envelope.subarray(0, 8), Buffer.from(sectionId, 'utf8')]);
}

/**
 * Builds one section: 16-byte envelope + payload.
 * Pipeline: raw -> compress -> (encrypt) -> CRC-32.
 */
export function encodeSection(raw, options) {
  const { envelope, body } = encodeSectionParts(raw, options);
  return Buffer.concat([envelope, body]);
}

/**
 * encodeSection without joining the parts: the section is `envelope` followed by `body`. `body` is `raw`
 * itself when compression did not help. `outputSize` sizes the compressor's single output buffer.
 */
export function encodeSectionParts(raw, { codec = 'deflate', level, key, fileId, sectionId, outputSize }) {
  let codecId = CODEC[codec];
  if (codecId === undefined) throw new JazminValidationError(`Unknown codec '${codec}'`);
  if (raw.length > MAX_SECTION) throw new JazminValidationError('Section exceeds 4 GiB');

  let body = compress(codecId, raw, level, outputSize);
  if (body.length >= raw.length) {
    codecId = CODEC.none; // compression did not help - store as-is
    body = raw;
  }

  const envelope = Buffer.alloc(ENVELOPE_SIZE);
  envelope[0] = codecId;
  envelope[1] = key ? SECTION_ENCRYPTED : 0;
  envelope.writeUInt32LE(raw.length, 4);
  if (key) body = encrypt(key, body, aad(fileId, envelope, sectionId));
  envelope.writeUInt32LE(body.length, 8);
  envelope.writeUInt32LE(crc32(body), 12);
  return { envelope, body };
}

/**
 * The section under another key and file id (key rotation, TASKS S-2): its CRC and the old key's authentication tag
 * are checked, and its stored payload is decrypted and encrypted again, not decompressed. The result has the same
 * length. `next` is { key, fileId } for the new file. Returns { envelope, body }.
 */
export function reencryptSection(section, { key, fileId, sectionId }, next) {
  if (section.length < ENVELOPE_SIZE) throw new JazminFormatError(`Section '${sectionId}' is truncated`);
  const envelope = Buffer.from(section.subarray(0, ENVELOPE_SIZE));
  const payloadLength = envelope.readUInt32LE(8);
  const body = section.subarray(ENVELOPE_SIZE);
  if (body.length !== payloadLength) throw new JazminFormatError(`Section '${sectionId}' is truncated`);
  if (crc32(body) !== envelope.readUInt32LE(12)) throw new JazminFormatError(`Section '${sectionId}' failed its CRC-32 check`);
  if (!(envelope[1] & SECTION_ENCRYPTED)) throw new JazminFormatError(`Section '${sectionId}' is not encrypted but the file is`);
  const plain = decrypt(key, body, aad(fileId, envelope, sectionId));
  const sealed = encrypt(next.key, plain, aad(next.fileId, envelope, sectionId));
  envelope.writeUInt32LE(sealed.length, 8);
  envelope.writeUInt32LE(crc32(sealed), 12);
  return { envelope, body: sealed }; // written one after the other: no copy joining them
}

/** Reads the payload length declared by an envelope. */
export function sectionPayloadLength(envelope) {
  return envelope.readUInt32LE(8);
}

/**
 * Internal (findKey): a check of whether a key opens a section, with its envelope, CRC and AAD worked out once. Returns
 * (key) => boolean, or null when the section isn't encrypted.
 */
export function sectionKeyCheck(section, { fileId, sectionId }) {
  if (section.length < ENVELOPE_SIZE) throw new JazminFormatError(`Section '${sectionId}' is truncated`);
  const envelope = section.subarray(0, ENVELOPE_SIZE);
  const payloadLength = envelope.readUInt32LE(8);
  const body = section.subarray(ENVELOPE_SIZE, ENVELOPE_SIZE + payloadLength);
  if (body.length !== payloadLength) throw new JazminFormatError(`Section '${sectionId}' is truncated`);
  if (crc32(body) !== envelope.readUInt32LE(12)) throw new JazminFormatError(`Section '${sectionId}' failed its CRC-32 check`);
  if ((envelope[1] & SECTION_ENCRYPTED) === 0) return null;
  const data = aad(fileId, envelope, sectionId);
  return (key) => opens(key, body, data);
}

/**
 * Verifies, decrypts and decompresses a section (envelope + payload). `plainFile`: the file has no key. All its
 * sections are stored as they are, so one that is marked as encrypted is damage: a format error, and no key is
 * missing (spec 11).
 */
export function decodeSection(section, { key, fileId, sectionId, plainFile = false }) {
  if (section.length < ENVELOPE_SIZE) throw new JazminFormatError(`Section '${sectionId}' is truncated`);
  const envelope = section.subarray(0, ENVELOPE_SIZE);
  const codecId = envelope[0];
  const encrypted = (envelope[1] & SECTION_ENCRYPTED) !== 0;
  const rawLength = envelope.readUInt32LE(4);
  const payloadLength = envelope.readUInt32LE(8);
  let body = section.subarray(ENVELOPE_SIZE, ENVELOPE_SIZE + payloadLength);
  if (body.length !== payloadLength) throw new JazminFormatError(`Section '${sectionId}' is truncated`);
  if (crc32(body) !== envelope.readUInt32LE(12)) throw new JazminFormatError(`Section '${sectionId}' failed its CRC-32 check`);

  if (key && !encrypted) {
    // Prevents a downgrade attack where an encrypted section is swapped for a plaintext one.
    throw new JazminFormatError(`Section '${sectionId}' is not encrypted but the file is`);
  }
  if (encrypted) {
    if (!key && plainFile) throw new JazminFormatError(`Section '${sectionId}' is marked as encrypted but the file is not`);
    if (!key) throw new JazminKeyError('This file is encrypted - supply a key or password');
    body = decrypt(key, body, aad(fileId, envelope, sectionId));
  }
  let raw;
  try {
    raw = decompress(codecId, body, rawLength);
  } catch (error) {
    if (error instanceof JazminError) throw error;
    throw new JazminFormatError(`Section '${sectionId}' could not be decompressed`);
  }
  if (raw.length !== rawLength) throw new JazminFormatError(`Section '${sectionId}' has the wrong decompressed length`);
  return raw;
}
