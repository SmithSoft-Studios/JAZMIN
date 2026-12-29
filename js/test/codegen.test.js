// Code generation (J-8 Part 2, docs/design/schema-and-codegen.md section 3): `jazmin schema --as cs|ts` prints C#
// classes or TypeScript interfaces built from a file's columns. The goldens in spec/conformance/codegen are the gate:
// the CLI must print each byte-for-byte (here), the .cs compile and read their fixture through Query<T> (the .NET
// CodegenTests), and the .ts type-check (npm run typecheck). This file proves the generator and the CLI wiring.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { toCSharp, toTypeScript } from '../src/index.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const cli = path.join(here, '../bin/jazmin.mjs');
const fixtures = path.resolve(here, '../../spec/fixtures');
const codegen = path.resolve(here, '../../spec/conformance/codegen');
const manifest = JSON.parse(fs.readFileSync(path.join(codegen, 'codegen.json'), 'utf8'));

/** Runs the CLI (no key: the codegen fixtures are plain) and returns its stdout as text. */
function schema(args) {
  const result = spawnSync(process.execPath, [cli, 'schema', ...args], { encoding: 'utf8', env: { ...process.env, JAZMIN_KEY: '', JAZMIN_PASSWORD: '' } });
  assert.equal(result.status, 0, result.stderr);
  return result.stdout;
}

// The gate: the CLI prints each golden byte-for-byte, in both languages, for the plain, nested and multi-table (--table)
// fixtures and the mixed codegen fixture (underscore, space and hyphen names, every scalar type, a nested object and a
// list).
for (const c of manifest.cases) {
  const where = `${c.fixture}${c.table ? ` (table ${c.table})` : ''}`;
  const table = c.table ? ['--table', c.table] : [];
  test(`schema --as cs prints the golden ${c.cs} for ${where}`, () => {
    const golden = fs.readFileSync(path.join(codegen, c.cs), 'utf8');
    assert.equal(schema([path.join(fixtures, c.fixture), ...table, '--as', 'cs', '--namespace', c.namespace]), golden);
  });
  test(`schema --as ts prints the golden ${c.ts} for ${where}`, () => {
    const golden = fs.readFileSync(path.join(codegen, c.ts), 'utf8');
    assert.equal(schema([path.join(fixtures, c.fixture), ...table, '--as', 'ts']), golden);
  });
}

test('schema --as rejects an unknown language', () => {
  const result = spawnSync(process.execPath, [cli, 'schema', path.join(fixtures, 'js-plain.jzm'), '--as', 'java'], { encoding: 'utf8', env: { ...process.env, JAZMIN_KEY: '', JAZMIN_PASSWORD: '' } });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /--as must be cs or ts/);
});

// The generator's rules on the column shapes the fixtures do not reach (unit level, no file needed).
test('C#: the type mapping inverts TypeMap.Infer, with T? for nullable columns', () => {
  const cs = toCSharp([
    { name: 'a', type: 'int', nullable: false }, { name: 'b', type: 'int', nullable: true }, { name: 'c', type: 'float', nullable: true },
    { name: 'd', type: 'decimal', nullable: true }, { name: 'e', type: 'datetime', nullable: true }, { name: 'f', type: 'binary', nullable: true },
    { name: 'g', type: 'bool', nullable: true }, { name: 'h', type: 'string', nullable: true }, { name: 'i', type: 'json', nullable: false },
  ], { name: 'Mixed' });
  assert.match(cs, /public long A \{ get; set; \}/);
  assert.match(cs, /public long\? B \{ get; set; \}/);
  assert.match(cs, /public double\? C \{ get; set; \}/);
  assert.match(cs, /public decimal\? D \{ get; set; \}/);
  assert.match(cs, /public DateTime\? E \{ get; set; \}/);
  assert.match(cs, /public byte\[\]\? F \{ get; set; \}/);
  assert.match(cs, /public bool\? G \{ get; set; \}/);
  assert.match(cs, /public string\? H \{ get; set; \}/);
  assert.match(cs, /public JsonNode\? I \{ get; set; \}/); // json is always the nullable JsonNode?
  assert.match(cs, /namespace Jazmin\.Generated;/); // the default namespace
});

test('C#: a [JazminProperty] is emitted only when the PascalCase name would not bind', () => {
  const cs = toCSharp([{ name: 'id', type: 'int', nullable: false }, { name: 'first_name', type: 'string', nullable: true }, { name: 'firstId', type: 'int', nullable: true }]);
  assert.match(cs, /public long Id \{ get; set; \}/); // id -> Id binds case-insensitively, no attribute
  assert.doesNotMatch(cs, /JazminProperty\("id"\)/);
  assert.match(cs, /\[JazminProperty\("first_name"\)\]\n {4}public string\? FirstName/); // first_name -> FirstName needs it
  assert.doesNotMatch(cs, /JazminProperty\("firstId"\)/); // firstId -> FirstId binds case-insensitively
});

test('TypeScript: the type mapping is what find() returns, with | null for nullable columns', () => {
  const ts = toTypeScript([
    { name: 'a', type: 'int', nullable: false }, { name: 'b', type: 'int', nullable: true }, { name: 'c', type: 'float', nullable: true },
    { name: 'd', type: 'decimal', nullable: true }, { name: 'e', type: 'datetime', nullable: true }, { name: 'f', type: 'binary', nullable: true },
    { name: 'g', type: 'bool', nullable: true }, { name: 'h', type: 'string', nullable: false }, { name: 'i', type: 'json', nullable: true },
  ]);
  assert.match(ts, /\n {2}a: number \| bigint;/);
  assert.match(ts, /\n {2}b: number \| bigint \| null;/);
  assert.match(ts, /\n {2}c: number \| null;/);
  assert.match(ts, /\n {2}d: string \| null;/);
  assert.match(ts, /\n {2}e: Date \| null;/);
  assert.match(ts, /\n {2}f: Uint8Array \| null;/);
  assert.match(ts, /\n {2}g: boolean \| null;/);
  assert.match(ts, /\n {2}h: string;/);
  assert.match(ts, /\n {2}i: unknown;/); // unknown already allows null, so no | null
});

test('TypeScript: a column name that is not an identifier is quoted', () => {
  const ts = toTypeScript([{ name: 'order_ids', type: 'list', nullable: false, item: { name: 'item', type: 'int', nullable: false } }, { name: 'full name', type: 'string', nullable: true }, { name: 'user-id', type: 'int', nullable: true }]);
  assert.match(ts, /\n {2}order_ids: \(number \| bigint\)\[\];/); // an identifier: not quoted
  assert.match(ts, /\n {2}"full name": string \| null;/);
  assert.match(ts, /\n {2}"user-id": number \| bigint \| null;/);
});
