// Writes spec/fixtures/links/js-links.jzm from spec/fixtures/links/links.json: the tables and links that every
// library writes and checks (spec 6.6). Run it again only when links.json changes: node js/scripts/make-links-fixture.mjs
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { write } from '../src/index.js';

const dir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../spec/fixtures/links');
const fixture = JSON.parse(fs.readFileSync(path.join(dir, 'links.json'), 'utf8'));
const data = {};
for (const table of fixture.tables) {
  data[table.name] = table.rows.map((row) => Object.fromEntries(table.columns.map((column, i) => [column.name, row[i]])));
}
write(path.join(dir, 'js-links.jzm'), data, {
  tables: fixture.tables.map(({ name, columns, sortedBy }) => ({ name, columns, ...(sortedBy ? { sortedBy } : {}) })),
  links: fixture.links,
  metadata: fixture.metadata,
});
console.log('wrote', path.join(dir, 'js-links.jzm'));
