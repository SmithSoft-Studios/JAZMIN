# Design: a file's schema, as JSON Schema and as code (J-8)

Status: **Part 1 (JSON Schema) implemented in JS and .NET**; **Part 2 (code generation) implemented in the JavaScript
CLI** (`jazmin schema --as cs|ts`).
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

## 3. Part 2 — code generation (implemented)

The generators are JavaScript (`js/src/codegen.js`: `toCSharp`, `toTypeScript`), built from a reader's public column
tree (`reader.columns`), nested columns walked (spec 5.4). They emit source text only; nothing is read from the file
beyond its columns, and nothing is written to it, so this is **not a format change**. The CLI prints the text:
`jazmin schema <file> [--table name] --as cs|ts`.

### 3.1 C# classes (for `Query<T>` / `DeserializeObject<T>`)

- **Type mapping** inverts `TypeMap.Infer`: `int`→`long`, `decimal`→`decimal`, `datetime`→`DateTime`,
  `binary`→`byte[]`, `bool`→`bool`, `float`→`double`, `string`→`string`, `json`→`JsonNode?`.
- **Nullability**: a nullable column → `T?` (a value type becomes `Nullable<T>`, a reference type a nullable
  annotation). A `json` column is always `JsonNode?` (a json value may be null).
- **Names**: the property is the PascalCase of the column name. When that name does not, ignoring case, equal the
  column name — so it would not bind through `TypeMap`'s exact-then-case-insensitive match — a
  `[JazminProperty("<col>")]` is emitted (`first_name`→`FirstName` needs it; `id`→`Id` and `firstId`→`FirstId` do not).
- **Nesting**: a nested `object` column becomes its own class (named from the column that holds it; a list's object
  item from the list column's name; a duplicate name gets a numeric suffix); a `list` becomes `IReadOnlyList<...>`.
- **Classes**: plain POCOs with a public parameterless constructor and public `{ get; set; }` auto-properties — the
  reader's fast `Query<T>` materializer path.
- **Top class name**: the PascalCase of the table name; an unnamed (default) table's is `Row`. `--name` overrides it.
- **Usings and namespace**: only the `using`s a file needs (`System`, `System.Collections.Generic`,
  `System.Text.Json.Nodes`, `Jazmin.Serialization`), and a namespace (default `Jazmin.Generated`, set with
  `--namespace`). The file opens with `#nullable enable`, so it compiles whatever the project's nullable setting.
- Acceptance: the generated C# compiles **and** reads its fixture with `Query<T>` (the .NET `CodegenTests` compile the
  committed goldens into the test assembly and read each fixture back through them).

### 3.2 TypeScript interfaces (for what `find()` returns)

- **Type mapping** follows what the reader actually returns: `int`→`number | bigint` (big ids come back
  as `bigint`), `decimal`→`string`, `datetime`→`Date`, `binary`→`Uint8Array`, `bool`→`boolean`,
  `float`→`number`, `string`→`string`, `json`→`unknown`.
- **Nullability**: a nullable column → `| null` (a `json` column stays `unknown`, which already allows null).
- **Nesting**: `object`→a nested `interface`, `list`→`T[]` (a union item is parenthesised, e.g. `(number | bigint)[]`).
- **Names**: the property is kept as the column name, quoted when it is not a valid identifier (`"full name"`).
- **Interface name**: the PascalCase of the table name (an unnamed table's is `Row`); every interface is exported.
- Acceptance: the generated types describe the objects `find()` yields (`npm run typecheck` type-checks the goldens,
  and `spec/conformance/codegen/assignable.ts` assigns a `find()`-shaped object to the interface for the plain and
  nested fixtures).

### 3.3 CLI

`jazmin schema <file> [--table name] --as cs|ts [--name Type] [--namespace ns]` (JavaScript CLI; there is no .NET CLI).
Without `--as`, `jazmin schema` prints the JSON Schema only (Part 1).

### 3.4 The goldens (the gate)

`spec/conformance/codegen/` holds the generated goldens — `codegen.json` lists each `{fixture, table, name, namespace,
cs, ts}` — generated from the JavaScript library (the reference). Covered: `js-plain` (scalars), `js-nested` (a nested
object and list, to several depths), `js-tables` (its default `people` table and, with `--table`, `countries`), and
`js-codegen-nested` (an underscore, a space and a hyphen in column names, every scalar type, and a nested object and
list, to exercise `[JazminProperty]` and TypeScript quoting). `js/test/codegen.test.js` asserts the CLI prints each
golden byte-for-byte; `dotnet/tests/Jazmin.Tests/CodegenTests.cs` compiles the `.cs` goldens and reads each fixture
through `Query<T>`; `npm run typecheck` type-checks the `.ts` goldens. Regenerate the goldens from JavaScript if the
mapping or a fixture changes (`node scripts/make-fixtures.js`, then re-run the CLI per `codegen.json`).

## 4. Scope

Part 1 is JavaScript and .NET only; Part 2 (code generation) is the JavaScript CLI only. Porting `jsonSchema()` to the
Rust core and the Python, C and Java bindings is a later task (TASKS J-8).
