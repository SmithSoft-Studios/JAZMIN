// Writes spec/fixtures/updates/js-document-access.jzm: a shared document with what a rewrite must keep for the right
// keys (spec 6.8, 11.1): a file with other actions in each file group, a page only one group's keys know of, the same
// bytes under two paths, a file of three blocks, a saved shape for one group, settings and limits. The Rust core's
// tests update it (rust/jazmin/tests/update.rs), and js/test/interop.test.js makes the same update.
//
// Run: node scripts/make-update-fixture.mjs (each run gives other bytes: the keys in it are new).
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { write } from '../src/index.js';

const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', '..', 'spec', 'fixtures');
const keys = JSON.parse(fs.readFileSync(path.join(dir, 'keys.json'), 'utf8'));
const places = ['ZA', 'BW', 'NA'];
const rows = Array.from({ length: 60 }, (_, i) => ({ id: i + 1, country: places[i % 3], note: `note ${i + 1}`, amount: i * 10 }));
const page = '<!doctype html><title>Claims</title><h1>Claims</h1>';

write(path.join(dir, 'updates', 'js-document-access.jzm'), rows, {
  columns: [{ name: 'id', type: 'int', nullable: false, index: 'sorted' }, { name: 'country', type: 'string' }, { name: 'note', type: 'string' }, { name: 'amount', type: 'int' }],
  key: keys.key,
  access: {
    partitionBy: 'country',
    columnGroups: { money: ['amount'] },
    grants: [
      { key: keys.bob, label: 'Bob', rows: ['ZA'], columns: '*', files: ['A'], edit: { columns: ['amount'], add: false } },
      { key: keys.sally, label: 'Sally', rows: ['BW'], columns: ['*'], files: ['B'] },
      { key: keys.erin, label: 'Erin', rows: '*', columns: '*', files: '*' },
    ],
  },
  files: [
    { path: 'index.html', content: page },
    { path: 'copy.html', content: page, groups: ['B'] },
    { path: 'report.html', content: '<h1>Report</h1>', groups: ['A', 'B'], groupActions: { A: { save: false }, B: { print: false, pdf: { format: 'A5' } } } },
    { path: 'board.html', content: '<h1>Board</h1>', groups: ['A'], page: { title: 'Board pack', order: 1, actions: { print: false } } },
    { path: 'data/log.txt', content: Array.from({ length: 40000 }, (_, i) => `line ${i}\n`).join('').slice(0, 2 * 262144 + 1000).padEnd(2 * 262144 + 1000, '.') },
    { path: 'empty.txt', content: '', groups: ['ZA'] },
  ],
  shapes: [
    { name: 'Notes', shape: { $rows: { id: 'id', note: 'note' } }, default: true },
    { name: 'Amounts', shape: { $rows: { id: 'id', amount: 'amount' } }, groups: ['A'], description: 'For those who see amounts' },
  ],
  package: { entry: 'index.html', title: 'Claims', allowedOrigins: ['https://[2001:db8::1]'], edit: { key: ['id'], columns: ['note', 'amount'], add: true } },
});
