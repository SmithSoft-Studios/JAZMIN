// The shared window.jazmin source (src/document-api.js): one installApi that renderPdf injects and that Python and
// .NET will read as text. These run the imported function against a fake window — no browser — which both exercises
// the API's logic and proves it is self-contained (it would throw here if it referenced anything but its boot
// argument and browser globals), the contract that lets another language inject its text.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { installApi } from '../src/document-api.js';

const COLUMNS = [{ name: 'id', type: 'int' }, { name: 'joined', type: 'datetime' }, { name: 'name', type: 'string' }];

function boot(overrides = {}) {
  return {
    table: 'people',
    tables: [{ name: 'people', columns: COLUMNS, rowCount: 2 }],
    columns: COLUMNS,
    metadata: { title: 'People' },
    access: { isOwner: false },
    rowCount: 2,
    mode: 'print',
    filter: { country: 'ZA' },
    rows: [
      { id: '9007199254740993', joined: '2026-01-02T03:04:05.000Z', name: 'Ada' }, // int past 2^53, datetime
      { id: 5, joined: null, name: 'Bo' },
    ],
    paths: ['logo.png'],
    origin: 'https://jazmin.invalid',
    allowedOrigins: ['https://fonts.example.com'],
    ...overrides,
  };
}

/** Install the API against a fake window/location (bare globals installApi reads), run `fn`, then restore. */
function withApi(data, pathname, fn) {
  const saved = { window: globalThis.window, location: globalThis.location };
  const window = { calls: [], ready: null };
  window.__jazminCall = (text) => { window.calls.push(JSON.parse(text)); return Promise.resolve(JSON.stringify({ result: [] })); };
  window.__jazminReady = (text) => { window.ready = text; };
  const location = { pathname, href: null };
  globalThis.window = window;
  globalThis.location = location;
  try {
    installApi(data);
    return fn(window.jazmin, window, location);
  } finally {
    globalThis.window = saved.window;
    globalThis.location = saved.location;
  }
}

test('installApi is self-contained and extractable as text', () => {
  const text = installApi.toString();
  assert.ok(text.startsWith('function installApi'), 'a named function');
  assert.ok(text.includes('window.jazmin'), 'sets window.jazmin');
});

test('installApi builds version-1 window.jazmin with the boot facts', () => {
  withApi(boot(), '/a%20b.html', (api) => {
    assert.equal(api.version, 1);
    assert.equal(api.page, 'a b.html'); // the path, percent-decoded
    assert.equal(api.table, 'people');
    assert.deepEqual(api.columns, COLUMNS);
    assert.deepEqual(api.metadata, { title: 'People' });
    assert.equal(api.online, true); // an allowed origin is set
    assert.deepEqual(api.actions, { print: false, pdf: false, image: false });
    assert.equal(api.edit, null);
    assert.deepEqual(api.paths(), ['logo.png']);
  });
});

test('filter and tables are given as copies, not the boot objects', () => {
  withApi(boot(), '/x.html', (api) => {
    assert.deepEqual(api.filter, { country: 'ZA' });
    api.filter.country = 'NA';
    assert.deepEqual(api.filter, { country: 'ZA' }, 'a fresh copy each read');
    api.tables[0].name = 'changed';
    assert.equal(api.tables[0].name, 'people', 'a fresh copy each read');
  });
});

test('rows() decodes by column type', () => {
  withApi(boot(), '/x.html', (api) => {
    const rows = api.rows();
    assert.equal(typeof rows[0].id, 'bigint'); // int past 2^53 came as a string
    assert.equal(rows[0].id, 9007199254740993n);
    assert.ok(rows[0].joined instanceof Date);
    assert.equal(rows[0].joined.toISOString(), '2026-01-02T03:04:05.000Z');
    assert.equal(rows[1].joined, null);
    assert.equal(rows[1].id, 5); // already a number
    const za = api.rows((row) => row.name === 'Ada');
    assert.equal(za.length, 1);
  });
});

test('rows() refuses a data set too large to hold, pointing at query()', () => {
  withApi(boot({ rows: null, rowCount: 50000 }), '/x.html', (api) => {
    assert.throws(() => api.rows(), /50000 rows: use jazmin\.query\(\)/);
  });
});

test('asset() resolves a known path against the origin, else null', () => {
  withApi(boot(), '/x.html', (api) => {
    assert.equal(api.asset('logo.png'), 'https://jazmin.invalid/logo.png');
    assert.equal(api.asset('missing.png'), null);
  });
});

test('setActions validates and records page pdf settings', () => {
  withApi(boot(), '/x.html', (api, window) => {
    assert.throws(() => api.setActions(null), /setActions takes/);
    assert.throws(() => api.setActions({ bogus: true }), /unknown action 'bogus'/);
    assert.throws(() => api.setActions({ pdf: 3 }), /pdf is true, false or settings/);
    api.setActions({ pdf: { format: 'A4' } });
    assert.deepEqual(window[Symbol.for('jazmin.pagePdf')], { format: 'A4' });
  });
});

test('ready(), navigate(), and the no-save surface behave as a rendered document', async () => {
  await withApi(boot(), '/x.html', async (api, window, location) => {
    api.ready({ pages: 2 });
    assert.equal(window.ready, JSON.stringify({ pages: 2 }));
    api.navigate('next.html');
    assert.equal(location.href, 'https://jazmin.invalid/next.html');
    assert.throws(() => api.savePdf(), /cannot be saved as PDF/);
    await assert.rejects(api.saveChanges(), /can't save changes/);
  });
});
