// Masked columns (spec 7.6.8): a column of a shared file shown masked until its lock (6.8.1) opens. The writer keeps it
// in a column group of its own, makes its shown column by a rule, and moves the rows not masked to its unmasked column.
import crypto from 'node:crypto';
import { MASKED_COLUMNS } from './constants.js';
import { JazminValidationError } from './errors.js';
import { compileFilter } from './filter.js';

export { MASKED_COLUMNS };

const GROUP_NAME = /^[A-Za-z0-9_.-]{1,64}$/;
const DOTS = '••••';
const SHOWN_TYPES = new Set(['string', 'int', 'float', 'decimal', 'datetime', 'bool']);

/** A masked column's group: "mask." and its name, or a name made from it when that isn't a valid group name. */
export function maskGroupName(column) {
  const plain = `mask.${column}`;
  return GROUP_NAME.test(plain) ? plain : `mask.${crypto.createHash('sha256').update(column, 'utf8').digest('hex').slice(0, 16)}`;
}

/**
 * The column group of a masked column's shown and unmasked columns (spec 7.6.8): granted with the masked group, not
 * locked, so a key without the masked column sees nothing of it. "<group>.open", or a name made from it when that isn't
 * a valid group name.
 */
export function openGroupName(group) {
  const plain = `${group}.open`;
  return GROUP_NAME.test(plain) ? plain : `mask.${crypto.createHash('sha256').update(group, 'utf8').digest('hex').slice(0, 16)}.open`;
}

/**
 * A mask's shown rule, checked: 'none' (no shown column), { last }, { first, last }, { keepFormat, last } or
 * { column } (the owner gives the shown values in that column).
 */
function normalizeShow(show, where) {
  if (show === undefined || show === 'none') return { kind: 'none' };
  if (show === null || typeof show !== 'object' || Array.isArray(show)) throw new JazminValidationError(`${where}: show is 'none', { last }, { first, last }, { keepFormat, last } or { column }`);
  const count = (n, name) => {
    if (!Number.isInteger(n) || n < 0 || n > 64) throw new JazminValidationError(`${where}: show.${name} must be a whole number from 0 to 64`);
    return n;
  };
  for (const name of Object.keys(show)) if (!['last', 'first', 'keepFormat', 'column'].includes(name)) throw new JazminValidationError(`${where}: unknown show option '${name}' (last, first, keepFormat, column)`);
  if (show.column !== undefined) {
    if (typeof show.column !== 'string' || Object.keys(show).length !== 1) throw new JazminValidationError(`${where}: show: { column } names the column the owner gives the shown values in, alone`);
    return { kind: 'column', column: show.column };
  }
  if (show.keepFormat !== undefined) {
    if (show.keepFormat !== true || show.first !== undefined) throw new JazminValidationError(`${where}: show: { keepFormat: true, last }`);
    return { kind: 'keepFormat', last: count(show.last ?? 4, 'last') };
  }
  if (show.first !== undefined) return { kind: 'firstLast', first: count(show.first, 'first'), last: count(show.last ?? 0, 'last') };
  if (show.last !== undefined) return { kind: 'last', last: count(show.last, 'last') };
  throw new JazminValidationError(`${where}: show needs last, first, keepFormat or column`);
}

/** The show rule as the owner directory keeps it (and as writers take it back). */
const showAsGiven = (rule) => (rule.kind === 'none' ? 'none' : rule.kind === 'column' ? { column: rule.column }
  : rule.kind === 'keepFormat' ? { keepFormat: true, last: rule.last } : rule.kind === 'firstLast' ? { first: rule.first, last: rule.last } : { last: rule.last });

const textOf = (value) => (value instanceof Date ? value.toISOString() : typeof value === 'bigint' ? value.toString() : String(value));
const WORD = /[\p{L}\p{N}]/u;
const isWordChar = (ch) => WORD.test(ch);
const SURROGATE = /[\uD800-\uDFFF]/;
const NOT_ASCII = /[^\x00-\x7F]/; // eslint-disable-line no-control-regex
const ASCII_WORDS = /[0-9A-Za-z]/g;
const WORDS = /[\p{L}\p{N}]/gu;
const DOT_CODE = 0x2022; // •
const MASK_BUFFER = new Uint16Array(4096); // keepFormat's output, reused: values up to this long make no array
const isWordAt = (text, i) => {
  const code = text.charCodeAt(i);
  return (code >= 48 && code <= 57) || (code >= 65 && code <= 90) || (code >= 97 && code <= 122) || (code >= 128 && WORD.test(text[i]));
};

/**
 * What a masked value shows, by its rule (null for none), by code points so a character is never split. Text without
 * surrogate pairs (nearly all) is masked by slicing, without an array per value.
 */
export function shownText(rule, value) {
  if (value === null || value === undefined) return null;
  const plain = textOf(value);
  if (!SURROGATE.test(plain)) {
    switch (rule.kind) {
      case 'last': return plain.length > rule.last ? DOTS + plain.slice(plain.length - rule.last) : DOTS;
      case 'firstLast': return plain.length > rule.first + rule.last ? plain.slice(0, rule.first) + DOTS + plain.slice(plain.length - rule.last) : DOTS;
      case 'keepFormat': {
        const at = plain.lastIndexOf('@');
        if (at > 0) return plain[0] + '•'.repeat(at - 1) + plain.slice(at); // an email: its domain kept
        // The last `last` letters and digits stay, other letters and digits are masked: one pass into a reused buffer.
        let keep = rule.last;
        const n = plain.length;
        if (n <= MASK_BUFFER.length) {
          for (let i = n - 1; i >= 0; i--) MASK_BUFFER[i] = !isWordAt(plain, i) || keep-- > 0 ? plain.charCodeAt(i) : DOT_CODE;
          return String.fromCharCode.apply(null, MASK_BUFFER.subarray(0, n));
        }
        let from = n; // a long value: the letters and digits before the first kept one, masked by a regex
        while (from > 0 && keep > 0) {
          from--;
          if (isWordAt(plain, from)) keep--;
        }
        const head = plain.slice(0, from);
        return head.replace(NOT_ASCII.test(head) ? WORDS : ASCII_WORDS, '•') + plain.slice(from);
      }
      default: return null;
    }
  }
  return shownCodePoints(rule, plain);
}

/** shownText by code points, for text with surrogate pairs (exported for tests). */
export function shownCodePoints(rule, plain) {
  const text = [...plain]; // by code points, so a character is never split
  switch (rule.kind) {
    case 'last': return text.length > rule.last ? DOTS + text.slice(text.length - rule.last).join('') : DOTS;
    case 'firstLast': return text.length > rule.first + rule.last ? text.slice(0, rule.first).join('') + DOTS + text.slice(text.length - rule.last).join('') : DOTS;
    case 'keepFormat': {
      const at = text.lastIndexOf('@');
      if (at > 0) return text[0] + '•'.repeat(at - 1) + text.slice(at).join(''); // an email: its domain kept
      let keep = rule.last;
      const out = new Array(text.length);
      for (let i = text.length - 1; i >= 0; i--) {
        if (!isWordChar(text[i])) out[i] = text[i];
        else if (keep > 0) {
          out[i] = text[i];
          keep--;
        } else out[i] = '•';
      }
      return out.join('');
    }
    default: return null;
  }
}

/**
 * A table's masks, checked: the columns that have `mask: { lock, show, rows }` (or masks a rewrite keeps, `kept`, by
 * column name). Returns { columns, masks, groups }: the columns with the shown and unmasked columns added (unless they
 * are there) and `mask` taken off; each mask { column, group, lock, show (rule), shown, unmasked, rows (filter) }; and
 * the masked groups as column groups ({ group: [column] }).
 */
export function tableMasks(columns, kept = []) {
  const masks = [];
  const out = columns.map((c) => {
    if (c?.mask === undefined) return c;
    const { mask, ...column } = c;
    masks.push({ ...mask, column: c.name, given: true });
    return column;
  });
  for (const k of kept) if (!masks.some((m) => m.column === k.column)) masks.push({ ...k, given: false });
  if (!masks.length) return { columns, masks: [], groups: {} };
  const names = new Set(out.map((c) => c?.name));
  const groups = {};
  const checked = masks.map((m) => {
    const where = `Column '${m.column}': mask`;
    if (m === null || typeof m !== 'object') throw new JazminValidationError(`${where} must be { lock, show, rows }`);
    for (const name of Object.keys(m)) {
      if (!['column', 'given', 'lock', 'show', 'rows', 'group', 'shown', 'unmasked', 'table', 'tableName', 'position', 'type'].includes(name)) throw new JazminValidationError(`${where}: unknown option '${name}' (lock, show, rows)`);
    }
    const column = out.find((c) => c.name === m.column);
    if (!column) throw new JazminValidationError(`${where}: no column '${m.column}'`);
    if (!SHOWN_TYPES.has(column.type ?? 'string')) throw new JazminValidationError(`${where}: a ${column.type} column can't be masked`);
    if (typeof m.lock !== 'string' || !m.lock) throw new JazminValidationError(`${where} needs the lock that opens it (one of locks)`);
    const show = normalizeShow(m.show, where);
    let shown;
    if (show.kind === 'column') {
      if (!names.has(show.column)) throw new JazminValidationError(`${where}: show.column '${show.column}' is not a column`);
      shown = show.column;
    } else if (show.kind !== 'none') {
      shown = m.shown ?? `${m.column}_shown`;
      if (!names.has(shown)) {
        out.push({ name: shown, type: 'string', nullable: true, description: `What a masked '${m.column}' value shows` });
        names.add(shown);
      } else if (m.given && m.shown === undefined) {
        throw new JazminValidationError(`${where}: a column '${shown}' is there already; name the column the shown values are made in with show: { column }, or rename it`);
      }
    }
    let unmasked;
    if (m.rows !== undefined || m.unmasked !== undefined) {
      unmasked = m.unmasked ?? `${m.column}_unmasked`;
      if (!names.has(unmasked)) {
        out.push({ name: unmasked, type: column.type, nullable: true, description: `'${m.column}' in the rows that aren't masked` });
        names.add(unmasked);
      } else if (m.given && m.unmasked === undefined) {
        throw new JazminValidationError(`${where}: a column '${unmasked}' is there already, for the rows that aren't masked: rename it`);
      }
    }
    const group = m.group ?? maskGroupName(m.column);
    groups[group] = [m.column];
    // The shown column the writer makes and the unmasked column go with the masked one: a group of their own, granted
    // with it. A shown column the owner fills (show: { column }) stays where the owner put it.
    const made = [show.kind === 'column' ? undefined : shown, unmasked].filter(Boolean);
    const open = made.length ? openGroupName(group) : undefined;
    if (open) groups[open] = made;
    return {
      column: m.column, group, lock: m.lock, show, shown, unmasked, given: m.given, ...(open ? { open } : {}),
      ...(m.rows !== undefined ? { rows: m.rows } : {}),
    };
  });
  return { columns: out, masks: checked, groups };
}

/**
 * Refuses a mask whose column groups have other columns, of any table (spec 7.6.8): keys would be given those columns
 * with the mask, or they would be locked with it. `tables`: each { name, masks (tableMasks), groups (its column groups
 * as given, without the masks'), kept (a rewrite or an append has it from the file) }. What a file has already stays, so
 * that files of earlier releases can still be changed.
 */
export function checkMaskGroups(tables) {
  const all = tables.flatMap((t) => t.masks.map((mask) => ({ mask, table: t, names: [mask.group, openGroupName(mask.group)] })));
  for (const { mask, table, names } of all) {
    const own = [[mask.column], [mask.show.kind === 'column' ? undefined : mask.shown, mask.unmasked]];
    const refuse = (name, other) => {
      throw new JazminValidationError(`Column '${mask.column}': mask: the column group '${name}' that it needs has other columns`
        + `${other.name ? `, in table '${other.name}'` : ''}: give that group another name`);
    };
    for (const other of tables) {
      names.forEach((name, i) => {
        if (!other.groups || !Object.hasOwn(other.groups, name)) return;
        const columns = other.groups[name];
        if (other === table && Array.isArray(columns) && columns.every((c) => own[i].includes(c))) return;
        // Beside a mask the file has, only what is new: but never in a group the mask's own columns would replace.
        if (mask.given || !other.kept || (other === table && own[i].some(Boolean))) refuse(name, other);
      });
    }
    // Another mask's groups: a column 'a.open' would have the group of what 'a' shows.
    if (mask.given) for (const o of all) if (o.mask !== mask) for (const name of names) if (o.names.includes(name)) refuse(name, o.table);
  }
}

/**
 * The masks as the owner directory keeps them (spec 7.6.8), for a table by its index and its columns: with each
 * column's position and type, so an append writes every key slot again.
 */
export const ownerMasks = (masks, table, columns) => masks.map((m) => {
  const position = columns.findIndex((c) => c.name === m.column);
  return {
    group: m.group, lock: m.lock, table, position, column: m.column, type: columns[position].type,
    ...(m.shown ? { shown: m.shown } : {}), ...(m.unmasked ? { unmasked: m.unmasked } : {}),
    show: showAsGiven(m.show), ...(m.rows !== undefined ? { rows: m.rows } : {}),
  };
});

const valueText = (value) => (value instanceof Date ? value.toISOString() : String(value));

/**
 * A reader's rows with each masked column as one column, as viewers show it (spec 7.6.8), for exports: null when the
 * table has none. A row's value is its unmasked value when it has one, else its value when the column is unlocked and
 * revealed (`reveal`: true, false, or the columns to reveal), else what it shows (its shown column, or •••• when it has
 * none). A column that may hold what values show is text. Returns { columns, select (to read), row (maps a row) };
 * `select`: the export's columns, by name.
 */
/**
 * The columns an export or a view gives for `select`: those named, in the order asked. A name that is not one of
 * `columns` is refused, as find() refuses it.
 */
export function selectedColumns(columns, select) {
  const chosen = select.map((name) => {
    const column = columns.find((c) => c.name === name);
    if (!column) throw new JazminValidationError(`Unknown column '${name}'`);
    return column;
  });
  selectedOnce(select);
  return chosen;
}

/**
 * `select` names a column once (spec 9.5). Named twice, a row would hold the column once, and an export would write
 * it twice: CSV with a header that no library reads again, and JSON with a member twice.
 */
export function selectedOnce(select) {
  if (new Set(select).size === select.length) return;
  const twice = select.find((name, i) => select.indexOf(name) !== i);
  throw new JazminValidationError(`Column '${twice}' is in select more than once`);
}

export function maskedView(reader, select, reveal = true) {
  const masks = reader.masked;
  if (!masks.length) return null;
  const revealed = (m) => m.lock.unlocked && (reveal === true || (Array.isArray(reveal) && reveal.includes(m.column)));
  const apart = new Set(masks.flatMap((m) => [m.column, m.shown, m.unmasked]).filter(Boolean));
  const merged = (m) => {
    const own = reader.columns.find((c) => c.name === m.column);
    return revealed(m) && own ? own : { name: m.column, type: revealed(m) ? m.type : 'string', nullable: true };
  };
  const all = [];
  reader.columns.forEach((column, i) => {
    for (const m of masks) if (m.at === i) all.push(merged(m));
    if (!apart.has(column.name)) all.push(column);
  });
  for (const m of masks) if (m.at >= reader.columns.length) all.push(merged(m));
  const columns = select ? selectedColumns(all, select) : all;
  const shown = masks.filter((m) => columns.some((c) => c.name === m.column));
  const read = select ? [...new Set(columns.flatMap((c) => {
    const m = shown.find((x) => x.column === c.name);
    return m ? [m.lock.unlocked ? m.column : null, m.shown, m.unmasked].filter(Boolean) : [c.name];
  }))] : undefined;
  const row = (r) => {
    const out = { ...r };
    for (const m of shown) {
      const open = m.unmasked ? r[m.unmasked] ?? null : null;
      const show = revealed(m);
      let value;
      if (open !== null) value = show ? open : valueText(open); // a row that isn't masked
      else if (show) value = r[m.column] ?? null;
      else if (m.lock.unlocked && (r[m.column] ?? null) === null) value = null; // unlocked: an empty value is empty
      else if (m.shown) value = r[m.shown] ?? null;
      else value = DOTS;
      out[m.column] = value;
    }
    return out;
  };
  return { columns, select: read, row };
}

/**
 * The columns of a table masked in some rows only (spec 7.6.8), as { column, unmasked }: a value is in one of the two.
 * `reader`: the owner's. `changed`: an update's masks, by column; those columns are folded back, and not listed.
 */
export const partlyMasked = (reader, changed) => reader.masked.filter((m) => m.unmasked && !(changed && Object.hasOwn(changed, m.column)));

/** Key columns name no column masked in some rows only: rows would be missed, as their value may be in the other one. */
export function checkKeyColumns(masks, keyColumns) {
  for (const name of keyColumns ?? []) {
    const mask = masks.find((m) => m.column === name || m.unmasked === name);
    if (mask) throw new JazminValidationError(`keyColumns: '${name}' does not identify a row: '${mask.column}' is masked in some rows only, and its values are in two columns`);
  }
}

/**
 * A row's mask work, for the writer: in tables that mask some rows, each row's value in the masked or the unmasked
 * column, whichever it came in: masked when the row, with every value in its own column, matches `rows`, else unmasked.
 * A row with a value in both keeps the masked one. Then the shown values are made. The .NET library and the Rust core do
 * the same.
 */
export function rowMasker(masks, columns) {
  const partly = masks.filter((m) => m.unmasked).map((m) => ({ ...m, matches: m.rows !== undefined ? compileFilter(m.rows, columns) : null, open: false }));
  const made = masks.filter((m) => m.shown && m.show.kind !== 'column');
  return (row) => {
    const out = { ...row };
    for (const m of partly) {
      // Without `rows` (another writer's mask) which rows are masked isn't known: a value that is unmasked stays.
      if (m.matches && (out[m.column] ?? null) === null) out[m.column] = out[m.unmasked] ?? null;
      if (m.matches || (out[m.column] ?? null) !== null) out[m.unmasked] = null;
    }
    // Every filter sees the whole row, before any value moves: it may name a masked column.
    for (const m of partly) m.open = m.matches !== null && !m.matches(out);
    for (const m of partly) {
      if (!m.open) continue;
      out[m.unmasked] = out[m.column];
      out[m.column] = null;
    }
    for (const m of made) out[m.shown] = shownText(m.show, out[m.column]);
    return out;
  };
}
