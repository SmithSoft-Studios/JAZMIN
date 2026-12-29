// reader.jsonSchema() (J-8, docs/design/schema-and-codegen.md): one row of a table as a JSON Schema (draft
// 2020-12), nested columns included (spec 5.4). The golden spec/conformance/json-schema.json is the cross-library
// gate: both this library and the .NET library (dotnet/tests/Jazmin.Tests/InteropTests.cs) must give it for every
// interop fixture. This file proves the JavaScript side.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { open, write } from '../src/index.js';

const fixtures = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../spec/fixtures');
const golden = JSON.parse(fs.readFileSync(path.join(fixtures, '../conformance/json-schema.json'), 'utf8'));

test('jsonSchema describes a row: types, nullability, required and the draft', () => {
  const r = open(write(null, [{ id: 1, name: 'a', score: 1.5 }], {
    columns: [{ name: 'id', type: 'int', nullable: false }, { name: 'name', type: 'string' }, { name: 'score', type: 'float' }],
  }));
  try {
    const schema = r.jsonSchema();
    assert.equal(schema.$schema, 'https://json-schema.org/draft/2020-12/schema');
    assert.equal(schema.type, 'object');
    assert.equal(schema.additionalProperties, false);
    assert.deepEqual(schema.required, ['id']); // only the non-nullable column
    assert.deepEqual(schema.properties.id, { type: 'integer' });
    assert.deepEqual(schema.properties.name, { type: ['string', 'null'] });
    assert.deepEqual(schema.properties.score, { type: ['number', 'null'] }); // a float is null when not finite
    assert.deepEqual(Object.keys(schema), ['$schema', 'type', 'properties', 'required', 'additionalProperties']);
  } finally {
    r.close();
  }
});

test('jsonSchema walks nested lists and objects (spec 5.4), with every type mapped', () => {
  const columns = [
    { name: 'tags', type: 'list', item: { name: 'tag', type: 'string', nullable: false } },
    { name: 'info', type: 'object', fields: [
      { name: 'when', type: 'datetime' }, { name: 'blob', type: 'binary' }, { name: 'any', type: 'json' }, { name: 'n', type: 'int', nullable: false },
    ] },
  ];
  const r = open(write(null, [{ tags: ['x'], info: { when: new Date(0), blob: Buffer.from('a'), any: { k: 1 }, n: 2 } }], { columns }));
  try {
    const { properties } = r.jsonSchema();
    assert.deepEqual(properties.tags, { type: ['array', 'null'], items: { type: 'string' } });
    assert.deepEqual(properties.info, {
      type: ['object', 'null'],
      properties: {
        when: { type: ['string', 'null'], format: 'date-time' },
        blob: { type: ['string', 'null'], contentEncoding: 'base64' },
        any: {}, // json: any value, already allows null
        n: { type: 'integer' },
      },
      required: ['when', 'blob', 'any', 'n'], // an object's fields are all required (nullable adds null to the type)
      additionalProperties: false,
    });
  } finally {
    r.close();
  }
});

test('jsonSchema throws on a closed reader', () => {
  const r = open(write(null, [{ id: 1 }], { columns: [{ name: 'id', type: 'int' }] }));
  r.close();
  assert.throws(() => r.jsonSchema(), /closed/);
});

// The gate: every interop fixture gives its golden schema, so the JavaScript and .NET libraries agree.
for (const { file, table, schema } of golden.fixtures) {
  const name = `jsonSchema of ${file}${table ? ` (table ${table})` : ''} matches the golden '${schema}'`;
  test(name, (t) => {
    const full = path.join(fixtures, file);
    if (!fs.existsSync(full)) return t.skip(`run the fixture script or the .NET tests to generate ${file}`);
    const reader = open(full);
    const target = table ? reader.openTable(table) : reader;
    try {
      assert.equal(JSON.stringify(target.jsonSchema()), JSON.stringify(golden.schemas[schema]));
    } finally {
      if (target !== reader) target.close();
      reader.close();
    }
  });
}
