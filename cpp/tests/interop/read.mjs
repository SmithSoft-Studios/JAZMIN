// Interop: the JavaScript library reads a file the C++ binding wrote, and checks its rows. Run as
//   node cpp/tests/interop/read.mjs <path.jzm>
// The JavaScript library is pure JS, so it is imported straight from the source tree (no build). Exits non-zero if
// the file does not read as the three rows the C++ quickstart writes.

import { open } from '../../../js/src/index.js';

const path = process.argv[2];
if (!path) {
  console.error('usage: node read.mjs <path.jzm>');
  process.exit(2);
}

const reader = open(path);
try {
  const rows = [...reader.rows()];
  const za = [...reader.find({ country: 'ZA' })];
  const columns = reader.columns.map((c) => `${c.name}:${c.type}`).join(', ');
  const ok =
    rows.length === 3 &&
    za.length === 2 &&
    rows[0].id === 1 &&
    rows[0].name === 'Ann' &&
    rows[0].country === 'ZA' &&
    columns === 'id:int, name:string, country:string';
  if (!ok) {
    console.error('JS interop: unexpected content:', { columns, rows });
    process.exit(1);
  }
  console.log(`JS read a C++-written file: ${rows.length} rows, ${za.length} in ZA (${columns})`);
} finally {
  reader.close();
}
