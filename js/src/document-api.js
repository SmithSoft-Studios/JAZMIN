// The window.jazmin API (version 1) a document gets when rendered outside the viewer (renderPdf/renderImage in
// server.js), kept here as one source so every library injects the same text: JavaScript imports installApi and the
// browser serializes it; Python and .NET read this file's text and inject it. It is self-contained — it reads only
// its `boot` argument and browser globals (window, location, atob/btoa, Blob, …), so it serializes and runs the same
// whether a function or text. See docs/USER-GUIDE.md section 24.1 for the API itself.

/** window.jazmin in the page, before its scripts run: the viewer's API (version 1), answered by renderPdf. */
export function installApi(boot) {
  const typesOf = new Map(boot.tables.map((t) => [t.name, new Map(t.columns.map((c) => [c.name, c.type]))]));
  const decoder = (table) => (row) => {
    const types = typesOf.get(table ?? boot.table) ?? new Map();
    const out = {};
    for (const [name, v] of Object.entries(row)) {
      const type = types.get(name);
      out[name] = v === null ? null
        : type === 'datetime' ? new Date(v)
          : type === 'int' && typeof v === 'string' ? BigInt(v)
            : type === 'float' && typeof v === 'string' ? Number(v)
              : type === 'binary' ? Uint8Array.from(atob(v), (c) => c.charCodeAt(0)) : v;
    }
    return out;
  };
  const call = (type, payload) => window.__jazminCall(JSON.stringify({ type, payload })).then((text) => {
    const answer = JSON.parse(text);
    if (answer.error) throw new Error(answer.error);
    return answer.result;
  });
  const decode = decoder(null);
  let rows = null;
  window.jazmin = {
    version: 1,
    page: decodeURIComponent(location.pathname.slice(1)),
    get metadata() { return boot.metadata; },
    get columns() { return boot.columns; },
    get access() { return boot.access; },
    get rowCount() { return boot.rowCount; },
    /** The document's own table (the one columns, rowCount and rows() describe). */
    get table() { return boot.table; },
    /** The file's tables: [{ name, columns, rowCount }] (rowCount null: this document can't read it here). */
    get tables() { return JSON.parse(JSON.stringify(boot.tables)); },
    get mode() { return boot.mode; },
    get filter() { return boot.filter ? JSON.parse(JSON.stringify(boot.filter)) : null; },
    query(filter, options) {
      const table = options && options.table != null ? String(options.table) : null;
      return call('query', { filter: filter || null, options: options || {} }).then((list) => list.map(decoder(table)));
    },
    count(filter, options) { return call('count', { filter: filter || null, table: options && options.table != null ? String(options.table) : null }); },
    rows(filter) {
      if (!boot.rows) throw new Error(`This data set has ${boot.rowCount} rows: use jazmin.query() to read it a page at a time`);
      rows ??= boot.rows.map(decode);
      return filter ? rows.filter(filter) : rows.slice();
    },
    asset(path) { return boot.paths.includes(path) ? new URL(path, `${boot.origin}/`).href : null; },
    file(path) {
      if (!boot.paths.includes(path)) return Promise.resolve(null);
      return call('file', { path }).then((f) => new Blob([Uint8Array.from(atob(f.bytes), (c) => c.charCodeAt(0))], { type: f.type }));
    },
    paths() { return boot.paths.slice(); },
    download(filename, content, type) {
      const send = (bytes) => call('download', { filename: String(filename), type: type || '', bytes: btoa(Array.from(bytes, (b) => String.fromCharCode(b)).join('')) });
      if (content instanceof Blob) content.arrayBuffer().then((b) => send(new Uint8Array(b)));
      else if (typeof content === 'string') send(new TextEncoder().encode(content));
      else send(new Uint8Array(content.buffer || content, content.byteOffset || 0, content.byteLength));
    },
    print() {},
    // Rendering is the printing: nothing more to offer. A page's own page settings (setActions pdf) are used for its PDF.
    get actions() { return { print: false, pdf: false, image: false }; },
    setActions(changes) {
      if (changes === null || typeof changes !== 'object') throw new Error('setActions takes { print, pdf, image }');
      for (const [name, value] of Object.entries(changes)) {
        if (!['print', 'pdf', 'image'].includes(name)) throw new Error(`setActions: unknown action '${name}' (print, pdf, image)`);
        if (typeof value !== 'boolean' && (value === null || typeof value !== 'object')) throw new Error(`setActions: ${name} is true, false or settings`);
        if (name === 'pdf') window[Symbol.for('jazmin.pagePdf')] = typeof value === 'object' ? JSON.parse(JSON.stringify(value)) : null;
      }
    },
    savePdf() { throw new Error('This page cannot be saved as PDF here'); },
    get edit() { return null; }, // a rendered document saves no changes
    saveChanges() { return Promise.reject(new Error("This document can't save changes here")); },
    navigate(path) { location.href = new URL(path, `${boot.origin}/`).href; },
    get online() { return boot.allowedOrigins.length > 0; },
    ready(info) { window.__jazminReady(JSON.stringify(info || {})); },
  };
}
