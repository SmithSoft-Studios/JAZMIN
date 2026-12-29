# Design: a file's schema, as JSON Schema and as code (J-8)

Status: **Part 1 (JSON Schema) implemented in JS and .NET**; Part 2 (code generation) planned.
This document is the reference for both libraries: the JSON Schema a file gives must be identical in
each, and is **not** a format change — it is derived metadata, read from `reader.columns`, not anything
written into the `.jzm` file. No change to `docs/rfc/`, the format or the cryptography.

## 1. Goal

Every JAZMIN file carries its own schema: the columns, their types, nullability and nesting
(`reader.columns` / `Columns`, `jazmin inspect`). J-8 turns that into two things consumers ask for:

1. **A standard JSON Schema of a row** — Part 1, this release.
2. **Code made from a file** — Part 2, planned: C# classes for `Query<T>` / `DeserializeObject<T>`,
   and TypeScript interfaces, via `jazmin schema --as cs | ts`.

## 2. Part 1 — JSON Schema (draft 2020-12)

### 2.1 The call

- JavaScript: `reader.jsonSchema()` (`js/src/reader.js`, built by `rowSchema` in `js/src/shape.js`).
- .NET: `JazminReader.JsonSchema()` (built by `JazminShape.RowSchema`, `dotnet/src/Jazmin/Formats/JazminShape.cs`).
- CLI (JavaScript only; there is no .NET CLI): `jazmin schema file.jzm [--table name]`, which prints
  `JSON.stringify(reader.jsonSchema(), null, 2)`.

Each describes **one row** of the reader's (currently open) table. For a multi-table file the other
tables are reached with `reader.openTable(name).jsonSchema()` (or the CLI `--table`).

### 2.2 The top-level wrapper

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "properties": { "<column>": <column schema>, ... },
  "required": [ "<each non-nullable column>" ],
  "additionalProperties": false
}
```

This is the same wrapper `shapeSchema` / `ToJsonSchema` already emit for a shape, so a library stays
self-consistent between a shape's schema and a whole-row schema. Draft **2020-12** is used throughout
(the `$schema` URI is emitted verbatim; neither library escapes the `/` characters, so the bytes match).
Key order is fixed: `$schema`, `type`, `properties`, `required`, `additionalProperties`.

### 2.3 The type mapping

| Column type | JSON Schema |
|---|---|
| `bool` | `{ "type": "boolean" }` |
| `int` | `{ "type": "integer" }` |
| `float` | `{ "type": "number" }`, with `null` added to the type (a non-finite float reads as null) |
| `decimal` | `{ "type": "number" }` |
| `string` | `{ "type": "string" }` |
| `datetime` | `{ "type": "string", "format": "date-time" }` |
| `binary` | `{ "type": "string", "contentEncoding": "base64" }` |
| `json` | `{}` (any JSON value; already allows null) |
| `list` | `{ "type": "array", "items": <item schema> }` |
| `object` | `{ "type": "object", "properties": {…}, "required": [all fields], "additionalProperties": false }` |

This is exactly the mapping `JSON_TYPES` / `columnSchema` (JS) and `JsonType` / `ColumnSchema` (.NET)
already define; Part 1 adds no new mappings.

### 2.4 Nullability and nesting

- A **nullable** column (and every `float`) has `null` added to its `type`
  (`{ "type": ["string", "null"] }`); a `json` column is unchanged because it already allows null.
- At the top level, `required` lists the **non-nullable** columns. Inside an `object` column, `required`
  lists **all** fields (each present, nullable ones carrying `null` in their type) — matching the
  existing `columnSchema` behaviour.
- `list` and `object` columns recurse into their `item` / `fields` (spec 5.4), to any depth.

### 2.5 .NET parity correction

Before J-8, the .NET schema builder had no nested-column case: `JsonType(List/Object)` fell to the `{}`
default and the `Col` case never descended into `Item` / `Fields`. A shape that referenced a nested
column therefore emitted an empty `{}` from `ToJsonSchema`, where JavaScript already emitted the nested
schema. J-8 adds `ColumnSchema` (nested-aware, mirroring JS `columnSchema`) and routes the `Col` case
through it, so `ToJsonSchema` now matches JavaScript for such shapes. This is a parity fix, not a new
behaviour; the only test that locked in the old output was updated.

### 2.6 The cross-library golden harness (the gate)

`spec/conformance/json-schema.json` holds the golden schemas, **generated from the JavaScript library**
(the reference), with a `fixtures` list mapping each interop fixture (and, where relevant, a table) to a
named schema in `schemas`. Covered: `{js,dotnet,rust}-plain`, `{js,dotnet,rust}-nested`,
`{js,dotnet,rust}-tables` (both the default table and `countries`, exercising `--table`), and
`js-decimals` / `dotnet-decimals`.

Both libraries are asserted against this golden: `js/test/schema.test.js` (`JSON.stringify` equality) and
`dotnet/tests/Jazmin.Tests/InteropTests.cs` (`JsonObject.ToJsonString()` equality). Because all three
writers' files for the same dataset map to the same named schema, and both libraries must match it, the
JavaScript and .NET outputs are proved equal byte-for-byte for every fixture. Regenerate the golden from
JavaScript if the dataset or the mapping changes.

## 3. Part 2 — code generation (planned)

Open decisions to settle before building:

### 3.1 C# classes (for `Query<T>` / `DeserializeObject<T>`)

- **Type mapping** inverts `TypeMap.Infer`: `int`→`long`, `decimal`→`decimal`, `datetime`→`DateTime`,
  `binary`→`byte[]`, `bool`→`bool`, `float`→`double`, `string`→`string`, `json`→`JsonNode?`.
- **Nullability**: a nullable column → `T?` (and a reference type stays nullable).
- **Names**: when a column name is not already a valid matching C# identifier (casing, characters), emit
  `[JazminProperty("col")]` on a PascalCase property so the name round-trips.
- **Nesting**: a nested `object` column becomes its own class; a `list` becomes `IReadOnlyList<...>`.
- Acceptance: the generated C# compiles and reads its fixture with `Query<T>`.

### 3.2 TypeScript interfaces (for what `find()` returns)

- **Type mapping** follows what the reader actually returns: `int`→`number | bigint` (big ids come back
  as `bigint`), `decimal`→`string`, `datetime`→`Date`, `binary`→`Uint8Array`, `bool`→`boolean`,
  `float`→`number`, `string`→`string`, `json`→`unknown`.
- **Nullability**: a nullable column → `| null`.
- **Nesting**: `object`→a nested interface, `list`→`T[]`.
- Acceptance: the generated types describe the objects `find()` yields.

### 3.3 CLI

`jazmin schema --as cs | ts` (JavaScript CLI). Part 1 does not implement `--as`; `jazmin schema` prints
the JSON Schema only.

## 4. Scope

Part 1 is JavaScript and .NET only. Porting `jsonSchema()` to the Rust core and the Python, C and Java
bindings, and Part 2 (code generation), are later tasks (TASKS J-8).
