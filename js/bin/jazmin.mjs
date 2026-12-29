#!/usr/bin/env node
// The jazmin command-line tool (GitHub issue #15): inspect, query, explain, advise, convert, keygen, script and verify
// (#260). Keys are read from the environment or a file and never printed, except by keygen.
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { JazminError, JazminFormatError, JazminKey, exportFile, importCSVFile, importJSONFile, importXMLFile, inspect, open, portableScript } from '../src/index.js';
import { toCSharp, toTypeScript } from '../src/codegen.js';
import { writeShape } from '../src/shape.js';
import { verifyFiles } from './verify.mjs';

const HELP = {
  main: `jazmin - inspect and query JAZMIN (.jzm) files

Usage: jazmin <command> [options]

Commands:
  inspect <file>    What a file holds: format, encryption, tables, columns, rows, chunks, indexes
  schema <file>     The table's rows as a JSON Schema (draft 2020-12), or C#/TypeScript source with --as
  query <file>      Rows matching a filter, as JSON lines, JSON or CSV, or in an export shape as JSON or XML
  explain <file>    How a query runs; with --analyze, what it read
  advise <file>     Layout advice: how many chunks a value spans, and a better sortedBy or chunkRows
  convert <in> <out>  JSON, JSON Lines, CSV or XML to .jzm, or .jzm to JSON, CSV or XML
  keygen            A new key (or, with --access, an access key from the owner key)
  script <file>     The file as a script, which a page opened from disk opens with JazminBrowser.openScript()
  verify <file>...  Who published a file (its publisher signature), and that it hasn't changed since
  check <file>      That not one section of a file changed or was damaged, with its key: every section, not only those read

Keys: set JAZMIN_KEY (key text), JAZMIN_PASSWORD or JAZMIN_UNLOCK_TOKEN, or pass --key-file, --password-file or
--unlock-token-file. Keys are never printed, except by keygen.

Run "jazmin <command> --help" for a command's options.`,
  inspect: `Usage: jazmin inspect <file> [--table <name>]

Prints a JSON description of the file, with the export shapes saved in it that the key can use. Without a key, an
encrypted file shows only its format and flags.`,
  schema: `Usage: jazmin schema <file> [--table <name>] [--as cs|ts] [--name <Type>] [--namespace <ns>]

Without --as, prints a JSON Schema (draft 2020-12) describing one row of the table, with nested list and object
columns (spec 5.4): the same schema the library's reader.jsonSchema() / JsonSchema() gives.

With --as cs it prints C# classes for the .NET library's Query<T> / DeserializeObject<T>, and with --as ts
TypeScript interfaces describing what find() returns. The types are built from the table's columns (nested columns
walked, spec 5.4); nothing is read beyond them. The top type is named after the table (an unnamed table's is Row);
--name overrides it. --namespace sets the C# namespace (default Jazmin.Generated); it is ignored for TypeScript.
Use --table to describe another table of a multi-table file.`,
  query: `Usage: jazmin query <file> [--filter <json>] [--select a,b] [--offset n] [--limit n] [--format jsonl|json|csv] [--table <name>]
       jazmin query <file> --shape <name> | --shape-file <shape.json> [--filter <json>] [--format json|xml]

Prints the matching rows: one JSON object per line (jsonl, the default), a JSON array, or CSV.
With an export shape (one saved in the file, by name, or one in a JSON file), prints the shape's output as JSON (the
default) or XML; the shape decides which rows and columns, so --select, --offset and --limit don't apply.
Filter example: --filter '{"country":"ZA","balance":{"gt":100}}'`,
  explain: `Usage: jazmin explain <file> [--filter <json>] [--analyze] [--select a,b] [--offset n] [--limit n] [--table <name>]

Prints how the query runs (index or scan). With --analyze it runs the query and adds what it read:
rows, bytesRead, chunksRead, indexPagesRead, columnsDecoded and ms.`,
  advise: `Usage: jazmin advise <file> --column <name> [--column <name> ...] [--json] [--table <name>]

For each column: how many chunks the rows of one value lie in, and what reading one value costs. Suggests a sortedBy
or chunkRows that would make those lookups read less, and partitions that compact({ regroup: true }) would merge.
Reads only chunk directories and statistics, not rows.`,
  convert: `Usage: jazmin convert <input> <output> [--filter <json>] [--sorted-by a,b] [--table <name>]

  data.json|data.jsonl|data.csv|data.xml -> data.jzm   column types are inferred; with JAZMIN_KEY (or JAZMIN_PASSWORD)
                                                       the file is encrypted; --sorted-by needs rows in that order
  data.jzm -> data.json|data.csv|data.xml              streamed with bounded memory; --filter exports matching rows`,
  keygen: `Usage: jazmin keygen [--access]

Prints a new key. With --access, prints a new access key issued from the owner key (JAZMIN_KEY or --key-file); grant
it rows and columns with grantAccess() or update({ grant }).`,
  script: `Usage: jazmin script <file.jzm> [<file.js>] [--name <name>]

Writes the file as a script (default: <file.jzm>.js beside it). Pages opened from disk can't read a file beside them,
but they can load a script, from any folder: JazminBrowser.openScript('<file.js>', { password }) opens it. The file
inside stays as it is (still encrypted), so no key is needed here. The page holds the whole file in memory: for files
up to about 20 MB. --name names the file inside (default: its file name).`,
  verify: `Usage: jazmin verify <file> [<file> ...] [--key <key> | --password <text>] [--revocation-list <file>] [--json]

Checks each file's publisher signature (spec 6.9): who published it, that not one byte changed since, the document's
code and kind, when it was signed (the time-stamp), co-signers, the signed facts and how fresh the revocation check is.
For one file it prints the details; for several, one line per file and a summary. --json prints the results as JSON.

A key or password only reads the facts of an encrypted file. A key or password on the command line ends up in your
shell history: set JAZMIN_KEY or JAZMIN_PASSWORD instead, or pass --key-file or --password-file.
--revocation-list <file> is a revocation list you hold (a compact JWS), for a fresher check than the file's own.

Only the roots built into this release are trusted; no option or file can add one. Until SmithSoft's certification
service launches and its roots are built in, signed files show as "signed by an unknown key", which shows no name.

Exit codes:
  0  certified
  1  withdrawn, superseded, signed (an unknown key), changed, invalid, none (not signed), not-verified (not a JAZMIN
     file), or a file that could not be read: anything a script should not rely on. With several files, the worst.
  2  the command line is wrong`,
  check: `Usage: jazmin check <file> [--quick] [--json]

Checks every section of the file's current version, not only those a query reads: in a shared file each section
against the owner's signature (needs the owner key), in an encrypted file each section's authentication tag, in a
plain file each section's checksum (accidental damage only). Reads one section at a time; decodes nothing it needn't.
Bytes earlier versions left behind (after appends) are counted, not checked: compact() removes them. A publisher
signature is checked to be whole, not who signed it: jazmin verify does that.
--quick   a plain file: each section's checksum, without decompressing it (several times faster). A changed length
          in a compressed section's envelope is then found only when a query reads that section. Encrypted and
          shared files are checked in full either way.
--json prints { checkedBy, sections, bytes, unusedBytes, publisherBytes }.

Exit codes:
  0  unchanged
  1  changed or damaged (the first section that failed is named), or the file could not be opened (a wrong key)
  2  the command line is wrong, or an encrypted file was given no key`,
};

const KEY_OPTIONS = { 'key-file': { type: 'string' }, 'password-file': { type: 'string' }, 'unlock-token-file': { type: 'string' } };

class UsageError extends Error {}

function readSecret(file, variable) {
  if (file) return fs.readFileSync(file, 'utf8').trim();
  return process.env[variable] || undefined;
}

/** Reader options from the key options and the environment. */
function keyOptions(values) {
  const options = { key: readSecret(values['key-file'], 'JAZMIN_KEY'), password: readSecret(values['password-file'], 'JAZMIN_PASSWORD') };
  const unlockToken = readSecret(values['unlock-token-file'], 'JAZMIN_UNLOCK_TOKEN');
  if (unlockToken) options.unlockToken = unlockToken;
  return options;
}

function parse(args, options) {
  const { values, positionals } = parseArgs({ args, options: { help: { type: 'boolean', short: 'h' }, ...options }, allowPositionals: true });
  return { values, positionals };
}

function fileArgument(positionals) {
  if (positionals.length !== 1) throw new UsageError('Give one file');
  if (!fs.existsSync(positionals[0])) throw new JazminError(`No such file: ${positionals[0]}`);
  return positionals[0];
}

function openReader(file, values) {
  const reader = open(file, keyOptions(values));
  return values.table ? reader.openTable(values.table) : reader;
}

const number = (text, name) => {
  if (text === undefined) return undefined;
  const n = Number(text);
  if (!Number.isSafeInteger(n) || n < 0) throw new UsageError(`--${name} must be a whole number`);
  return n;
};

function filterOf(text) {
  if (text === undefined) return null;
  try {
    return JSON.parse(text);
  } catch {
    throw new UsageError(`--filter is not valid JSON: ${text}`);
  }
}

/** A row value as JSON: dates as ISO text, BigInts as text, binary as base64. */
const jsonValue = (v) => (typeof v === 'bigint' ? v.toString() : v instanceof Uint8Array ? Buffer.from(v).toString('base64') : v);
const jsonRow = (row) => Object.fromEntries(Object.entries(row).map(([k, v]) => [k, jsonValue(v)]));
const csvCell = (v) => {
  if (v === null || v === undefined) return '';
  const value = jsonValue(v);
  const text = value instanceof Date ? value.toISOString() : typeof value === 'object' ? JSON.stringify(value) : String(value);
  return /[",\r\n]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text;
};

const out = (text) => process.stdout.write(`${text}\n`);

/** query with an export shape: a saved shape's name (--shape) or a shape in a JSON file (--shape-file). */
function queryShaped(values, positionals) {
  if (values.shape !== undefined && values['shape-file'] !== undefined) throw new UsageError('Give --shape or --shape-file, not both');
  if (values.select !== undefined || values.offset !== undefined || values.limit !== undefined) {
    throw new UsageError("With a shape, --select, --offset and --limit don't apply: the shape decides ($rows, $limit)");
  }
  const format = values.format ?? 'json';
  if (!['json', 'xml'].includes(format)) throw new UsageError('With a shape, --format must be json or xml');
  let shape = values.shape;
  if (values['shape-file'] !== undefined) {
    const text = fs.readFileSync(values['shape-file'], 'utf8');
    try {
      shape = JSON.parse(text);
    } catch {
      throw new UsageError(`--shape-file is not valid JSON: ${values['shape-file']}`);
    }
  }
  const file = fileArgument(positionals);
  const reader = openReader(file, values);
  try {
    let last = '';
    writeShape(reader, shape, format, { filter: filterOf(values.filter), pretty: format === 'json' }, (piece) => {
      if (!piece) return;
      process.stdout.write(piece);
      last = piece.at(-1);
    });
    if (last !== '\n') out('');
  } finally {
    reader.close();
  }
}

const commands = {
  inspect(args) {
    const { values, positionals } = parse(args, { ...KEY_OPTIONS, table: { type: 'string' } });
    const file = fileArgument(positionals);
    const facts = { file: path.basename(file), bytes: fs.statSync(file).size, ...inspect(file) };
    const keys = keyOptions(values);
    if ((facts.encrypted || facts.accessControlled) && !keys.key && !keys.password) {
      out(JSON.stringify({ ...facts, note: 'Set JAZMIN_KEY or JAZMIN_PASSWORD (or --key-file) to see the tables' }, null, 2));
      return;
    }
    const reader = openReader(file, values);
    try {
      out(JSON.stringify({
        ...facts,
        readerFeatures: reader.readerFeatures,
        tables: reader.tables,
        table: reader.table,
        rows: reader.rowCount,
        hiddenRows: reader.hiddenRowCount,
        deletedRows: reader.deletedRowCount,
        chunks: reader.chunkCount,
        sortedBy: reader.sortedBy ?? [],
        columns: reader.columns.map(({ name, type, nullable, item, fields }) => ({ name, type, nullable, ...(item ? { item } : {}), ...(fields ? { fields } : {}) })),
        indexes: reader.indexes,
        access: reader.access,
        files: reader.files.length,
        shapes: reader.shapes.map((s) => ({ name: s.name, ...(s.description ? { description: s.description } : {}), ...(s.default ? { default: true } : {}), ...(s.table ? { table: s.table } : {}) })),
        metadata: reader.metadata,
      }, null, 2));
    } finally {
      reader.close();
    }
  },

  schema(args) {
    const { values, positionals } = parse(args, { ...KEY_OPTIONS, table: { type: 'string' }, as: { type: 'string' }, name: { type: 'string' }, namespace: { type: 'string' } });
    if (values.as !== undefined && !['cs', 'ts'].includes(values.as)) throw new UsageError('--as must be cs or ts');
    const file = fileArgument(positionals);
    const reader = openReader(file, values);
    try {
      if (values.as === undefined) {
        out(JSON.stringify(reader.jsonSchema(), null, 2));
        return;
      }
      const options = { name: values.name, namespace: values.namespace, table: reader.table };
      process.stdout.write(values.as === 'cs' ? toCSharp(reader.columns, options) : toTypeScript(reader.columns, options));
    } finally {
      reader.close();
    }
  },

  query(args) {
    const { values, positionals } = parse(args, {
      ...KEY_OPTIONS, table: { type: 'string' }, filter: { type: 'string' }, select: { type: 'string' },
      offset: { type: 'string' }, limit: { type: 'string' }, format: { type: 'string' }, shape: { type: 'string' }, 'shape-file': { type: 'string' },
    });
    const shapeFile = values['shape-file'];
    if (values.shape !== undefined || shapeFile !== undefined) return queryShaped(values, positionals);
    values.format ??= 'jsonl';
    if (!['jsonl', 'json', 'csv'].includes(values.format)) throw new UsageError('--format must be jsonl, json or csv');
    const file = fileArgument(positionals);
    const reader = openReader(file, values);
    try {
      const select = values.select ? values.select.split(',').map((c) => c.trim()) : undefined;
      const rows = reader.find(filterOf(values.filter), { select, offset: number(values.offset, 'offset'), limit: number(values.limit, 'limit') });
      if (values.format === 'csv') {
        const names = select ?? reader.columns.map((c) => c.name);
        out(names.map(csvCell).join(','));
        for (const row of rows) out(names.map((n) => csvCell(row[n])).join(','));
      } else if (values.format === 'json') {
        out(JSON.stringify([...rows].map(jsonRow), null, 2));
      } else {
        for (const row of rows) out(JSON.stringify(jsonRow(row)));
      }
    } finally {
      reader.close();
    }
  },

  explain(args) {
    const { values, positionals } = parse(args, {
      ...KEY_OPTIONS, table: { type: 'string' }, filter: { type: 'string' }, analyze: { type: 'boolean' },
      select: { type: 'string' }, offset: { type: 'string' }, limit: { type: 'string' },
    });
    const file = fileArgument(positionals);
    const reader = openReader(file, values);
    try {
      const select = values.select ? values.select.split(',').map((c) => c.trim()) : undefined;
      out(JSON.stringify(reader.explain(filterOf(values.filter), {
        analyze: values.analyze, select, offset: number(values.offset, 'offset'), limit: number(values.limit, 'limit'),
      }), null, 2));
    } finally {
      reader.close();
    }
  },

  advise(args) {
    const { values, positionals } = parse(args, { ...KEY_OPTIONS, table: { type: 'string' }, column: { type: 'string', multiple: true }, json: { type: 'boolean' } });
    const file = fileArgument(positionals);
    if (!values.column?.length) throw new UsageError('Name at least one --column you filter on');
    const reader = openReader(file, values);
    try {
      const advice = reader.advise({ columns: values.column });
      if (values.json) {
        out(JSON.stringify(advice, null, 2));
        return;
      }
      const kb = (b) => `${Math.round(b / 1024).toLocaleString('en-US')} KB`;
      out(`${advice.rows.toLocaleString('en-US')} rows in ${advice.chunks} chunks (about ${advice.rowsPerChunk.toLocaleString('en-US')} rows, ${kb(advice.bytesPerChunk)} each)`
        + `, sorted by ${advice.sortedBy.length ? advice.sortedBy.join(', ') : 'nothing'}`);
      for (const c of advice.columns) {
        out(c.chunksPerValue === null ? `${c.column}: no statistics`
          : `${c.column}: one value's rows lie in about ${c.chunksPerValue} chunk(s), about ${kb(c.bytesPerValue)} to read${c.indexed ? ' (indexed)' : ''}`);
      }
      if (advice.partitions.length) out(`${advice.partitions.length} partitions, ${Math.max(...advice.partitions.map((p) => p.chunks))} chunks at most in one`);
      out(advice.suggestions.length ? advice.suggestions.map((s) => `- ${s}`).join('\n') : 'No suggestions: lookups of these columns read about as little as they can.');
    } finally {
      reader.close();
    }
  },

  convert(args) {
    const { values, positionals } = parse(args, { ...KEY_OPTIONS, table: { type: 'string' }, filter: { type: 'string' }, 'sorted-by': { type: 'string' } });
    if (positionals.length !== 2) throw new UsageError('Give an input file and an output file');
    const [input, output] = positionals;
    if (!fs.existsSync(input)) throw new JazminError(`No such file: ${input}`);
    const extension = (p) => path.extname(p).slice(1).toLowerCase();
    const [from, to] = [extension(input), extension(output)];
    if (from === 'jzm') {
      if (!['json', 'csv', 'xml'].includes(to)) throw new UsageError('A .jzm file converts to .json, .csv or .xml');
      const reader = openReader(input, values);
      try {
        exportFile(reader, to, output, { filter: filterOf(values.filter) ?? undefined });
      } finally {
        reader.close();
      }
      return;
    }
    if (to !== 'jzm') throw new UsageError('One of the two files must be a .jzm file');
    const { key, password } = keyOptions(values);
    const options = Object.fromEntries(Object.entries({ key, password, sortedBy: values['sorted-by']?.split(',').map((c) => c.trim()) }).filter(([, v]) => v !== undefined));
    if (from === 'json' || from === 'jsonl') importJSONFile(input, output, options);
    else if (from === 'csv') importCSVFile(input, output, options);
    else if (from === 'xml') importXMLFile(input, output, options);
    else throw new UsageError('Convert .json, .jsonl, .csv or .xml to .jzm');
  },

  keygen(args) {
    const { values } = parse(args, { ...KEY_OPTIONS, access: { type: 'boolean' } });
    if (!values.access) {
      out(JazminKey.generate().export());
      return;
    }
    const ownerText = keyOptions(values).key;
    if (!ownerText) throw new UsageError('--access needs the owner key: set JAZMIN_KEY or pass --key-file');
    const accessKey = JazminKey.parse(ownerText).createAccessKey();
    out(accessKey.export());
    process.stderr.write(`Key id ${accessKey.id}. Grant it rows and columns with grantAccess() or update({ grant }).\n`);
  },

  script(args) {
    const { values, positionals } = parse(args, { name: { type: 'string' } });
    if (positionals.length < 1 || positionals.length > 2) throw new UsageError('Give a .jzm file, and where to write the script if not beside it');
    const [input, output = `${input}.js`] = positionals;
    if (!fs.existsSync(input)) throw new JazminError(`No such file: ${input}`);
    fs.writeFileSync(output, portableScript(input, { name: values.name }));
  },

  verify(args) {
    const { values, positionals } = parse(args, {
      ...KEY_OPTIONS, key: { type: 'string' }, password: { type: 'string' }, 'revocation-list': { type: 'string' }, json: { type: 'boolean' },
    });
    if (positionals.length === 0) throw new UsageError('Give one or more files');
    const fromEnvironment = keyOptions(values);
    const key = values.key ?? fromEnvironment.key;
    const password = values.password ?? fromEnvironment.password;
    if (key && password) throw new UsageError('Give a key or a password, not both');
    const list = values['revocation-list'];
    if (list !== undefined && !fs.existsSync(list)) throw new JazminError(`No such file: ${list}`);
    const revocationList = list === undefined ? undefined : fs.readFileSync(list, 'utf8');
    return verifyFiles(positionals, { key, password, revocationList, json: values.json }, { out, err: (text) => process.stderr.write(`${text}\n`) });
  },

  check(args) {
    const { values, positionals } = parse(args, { ...KEY_OPTIONS, json: { type: 'boolean' }, quick: { type: 'boolean' } });
    const file = fileArgument(positionals);
    const facts = inspect(file);
    const keys = keyOptions(values);
    if ((facts.encrypted || facts.accessControlled) && !keys.key && !keys.password) {
      throw new UsageError('The file is encrypted: set JAZMIN_KEY or JAZMIN_PASSWORD (or --key-file), the owner key for a shared file');
    }
    let reader;
    let result;
    try {
      reader = open(file, keys); // damage can show while opening, too
      result = reader.verify({ quick: values.quick === true });
    } catch (error) {
      if (!(error instanceof JazminFormatError)) throw error; // a wrong key, an access key, not a JAZMIN file...
      process.stderr.write(`Changed or damaged: ${error.message}\n`);
      return 1;
    } finally {
      reader?.close();
    }
    if (values.json) {
      out(JSON.stringify(result, null, 2));
      return 0;
    }
    const by = { signature: "the owner's signature", encryption: 'its encryption', checksum: 'its checksums (accidental damage only: a plain file can be changed on purpose without this noticing; encrypt or sign it for that)' };
    out(`Unchanged: every section checked (${result.sections} sections, ${result.bytes.toLocaleString('en-US')} bytes) by ${by[result.checkedBy]}.`);
    if (values.quick && result.checkedBy === 'checksum') {
      out('Quick check: compressed sections were not decompressed, so a changed length in their envelopes would only show when they are read. Run it without --quick to check that too.');
    }
    if (result.publisherBytes) out(`The publisher signature (${result.publisherBytes.toLocaleString('en-US')} bytes) is whole; jazmin verify checks who signed it.`);
    if (result.unusedBytes) {
      const signature = result.publisherBytes ? ', and the publisher signature with them' : '';
      out(`${result.unusedBytes.toLocaleString('en-US')} bytes earlier versions left behind are not used or checked; compact() removes them${signature}.`);
    }
    return 0;
  },
};

function main(argv) {
  const [command, ...args] = argv;
  if (!command || command === '--help' || command === '-h' || command === 'help') {
    out(HELP.main);
    return 0;
  }
  if (!commands[command]) {
    process.stderr.write(`Unknown command '${command}'.\n\n${HELP.main}\n`);
    return 2;
  }
  if (args.includes('--help') || args.includes('-h')) {
    out(HELP[command]);
    return 0;
  }
  try {
    return commands[command](args) ?? 0;
  } catch (error) {
    if (error instanceof UsageError || error.code === 'ERR_PARSE_ARGS_UNKNOWN_OPTION' || error.code === 'ERR_PARSE_ARGS_INVALID_OPTION_VALUE') {
      process.stderr.write(`${error.message}\n\n${HELP[command]}\n`);
      return 2;
    }
    if (error instanceof JazminError) {
      process.stderr.write(`${error.message}\n`);
      return 1;
    }
    throw error;
  }
}

process.exitCode = main(process.argv.slice(2));
