// Owner-side tools for online grants (spec section 7.7): a key service issues unlock tokens.
import { JazminAccessExpiredError, JazminValidationError } from './errors.js';
import { toMs } from './expiry.js';
import { encodeUnlockToken, parseAnyKey } from './keys.js';
import { encodeFileUnlockToken } from './locks.js';
import { JazminReader, OWNER_GRANTS, OWNER_LOCKS } from './reader.js';
import { DRAFT_MAGIC, FLAG_ACCESS, FLAG_APPENDED, FLAG_ENCRYPTED, FLAG_PASSWORD, MAGIC, PREAMBLE_SIZE } from './constants.js';
import { JazminFormatError } from './errors.js';
import fs from 'node:fs';
import { openFileSync } from './open-retry.js';

function ownerGrants(path, ownerKey, need = 'Unlock tokens exist only for access-controlled files, and need the owner key') {
  const reader = new JazminReader(path, { key: ownerKey });
  try {
    const owner = reader[OWNER_GRANTS];
    if (!owner) throw new JazminValidationError(need);
    return { grants: owner.grants };
  } finally {
    reader.close();
  }
}

/**
 * The access key a shared file grants, found by its id (or by the key itself) in the grant list: for example to derive
 * the grant of the person who sent a file back (spec 7.8). Owner key required.
 */
export function accessKeyOf(path, ownerKey, accessKey) {
  const keyId = typeof accessKey === 'string' && /^[0-9a-f]{16}$/.test(accessKey) ? accessKey : parseAnyKey(accessKey).id;
  const { grants } = ownerGrants(path, ownerKey, 'Access keys are listed only in access-controlled files, and only for the owner key');
  const grant = grants.find((g) => g.accessKey.id === keyId);
  if (!grant) throw new JazminValidationError(`Key ${keyId} has no grant in this file`);
  return grant.accessKey;
}

/**
 * Lists the unlock tokens of a file's online grants, for a key service that stores them:
 * [{ keyId, label?, expires?, token }]. Owner key required. Tokens stay valid across updates and
 * appends of the file; a grant's token stops being issued (issueUnlockToken) once it expires.
 */
export function listUnlockTokens(path, ownerKey) {
  return ownerGrants(path, ownerKey).grants
    .filter((g) => g.mode === 'online' && g.share)
    .map((g) => ({
      keyId: g.accessKey.id,
      ...(g.label === undefined ? {} : { label: g.label }),
      ...(g.expires ? { expires: g.expires } : {}),
      token: encodeUnlockToken(Buffer.from(g.share, 'base64')),
    }));
}

/**
 * What a key service calls before handing a token to a user: returns the unlock token for an
 * online grant if it exists and has not expired at `now`, otherwise throws.
 * `accessKey` may be the key, its text, or its id (hex).
 */
export function issueUnlockToken(path, ownerKey, accessKey, { now } = {}) {
  const keyId = typeof accessKey === 'string' && /^[0-9a-f]{16}$/.test(accessKey) ? accessKey : parseAnyKey(accessKey).id;
  const grant = ownerGrants(path, ownerKey).grants.find((g) => g.accessKey.id === keyId);
  if (!grant) throw new JazminValidationError(`Key ${keyId} has no grant in this file`);
  if (grant.mode !== 'online') throw new JazminValidationError(`Key ${keyId} is an offline grant - it needs no unlock token`);
  if (grant.expires !== undefined) { // present: must read as a date and not be past; absent is a non-expiring grant
    const expires = Date.parse(grant.expires); // an unreadable or empty date counts as expired - fail closed
    if (!(Number.isFinite(expires) && toMs(now) <= expires)) {
      throw new JazminAccessExpiredError(`Access for key ${keyId} expired at ${grant.expires}`);
    }
  }
  return encodeUnlockToken(Buffer.from(grant.share, 'base64'));
}

/**
 * Lists the unlock tokens of a file's online locks (spec 6.8.1), for a key service that stores them instead of the
 * owner key: [{ lockId, kind, keyService?, token }] (keyService: the lock's own, spec 6.8.2). Owner key required.
 */
export function listFileUnlockTokens(path, ownerKey) {
  const reader = new JazminReader(path, { key: ownerKey });
  try {
    const locks = reader[OWNER_LOCKS];
    if (!locks) throw new JazminValidationError('File unlock tokens exist only for access-controlled files, and need the owner key');
    return [...locks.values()].filter((l) => l.secret).sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))
      .map((l) => ({ lockId: l.id, kind: l.kind, ...(l.keyService ? { keyService: l.keyService } : {}), token: encodeFileUnlockToken(l.secret) }));
  } finally {
    reader.close();
  }
}

/**
 * What a key service hands a person who passed its checks (sign-in, 2FA, their grant): the unlock token (jzf1-...) of
 * an online lock of the file's stored files (spec 6.8.1); `reader.unlock(lockId, { unlockToken })` opens the lock with
 * it. Owner key required. The token stays the same across updates and appends, and when the lock's password changes.
 */
export function issueFileUnlockToken(path, ownerKey, lockId) {
  const reader = new JazminReader(path, { key: ownerKey });
  try {
    const locks = reader[OWNER_LOCKS];
    if (!locks) throw new JazminValidationError('File unlock tokens exist only for access-controlled files, and need the owner key');
    const lock = locks.get(lockId);
    if (!lock) throw new JazminValidationError(`No lock '${lockId}' in this file`);
    if (!lock.secret) throw new JazminValidationError(`Lock '${lockId}' is a password lock: it has no unlock token`);
    return encodeFileUnlockToken(lock.secret);
  } finally {
    reader.close();
  }
}

/**
 * Reads what can be known about a file without a key (the preamble): its id - which, with an
 * access key's id, is what a client sends to a key service - and which features it uses.
 */
export function inspect(path) {
  const fd = openFileSync(path, 'r'); // waits briefly on Windows while the file is replaced
  try {
    const preamble = Buffer.alloc(PREAMBLE_SIZE);
    const complete = fs.readSync(fd, preamble, 0, PREAMBLE_SIZE, 0) === PREAMBLE_SIZE;
    if (complete && preamble.subarray(0, 4).equals(DRAFT_MAGIC)) {
      throw new JazminFormatError('This file uses a pre-release JAZMIN draft format. Write it again from its source data.');
    }
    if (!complete || !preamble.subarray(0, 4).equals(MAGIC)) throw new JazminFormatError('Not a JAZMIN file (bad magic)');
    const flags = preamble.readUInt16LE(4);
    return {
      fileId: preamble.subarray(8, 24).toString('hex'),
      version: '1.0', // the magic names the major version; later additions are reader/writer features
      encrypted: (flags & FLAG_ENCRYPTED) !== 0,
      passwordProtected: (flags & FLAG_PASSWORD) !== 0,
      accessControlled: (flags & FLAG_ACCESS) !== 0,
      appended: (flags & FLAG_APPENDED) !== 0,
    };
  } finally {
    fs.closeSync(fd);
  }
}
