// The JAZMIN viewer (TASKS F-2): an installable web app, a hosted page, or a self-contained HTML file. Opens a .jzm
// on this device - nothing is uploaded - and shows its document (the package's entry page, in a sandbox), its data
// and its files. The file is read in slices with the browser reader (js/browser/jazmin-browser.js).
(function () {
  'use strict';

  const { JazminBrowser, JazminSandbox } = globalThis;
  const $ = (id) => document.getElementById(id);
  const PAGE_ROWS = 50;
  const ROWS_FOR_TEMPLATES = 20000; // jazmin.rows() is offered up to this many rows; beyond it, templates use query()

  const state = {
    blob: null, name: '', options: null, reader: null, readers: new Map(), filter: null, page: 0, total: 0, shown: null, answerTo: null,
    reportReveals: false, // the page that passed the file asked to hear of reveals (jazmin:revealed)
    pages: { pages: [], explicit: false }, pagePath: null, docReader: null, pagesOf: null, // the document's pages (spec 6.8)
    publisher: null, publisherRun: null, publisherFirst: null, sealed: false, // who published the file (spec 6.9)
  };

  const status = (message) => {
    $('jz-status').textContent = message || '';
    $('jz-reopen').hidden = true;
  };

  /**
   * Says what went wrong on the status line. A File is a snapshot: when the file changed on disk since it was opened,
   * nothing more can be read from it, and Open again chooses it afresh (when the viewer chose it: a picker, a drop, the
   * installed app).
   */
  function problem(error, before = '') {
    status(before + (error.message || String(error)));
    if (error instanceof JazminBrowser.JazminFileChangedError && state.reopen) $('jz-reopen').hidden = false;
  }

  function show(id) {
    for (const panel of ['jz-start', 'jz-unlock', 'jz-content']) $(panel).hidden = panel !== id;
  }

  // ---- choosing and unlocking a file -------------------------------------------------------------

  /**
   * Takes a file (picker, drop, file handler, an embedded copy, or the page around the viewer) and opens it, asking for
   * a key when it needs one. `answerTo`: the origin of the page that passed the file, which hears how it opens.
   * `reopen`: chooses the file again, when it changed on disk since it was opened.
   */
  async function choose(blob, name, answerTo = null, reopen = null) {
    state.blob = blob;
    state.reopen = reopen;
    state.name = name || 'file.jzm';
    state.answerTo = answerTo;
    state.readers.clear();
    waitingForNetwork = null; // another file: the last one's document no longer waits
    $('jz-name').textContent = state.name;
    $('jz-key').value = '';
    $('jz-token').value = '';
    $('jz-token-row').hidden = true;
    $('jz-error').textContent = '';
    state.publisher = null;
    state.sealed = false;
    showPublisher(null);
    state.publisherFirst = checkPublisher(blob, {});
    try {
      await open({});
    } catch (error) {
      if (!(error instanceof JazminBrowser.JazminKeyError)) return fail(error);
      $('jz-unlock-title').textContent = `${state.name} is locked`;
      status(''); // nothing is opening now: the file waits for its key
      show('jz-unlock');
      $('jz-key').focus();
      tell('locked');
    }
  }

  /** Tells the page that passed the file how it opens: 'opened', 'locked' (the key is typed here) or 'failed'. */
  function tell(outcome, message) {
    if (state.answerTo) window.parent.postMessage(Object.assign({ type: 'jazmin:status', state: outcome, name: state.name }, message ? { message } : {}), state.answerTo);
  }

  /** Opens the chosen file with these options: { key | password, unlockToken }. */
  async function open(options) {
    status('Opening…');
    const reader = await JazminBrowser.open(state.blob, options);
    state.options = options;
    state.readers.set(reader.table, reader);
    state.reader = reader;
    // The facts of an encrypted file need its key: checked again with the key that opened it.
    const p = state.publisher;
    if (p?.factsNeedKey && !p.facts && SHOWN_PUBLISHER.has(p.status) && (options.key || options.password)) {
      checkPublisher(state.blob, options.key ? { key: options.key } : { password: options.password });
    }
    await loadMasks(reader);
    await render(reader);
    status(describe(reader));
    tell('opened');
    checkWhole(reader);
    return reader;
  }

  /**
   * Checks every part of a file that isn't signed once it opens (a signature already covers every byte), so damage in a
   * part no page has read yet is shown: the bar says Damaged. A shared file is left to the checks its reads make.
   */
  async function checkWhole(reader) {
    const publisher = await state.publisherFirst;
    if (state.reader !== reader || reader.access || publisher?.status !== 'none') return;
    try {
      await reader.verify({ quick: true });
    } catch (error) {
      if (state.reader !== reader || !(error instanceof JazminBrowser.JazminFormatError)) return;
      state.publisher = { status: 'damaged', reason: error.message };
      showPublisher(state.publisher);
    }
  }

  function fail(error) {
    show(state.reader ? 'jz-content' : 'jz-start');
    problem(error, `Could not open ${state.name}: `);
    tell('failed', String(error.message || error));
  }

  async function unlock(event) {
    event.preventDefault();
    const secret = $('jz-key').value.trim();
    const token = $('jz-token').value.trim();
    const options = /^jz[ka]1-/.test(secret) ? { key: secret } : { password: secret };
    if (token) options.unlockToken = token;
    $('jz-error').textContent = '';
    // The Open button says it is opening, where the person is looking, until the file opens or the key is refused.
    const button = $('jz-unlock').querySelector('button[type="submit"]');
    button.disabled = true;
    button.textContent = 'Opening…';
    try {
      await open(options);
    } catch (error) {
      if (error instanceof JazminBrowser.JazminUnlockRequiredError) {
        $('jz-token-row').hidden = false;
        $('jz-file-id').textContent = error.fileId;
        $('jz-key-id').textContent = error.keyId;
        $('jz-token').focus();
      }
      if (error.masterKeyRefused) $('jz-key').value = ''; // don't leave a master key in the page
      $('jz-error').textContent = error.message || String(error);
      status('');
    } finally {
      button.disabled = false;
      button.textContent = 'Open';
    }
  }

  function describe(reader) {
    const parts = [`${reader.rowCount.toLocaleString()} rows`];
    if (reader.hiddenRowCount) parts.push(`${reader.hiddenRowCount.toLocaleString()} more not visible with this key`);
    if (reader.access) parts.push(reader.access.isOwner ? 'owner key' : `access key${reader.access.expires ? `, until ${new Date(reader.access.expires).toLocaleString()}` : ''}`);
    else if (reader.encrypted) parts.push('encrypted');
    return parts.join(' · ');
  }

  // ---- who published the file (spec 6.9) --------------------------------------------------------------

  const SHOWN_PUBLISHER = new Set(['certified', 'withdrawn', 'superseded']);
  const PUBLISHER_REASONS = {
    digest: 'it was changed after it was signed',
    coverage: 'bytes were added to it after it was signed',
    block: 'its signature block is damaged',
    algorithms: 'a signature was removed from it or swapped',
    signature: "a signature doesn't match it",
    chain: "a certificate wasn't issued by SmithSoft for signing documents",
    timestamp: "its time-stamp doesn't hold",
    log: "its signature isn't in SmithSoft's public log",
    revoked: "the signer's certificate was revoked before it was signed",
    facts: "its signed facts don't match",
  };
  // The bar's icons (16 x 16, drawn in the state's colour). Each badge is its icon alone; its words are its accessible
  // name and its hover text, and the text beside it says what the state means.
  const svg = (name, inner) => `<svg viewBox="0 0 16 16" data-icon="${name}" aria-hidden="true" focusable="false">${inner}</svg>`;
  const PUBLISHER_ICONS = {
    none: svg('none', '<circle cx="8" cy="8" r="6.6" fill="none" stroke="currentColor" stroke-width="1.4"/><circle cx="8" cy="5" r="0.95" fill="currentColor"/><path d="M8 7.2v4.3" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>'),
    checking: svg('checking', '<circle cx="8" cy="8" r="6.6" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M8 4.4V8l2.4 1.6" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>'),
    signed: svg('signed', '<path d="M9.6 2.6l2.8 2.8-6.3 6.3-3.4.6.6-3.4z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/><path d="M8.4 3.8l2.8 2.8" stroke="currentColor" stroke-width="1.4"/><path d="M8.6 13.6c1-.9 1.6-.9 2 0 .4.8 1 .8 1.6 0 .5-.7 1-.7 1.6-.1" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>'),
    verified: svg('verified', '<polygon points="8.00,0.40 9.66,1.82 11.80,1.42 12.53,3.47 14.58,4.20 14.18,6.34 15.60,8.00 14.18,9.66 14.58,11.80 12.53,12.53 11.80,14.58 9.66,14.18 8.00,15.60 6.34,14.18 4.20,14.58 3.47,12.53 1.42,11.80 1.82,9.66 0.40,8.00 1.82,6.34 1.42,4.20 3.47,3.47 4.20,1.42 6.34,1.82" fill="currentColor" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M5 8.3l2 2 4.1-4.3" fill="none" stroke="#fff" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>'),
    withdrawn: svg('withdrawn', '<circle cx="8" cy="8" r="6.6" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M3.4 12.6l9.2-9.2" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>'),
    replaced: svg('replaced', '<path d="M13 8a5 5 0 1 1-1.5-3.6" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><path d="M12.2 1.8v3h-3" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>'),
    invalid: svg('invalid', '<path d="M8 1.8l6.6 11.7H1.4z" fill="currentColor" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M8 6v3.6" stroke="#fff" stroke-width="1.6" stroke-linecap="round"/><circle cx="8" cy="11.6" r="0.95" fill="#fff"/>'),
  };
  // The facts of the kinds spec 6.9.3 names, in its order; other facts follow.
  const FACT_ORDER = {
    payslip: ['period', 'recipient', 'gross', 'net', 'currency'], statement: ['period', 'account', 'closing', 'currency'],
    invoice: ['number', 'date', 'buyer', 'total', 'currency'], certificate: ['subject', 'issued', 'expires'], 'tax-certificate': ['year', 'recipient'],
  };

  /**
   * Checks who published the file and shows it in the viewer's own bar, never in the document. Runs beside opening; a
   * check that can't run (the key it was given is refused) leaves what was shown.
   */
  async function checkPublisher(blob, options) {
    const run = {};
    state.publisherRun = run;
    const slow = setTimeout(() => {
      if (state.publisherRun === run && !state.publisher) showPublisher({ status: 'checking' });
    }, 300);
    let result;
    try {
      await addOn('publisher');
      result = await JazminBrowser.verifyPublisher(blob, options);
    } catch {
      result = state.publisher;
    } finally {
      clearTimeout(slow);
    }
    if (state.publisherRun !== run) return result;
    state.publisher = result;
    showPublisher(result);
    return result;
  }

  /** Whether another site's page shows this viewer: there it shows no verified publisher (spec 6.9.8). */
  function embeddedElsewhere() {
    if (window.top === window) return false;
    try {
      return window.top.location.origin !== location.origin;
    } catch {
      // A page opened from disk that shows the viewer from disk: Chrome and Safari name the frames' origins.
      const ancestors = location.ancestorOrigins;
      return !(location.protocol === 'file:' && ancestors?.length && [...ancestors].every((o) => o === 'file://' || o === 'null'));
    }
  }

  const when = (iso) => new Date(iso).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
  const day = (iso) => new Date(iso).toLocaleDateString(undefined, { dateStyle: 'medium' });

  function showPublisher(result) {
    const bar = $('jz-publisher');
    const status = result?.status;
    bar.hidden = !status || status === 'not-verified';
    $('jz-publisher-details').hidden = true;
    $('jz-publisher-more').hidden = true;
    $('jz-publisher-more').setAttribute('aria-expanded', 'false');
    $('jz-publisher-more').textContent = 'Details';
    if (bar.hidden) return;
    const shown = SHOWN_PUBLISHER.has(status);
    const embedded = shown && embeddedElsewhere();
    const test = shown && result.test === true;
    bar.dataset.state = embedded ? 'embedded' : status === 'certified' && test ? 'test' : status;
    const strong = (value) => Object.assign(document.createElement('strong'), { textContent: value });
    const who = () => {
      const trading = result.kind === 'individual' && result.organization && result.organization !== result.name ? `, trading as ${result.organization}` : '';
      return [strong(`${result.name}${trading}`)];
    };
    const what = () => (result.code ? [` · ${result.documentKind || 'document'} ${result.code}`] : []);
    let badge;
    let icon;
    let parts;
    if (status === 'checking') {
      badge = 'Checking…';
      icon = 'checking';
      parts = ['Checking who published this file…'];
    } else if (embedded) {
      badge = 'Signed';
      icon = 'signed';
      parts = ["This file is signed. An embedded viewer doesn't show who published it: open the file in the JAZMIN viewer, or confirm it with SmithSoft."];
    } else if (status === 'certified') {
      badge = `${test ? 'TEST · ' : ''}${result.kind === 'individual' ? 'Verified individual' : 'Verified publisher'}`;
      icon = 'verified';
      parts = [...who(), ...what(), test ? ' · signed under a test root, not a real certification' : ''];
    } else if (status === 'withdrawn' || status === 'superseded') {
      badge = `${test ? 'TEST · ' : ''}${status === 'withdrawn' ? 'Withdrawn' : 'Replaced'}`;
      icon = status === 'withdrawn' ? 'withdrawn' : 'replaced';
      const from = result.statusAnswer?.status === status && result.statusAnswer.from ? ` on ${day(result.statusAnswer.from)}` : '';
      parts = [...who(), status === 'withdrawn' ? ` withdrew this document${from}.` : ` issued a newer version of this document${from}.`,
        ' Its signature is still valid.'];
    } else if (status === 'none') {
      badge = 'Not signed';
      icon = 'none';
      parts = ["This file isn't signed, so who created it, and whether it has been changed, can't be confirmed. Rely on it only if you trust where it came from."];
    } else if (status === 'signed') {
      badge = 'Signed';
      icon = 'signed';
      parts = ["Signed, but who signed it isn't verified. It hasn't changed since it was signed."];
    } else if (status === 'damaged') {
      badge = 'Damaged';
      icon = 'invalid';
      parts = ["This file is damaged: part of it was changed or corrupted after it was written. Don't rely on it."];
    } else if (status === 'changed') {
      badge = 'Not valid';
      icon = 'invalid';
      parts = [`This file was signed, but ${PUBLISHER_REASONS[result.reason] ?? 'it changed after it was signed'}. Don't rely on it.`];
    } else {
      badge = 'Not valid';
      icon = 'invalid';
      parts = [`This file's publisher signature doesn't hold: ${PUBLISHER_REASONS[result.reason] ?? result.reason}. Don't rely on it.`];
    }
    const badgeEl = $('jz-publisher-badge');
    badgeEl.innerHTML = PUBLISHER_ICONS[icon]; // our own constant markup, never the file's
    if (test && !embedded) badgeEl.append(Object.assign(document.createElement('span'), { className: 'pub-test', textContent: 'TEST' }));
    badgeEl.setAttribute('aria-label', badge);
    badgeEl.title = badge;
    $('jz-publisher-text').replaceChildren(...parts);
    if (!shown || embedded) return;

    // Details: the certificate, when it was signed, co-signers, the facts, and how fresh the status is.
    const rows = [];
    const row = (term, value) => {
      if (value === null || value === undefined || value === '') return;
      rows.push(Object.assign(document.createElement('dt'), { textContent: term }), Object.assign(document.createElement('dd'), { textContent: value }));
    };
    const note = (className, value) => rows.push(Object.assign(document.createElement('p'), { className, textContent: value }));
    if (test) note('pub-warning', 'TEST BUILD: this viewer trusts a test root, whose keys are published. Nothing it shows as verified is real.');
    row(result.kind === 'individual' ? 'Verified individual' : 'Verified publisher', result.name);
    if (result.organization && result.organization !== result.name) row(result.kind === 'individual' ? 'Trading as' : 'Organisation', result.organization);
    row('Registration', result.registration);
    row('Country', result.country);
    row('Domain', result.domain);
    row('Document', result.code ? `${result.documentKind || 'document'} ${result.code}` : null);
    row('Signed', result.timestamp ? `${when(result.timestamp)} (time-stamped)` : null);
    row('Credential', result.credential);
    for (const c of result.cosigners) row('Co-signed by', [c.name, c.registration].filter(Boolean).join(', '));
    if (result.facts) {
      const order = FACT_ORDER[result.documentKind] ?? [];
      const names = [...order.filter((n) => n in result.facts), ...Object.keys(result.facts).filter((n) => !order.includes(n))];
      for (const n of names) row(n.charAt(0).toUpperCase() + n.slice(1), result.facts[n]);
    } else if (result.factsNeedKey) row('Signed facts', 'Unlock the file to see them.');
    row('Revocation check', result.checkedAt ? `as of ${when(result.checkedAt)}, on this device` : 'none held: checked on this device only');
    note('pub-note', "This is this viewer's own check. For a decision that matters, confirm the document with SmithSoft.");
    $('jz-publisher-details').replaceChildren(...rows);
    $('jz-publisher-more').hidden = false;
  }

  $('jz-publisher-more').addEventListener('click', () => {
    const show = $('jz-publisher-details').hidden;
    $('jz-publisher-details').hidden = !show;
    $('jz-publisher-more').setAttribute('aria-expanded', String(show));
    $('jz-publisher-more').textContent = show ? 'Hide details' : 'Details';
  });

  // ---- showing a file ----------------------------------------------------------------------------

  /**
   * The document's pages this key sees (spec 6.8): package.pages in order, then pages in its file groups' directories
   * by order (none last), then by path. explicit: whether the file names pages at all (else its entry is the one page).
   */
  function documentPages(settings, files) {
    const seen = new Set(files.map((f) => f.path));
    const listed = (Array.isArray(settings.pages) ? settings.pages : [])
      .filter((p) => p && typeof p.path === 'string' && typeof p.title === 'string' && seen.has(p.path));
    const own = files.filter((f) => f.page && !listed.some((p) => p.path === f.path)).map((f) => ({ path: f.path, ...f.page }))
      .sort((a, b) => (a.order ?? Infinity) - (b.order ?? Infinity) || (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
    const pages = [...listed, ...own];
    if (pages.length) return { pages, explicit: true };
    return { pages: settings.entry ? [{ path: settings.entry, title: settings.title || 'Document' }] : [], explicit: false };
  }

  /** A file the document uses, which the Files tab leaves out: one of its pages, or in package.files (spec 6.8). */
  function documentFile(path) {
    if (state.pages.explicit && state.pages.pages.some((p) => p.path === path)) return true;
    const own = state.reader.package?.files;
    return Array.isArray(own) && own.some((f) => typeof f === 'string' && (f.endsWith('/') ? path.startsWith(f) : f === path));
  }

  async function render(reader) {
    show('jz-content');
    $('jz-export').hidden = false;
    document.title = `${reader.package?.title || state.name} - JAZMIN viewer`;
    const select = $('jz-table');
    select.replaceChildren(...reader.tables.map((t) => new Option(t || '(table)', t, false, t === reader.table)));
    $('jz-table-label').hidden = reader.tables.length < 2;
    if (state.pagesOf !== state.reader) state.pagePath = null; // another file: its first page
    state.pagesOf = state.reader;
    state.pages = documentPages(reader.package || {}, await reader.files());
    const hasDocument = state.pages.pages.length > 0;
    $('jz-tab-document').hidden = !hasDocument;
    state.filter = null;
    state.page = 0;
    $('jz-filter').value = '';
    await Promise.all([showRows(), showFiles(), showSavedShapes(reader)]);
    selectTab(state.shown && (state.shown !== 'document' || hasDocument) ? state.shown : hasDocument ? 'document' : 'data');
    if (hasDocument) await showDocument(reader);
  }

  function selectTab(name) {
    state.shown = name;
    for (const tab of document.querySelectorAll('[role="tab"]')) {
      const selected = tab.dataset.tab === name;
      tab.setAttribute('aria-selected', String(selected));
      $(`jz-pane-${tab.dataset.tab}`).hidden = !selected;
    }
  }

  const cell = (value) => {
    if (value === null || value === undefined) return null;
    if (value instanceof Date) return value.toISOString();
    if (value instanceof Uint8Array) return `${value.length} bytes`;
    // json values, and lists and objects (nested columns), whose parts may be large integers or binary data
    if (typeof value === 'object') return JSON.stringify(value, (k, v) => (typeof v === 'bigint' ? String(v) : v instanceof Uint8Array ? `${v.length} bytes` : v));
    return String(value);
  };

  /** A column's type, with a list's item or an object's fields: list<object{sku: string?, qty: int}>. */
  const typeName = (c) => {
    const part = (p) => `${typeName(p)}${p.nullable ? '?' : ''}`;
    if (c.type === 'list' && c.item) return `list<${part(c.item)}>`;
    if (c.type === 'object' && c.fields) return `object{${c.fields.map((f) => `${f.name}: ${part(f)}`).join(', ')}}`;
    return c.type;
  };

  // ---- searching: a page of rows at once, the total counted while they show -------------------------------------------

  const work = { page: null, count: null, export: null }; // the page being read, the count running, an export (AbortControllers)
  const OVERLAY_AFTER_MS = 250; // a page found sooner shows without an overlay flashing up
  const elapsed = (ms) => (ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1)} s`);
  const percent = (p) => (p ? Math.floor((p.done / p.total) * 100) : 0);

  /**
   * Shows a page of the rows matching the filter. The page is read first and shown as soon as it is found; the total
   * is counted after it, while the rows show, with its progress and Stop beside it. A page that takes a moment to find
   * (few matches, far apart) is searched under an overlay that says how far it is, with Stop.
   */
  async function showRows() {
    work.page?.abort();
    const page = (work.page = new AbortController());
    const reader = state.reader;
    const filter = state.filter;
    const key = JSON.stringify(filter);
    const offset = state.page * PAGE_ROWS;
    if (state.countReader !== reader || state.countKey !== key) {
      // Another filter or file: a count still running for the last one is of no use.
      work.count?.abort();
      work.count = null;
      Object.assign(state, { countReader: reader, countKey: key, total: null, counted: null, countStopped: false, countError: null, started: performance.now() });
      // The last filter's result no longer applies.
      $('jz-data-status').textContent = 'Searching…';
      $('jz-count-stop').hidden = true;
    }
    const busy = busyWith(`Searching ${reader.rowCount.toLocaleString()} rows…`, ['match', 'matches'], stopSearch);
    let rows;
    try {
      ({ rows } = await reader.query(filter, { offset, limit: PAGE_ROWS, total: false, signal: page.signal, onProgress: busy.progress }));
    } catch (error) {
      if (page.signal.aborted) return; // a newer search, or Stop
      throw error;
    } finally {
      busy.end(work.page === page);
      if (work.page === page) work.page = null;
    }
    showTable(reader, rows);
    state.shownRows = rows.length;
    // The total: every row without a filter; a page that isn't full ends the matches; otherwise it is counted.
    if (state.total === null) {
      if (!filter) state.total = reader.rowCount;
      else if (rows.length < PAGE_ROWS && (rows.length || !offset)) state.total = offset + rows.length;
      if (state.total !== null) state.elapsed = performance.now() - state.started;
      else if (!work.count && !state.countStopped) countMatches(reader, filter, key);
    }
    showStatus();
  }

  /** Counts the filter's matches while its first page shows: progress a few times a second, Stop beside it. */
  async function countMatches(reader, filter, key) {
    const counting = (work.count = new AbortController());
    const current = () => state.countReader === reader && state.countKey === key;
    let painted = 0;
    try {
      const total = await reader.count(filter, {
        signal: counting.signal,
        onProgress: (p) => {
          state.counted = p;
          if (performance.now() - painted > 100) {
            painted = performance.now();
            showStatus();
          }
        },
      });
      if (current()) Object.assign(state, { total, elapsed: performance.now() - state.started });
    } catch (error) {
      if (current()) Object.assign(state, { countStopped: true, countError: counting.signal.aborted ? null : error.message || String(error) });
      if (current() && error instanceof JazminBrowser.JazminFileChangedError) problem(error);
    } finally {
      if (work.count === counting) work.count = null;
      if (current()) showStatus();
    }
  }

  /** The line above the rows: which rows show, of how many - or how far counting them is. */
  function showStatus() {
    const shown = state.shownRows || 0;
    const offset = state.page * PAGE_ROWS;
    const range = `Rows ${(shown ? offset + 1 : 0).toLocaleString()}–${(offset + shown).toLocaleString()}`;
    const atLeast = Math.max(state.counted?.matches ?? 0, offset + shown).toLocaleString();
    let text;
    if (state.total !== null) {
      text = `${range} of ${state.total.toLocaleString()}${state.filter ? ` matching the filter · ${elapsed(state.elapsed)}` : ''}`;
    } else if (state.countError) {
      text = `${range} · at least ${atLeast} matches (counting failed: ${state.countError})`;
    } else if (state.countStopped) {
      text = `${range} · at least ${atLeast} matches (counting stopped)`;
    } else {
      text = `${range} · ${atLeast} matches so far · counting ${percent(state.counted)}%`;
    }
    $('jz-data-status').textContent = text;
    $('jz-count-stop').hidden = !(work.count && state.total === null);
    $('jz-prev').disabled = state.page === 0;
    $('jz-next').disabled = state.total !== null ? offset + shown >= state.total : shown < PAGE_ROWS;
  }

  let onBusyStop = stopSearch;

  /**
   * The overlay over the rows, for work that takes a moment (it shows only after OVERLAY_AFTER_MS): `title`, how far it
   * is and how many `nouns` so far from each progress report, and Stop, which calls `stop`. Returns { progress(p),
   * end(hide) }: end clears it; hide: false when newer work has the overlay now.
   */
  function busyWith(title, nouns, stop) {
    let progress = null;
    let painted = 0;
    const paint = () => {
      const n = progress?.matches ?? 0;
      $('jz-busy-title').textContent = title;
      $('jz-busy-detail').textContent = progress ? `${percent(progress)}% · ${n.toLocaleString()} ${n === 1 ? nouns[0] : nouns[1]} so far` : 'Starting…';
      $('jz-busy-bar').style.width = `${percent(progress)}%`;
    };
    const timer = setTimeout(() => {
      onBusyStop = stop;
      $('jz-busy').hidden = false;
      state.busyShown = (state.busyShown || 0) + 1;
      paint();
    }, OVERLAY_AFTER_MS);
    return {
      progress(p) {
        progress = p;
        if (!$('jz-busy').hidden && performance.now() - painted > 50) {
          painted = performance.now();
          paint();
        }
      },
      end(hide = true) {
        clearTimeout(timer);
        if (hide) $('jz-busy').hidden = true;
      },
    };
  }

  // ---- export with a shape: written here, checked against the columns this key can see, previewed, exported -----------

  const PREVIEW_CHARS = 20000;
  const shapeLine = (ok, text) => {
    $('jz-shape-check').className = `shape-check ${ok ? 'ok' : 'bad'}`;
    $('jz-shape-check').textContent = text;
  };
  /** Until the shape is checked again, no ✓ or mistake for text that has changed. */
  const shapeChecking = () => {
    $('jz-shape-check').className = 'shape-check';
    $('jz-shape-check').textContent = 'Checking…';
  };

  /**
   * The export shapes saved in the file that this key can use (the default first): each exports as JSON or XML from the
   * Export menu, and can start the shape box.
   */
  async function showSavedShapes(reader) {
    let shapes = [];
    try {
      shapes = await withAddOn(() => reader.shapes());
    } catch {
      // a file whose shapes can't be read still shows its rows
    }
    state.savedShapes = shapes.sort((a, b) => Number(Boolean(b.default)) - Number(Boolean(a.default)));
    $('jz-saved-list').replaceChildren(...state.savedShapes.map((s) => {
      const row = document.createElement('div');
      row.className = 'saved-shape';
      row.title = [s.description, s.table && `Reads the table ${s.table}`].filter(Boolean).join(' - ');
      const name = document.createElement('span');
      name.className = 'name';
      name.textContent = s.name;
      row.append(name);
      if (s.default) {
        const badge = document.createElement('span');
        badge.className = 'badge';
        badge.textContent = 'default';
        row.append(badge);
      }
      for (const format of ['json', 'xml']) {
        const button = document.createElement('button');
        button.type = 'button';
        button.setAttribute('role', 'menuitem');
        button.dataset.savedFormat = format;
        button.textContent = format.toUpperCase();
        button.setAttribute('aria-label', `Export ${s.name} as ${format.toUpperCase()}`);
        button.addEventListener('click', () => exportSaved(s, format));
        row.append(button);
      }
      return row;
    }));
    $('jz-saved-shapes').hidden = state.savedShapes.length === 0;
  }

  /** Does a saved shape read the table shown now (so the filter, on its columns, applies)? */
  const readsShownTable = (s) => (s.table ?? state.reader.tables[0]) === state.reader.table;

  /** Exports with a saved shape, by name: the filter's rows when it reads the table shown, else every row. */
  function exportSaved(saved, format) {
    exportRows(format, saved.name, { filtered: readsShownTable(saved), label: saved.name });
  }

  function openShape() {
    $('jz-export-menu').open = false;
    // Saved shapes of the table shown can start the box (the box checks against this table's columns).
    const own = (state.savedShapes ?? []).filter(readsShownTable);
    $('jz-shape-saved').replaceChildren(new Option('a shape saved in this file…', ''), ...own.map((s) => new Option(s.name, s.name)));
    $('jz-shape-start').hidden = own.length === 0;
    if (!$('jz-shape-text').value.trim() || state.shapeReader !== state.reader) {
      // A first shape for this file: its first columns, one row each.
      $('jz-shape-text').value = JSON.stringify({ $rows: Object.fromEntries(state.reader.columns.slice(0, 4).map((c) => [c.name, c.name])) }, null, 2);
      state.shapeReader = state.reader;
    }
    $('jz-shape-output').hidden = true;
    $('jz-shape-note').textContent = '';
    shapeChecking();
    $('jz-shape').showModal();
    checkShape();
  }

  /** The shape, parsed and checked against this file's tables and the columns this key can see; null if it doesn't fit. */
  async function checkShape() {
    const text = $('jz-shape-text').value;
    let shape;
    try {
      shape = JSON.parse(text);
    } catch (error) {
      shapeLine(false, `Not JSON: ${error.message}`);
      return null;
    }
    try {
      await addOn('shapes');
      await JazminBrowser.shapeSchema(state.reader, shape);
    } catch (error) {
      if ($('jz-shape-text').value === text) shapeLine(false, error.message);
      return null;
    }
    if ($('jz-shape-text').value === text) shapeLine(true, '✓ The shape fits the columns this key can see');
    return shape;
  }

  const shapeFilter = () => ($('jz-shape-filtered').checked ? state.filter : null);

  /** The beginning of the shape's output, pretty, for this file (and the filter): enough to see its structure. */
  async function previewShape() {
    const shape = await checkShape();
    if (!shape) return;
    const started = performance.now();
    $('jz-shape-note').textContent = 'Making a preview…';
    try {
      const text = await withAddOn(() => JazminBrowser.toJSON(state.reader, { shape, pretty: true, filter: shapeFilter(), maxLength: PREVIEW_CHARS }));
      const cut = text.length >= PREVIEW_CHARS;
      $('jz-shape-output').textContent = cut ? `${text}\n…` : text;
      $('jz-shape-output').hidden = false;
      $('jz-shape-note').textContent = `Preview: ${cut ? `the first ${PREVIEW_CHARS.toLocaleString()} characters` : 'the whole output'} · ${elapsed(performance.now() - started)}`;
    } catch (error) {
      $('jz-shape-note').textContent = `Preview: ${error.message || error}`;
    }
  }

  async function shapeSchemaShown() {
    const shape = await checkShape();
    if (!shape) return;
    await addOn('shapes');
    $('jz-shape-output').textContent = JSON.stringify(await JazminBrowser.shapeSchema(state.reader, shape), null, 2);
    $('jz-shape-output').hidden = false;
    $('jz-shape-note').textContent = "The JSON Schema (draft 2020-12) of the shape's JSON output";
  }

  async function exportShaped(format) {
    const shape = await checkShape();
    if (!shape) return;
    $('jz-shape').close();
    exportRows(format, shape, { filtered: $('jz-shape-filtered').checked });
  }

  // ---- export: the rows the filter matches, as CSV, JSON or XML -----------------------------------------------------

  /**
   * Saves the rows the filter matches (every row without one; all rows with { filtered: false }), with the browser
   * reader's exports, as they are or in a `shape`; Stop ends it.
   */
  async function exportRows(format, shape, { filtered = true, label } = {}) {
    $('jz-export-menu').open = false;
    work.export?.abort();
    const job = (work.export = new AbortController());
    const reader = state.reader;
    const filter = filtered ? state.filter : null;
    const what = label
      ? `'${label}'${filter ? ' for the matching rows' : ''}` // a saved shape: it may read another table
      : `${filter ? 'the matching rows' : `${reader.rowCount.toLocaleString()} rows`}${shape ? ', shaped,' : ''}`;
    const busy = busyWith(`Exporting ${what} as ${format.toUpperCase()}…`, ['row', 'rows'], () => job.abort());
    const note = $('jz-export-note');
    note.hidden = false;
    note.textContent = `Exporting ${what} as ${format.toUpperCase()}…`;
    const started = performance.now();
    // Masked columns (spec 7.6.8): exported as they show unless the person asks for the revealed values, and the file
    // allows it for that column.
    const revealMasked = $('jz-export-reveal').checked ? exportableMasks().map((m) => m.column) : false;
    const keptMasked = masking.columns.filter((m) => !(revealMasked || []).includes(m.column)).map((m) => m.column);
    try {
      if (shape) {
        await addOn('shapes');
        await checkShapeReveals(reader, shape, revealMasked || []);
      }
      const blob = await JazminBrowser.exportBlob(reader, format, { filter, shape, revealMasked, signal: job.signal, onProgress: busy.progress });
      const shaped = !shape ? '' : label ? `-${label.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'shaped'}` : '-shaped';
      const name = `${state.name.replace(/\.jzm$/i, '')}${filter ? '-filtered' : ''}${shaped}.${format}`;
      await save(name, blob);
      note.textContent = `Saved ${name} · ${(blob.size / 1048576).toFixed(blob.size < 10485760 ? 2 : 1)} MB in ${elapsed(performance.now() - started)}`
        + (keptMasked.length && !shape ? ` · ${keptMasked.join(', ')} exported masked` : '');
    } catch (error) {
      note.textContent = job.signal.aborted ? 'Export stopped.' : `Export: ${error.message || error}`;
    } finally {
      busy.end();
      if (work.export === job) work.export = null;
    }
  }

  /** The unlocked masked columns the file lets the person export revealed (package.masks.<column>.export). */
  const exportableMasks = () => masking.columns.filter((m) => m.lock.unlocked && maskSettings(m).export !== false);

  /** The Export menu's "Include revealed values": offered once a masked column it may export is unlocked; unticked. */
  function showExportReveal() {
    const exportable = exportableMasks();
    $('jz-export-reveal-row').hidden = exportable.length === 0;
    $('jz-export-reveal').checked = false;
    $('jz-export-reveal-text').textContent = `Include revealed values (${exportable.map((m) => m.column).join(', ')})`;
  }

  /**
   * A shape reads columns directly, so one that reads an unlocked masked column whose values aren't to be exported is
   * refused: checked by the shape's schema on readers that leave those columns out (its own table and those it links).
   */
  async function checkShapeReveals(reader, shape, revealed) {
    const hiding = async (t) => {
      const masks = typeof t.masked === 'function' ? await t.masked() : [];
      const hidden = new Set(masks.filter((m) => m.lock.unlocked && !(t === state.reader && revealed.includes(m.column))).map((m) => m.column));
      if (!hidden.size) return t;
      return {
        table: t.table, tables: t.tables, columns: t.columns.filter((c) => !hidden.has(c.name)), shapes: () => t.shapes(),
        openTable: async (name) => hiding(await t.openTable(name)),
      };
    };
    try {
      await JazminBrowser.shapeSchema(await hiding(reader), shape);
    } catch (error) {
      if (!/unknown or hidden column/.test(error.message)) throw error;
      throw new Error('This shape reads a masked column whose values aren\'t exported: tick "Include revealed values" in the Export menu to export them');
    }
  }

  /** Stop on the overlay: the search ends, and the rows it was looking for aren't shown. */
  function stopSearch() {
    work.page?.abort();
    work.count?.abort();
    work.count = null;
    state.countKey = undefined; // applying the filter again searches again
    $('jz-busy').hidden = true;
    $('jz-rows').tBodies[0].replaceChildren();
    $('jz-data-status').textContent = 'Search stopped. Apply the filter to search again.';
    $('jz-prev').disabled = true;
    $('jz-next').disabled = true;
  }

  function showTable(reader, rows) {
    hideRevealed(); // the cells revealed are about to go
    const shown = shownColumns(reader);
    const head = document.createElement('tr');
    for (const d of shown) {
      const th = document.createElement('th');
      if (d.mask) maskHeader(th, d.mask);
      else {
        th.textContent = d.column.name;
        th.title = [typeName(d.column), d.column.description].filter(Boolean).join(' - ');
      }
      head.append(th);
    }
    $('jz-rows').tHead.replaceChildren(head);
    $('jz-rows').tBodies[0].replaceChildren(...rows.map((row) => {
      const tr = document.createElement('tr');
      for (const d of shown) {
        const td = document.createElement('td');
        const text = d.mask ? null : cell(row[d.column.name]);
        if (d.mask) maskCell(td, d.mask, row);
        else if (text === null) {
          td.textContent = 'null';
          td.className = 'null';
        } else {
          td.textContent = text;
          td.title = text;
        }
        tr.append(td);
      }
      return tr;
    }));
  }

  // ---- masked columns (spec 7.6.8) --------------------------------------------------------------------------------
  // A masked column shows as one column in its place: a row's value from its unmasked column when it has one, else
  // what it shows (its shown column, or ••••). Once its lock is unlocked a value shows on Reveal, for a while, and is
  // masked again when that time is up, when the window is hidden, or after a time without input: for people who walk
  // away from an open screen. The file's package.masks sets these per column. A value is in the page only while shown.

  const MASK_DEFAULTS = { reveal: 'value', seconds: 30, whenHidden: true, idleSeconds: 60 };
  const DOTS = '••••';
  const masking = { columns: [], revealed: new Set(), tick: null, lastInput: Date.now() };

  async function loadMasks(reader) {
    masking.columns = typeof reader.masked === 'function' ? await reader.masked() : [];
    showExportReveal();
  }

  const maskSettings = (m) => ({ ...MASK_DEFAULTS, ...(state.reader.package?.masks?.[m.column] ?? {}) });

  /** The columns as shown: each masked column in its place, its masked, shown and unmasked columns not shown apart. */
  function shownColumns(reader) {
    const masks = masking.columns;
    if (!masks.length) return reader.columns.map((column) => ({ column }));
    const apart = new Set(masks.flatMap((m) => [m.column, m.shown, m.unmasked]).filter(Boolean));
    const out = [];
    reader.columns.forEach((column, i) => {
      for (const m of masks) if (m.at === i) out.push({ mask: m });
      if (!apart.has(column.name)) out.push({ column });
    });
    for (const m of masks) if (m.at >= reader.columns.length) out.push({ mask: m });
    return out;
  }

  function maskHeader(th, m) {
    th.textContent = m.column;
    th.title = `${m.type} - masked until lock '${m.lock.id}' is unlocked`;
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'small mask-head';
    if (!m.lock.unlocked) {
      button.textContent = '\u{1F512} Unlock…';
      button.title = `Unlock '${m.lock.id}' to reveal ${m.column}`;
      button.addEventListener('click', () => unlockFile(m.lock).then(async (done) => {
        if (!done) return;
        await loadMasks(state.reader); // the reader was built again with the column (spec 7.6.8)
        await Promise.all([showRows(), showFiles()]);
      }).catch(problem));
    } else if (maskSettings(m).reveal === 'column') {
      button.textContent = 'Reveal column';
      button.addEventListener('click', () => {
        const cells = [...$('jz-rows').tBodies[0].querySelectorAll('td.masked')].filter((td) => td.jazminMask?.m === m && td.jazminMask.value != null);
        for (const td of cells) reveal(td, false);
        report(m, 'column');
      });
    } else return;
    th.append(' ', button);
  }

  function maskCell(td, m, row) {
    const open = m.unmasked ? row[m.unmasked] : null;
    if (open !== null && open !== undefined) { // a row that isn't masked
      td.textContent = cell(open);
      td.title = td.textContent;
      return;
    }
    const value = m.lock.unlocked ? row[m.column] : undefined;
    if (value === null) { // unlocked, and empty
      td.textContent = 'null';
      td.className = 'null';
      return;
    }
    td.className = 'masked';
    const text = document.createElement('span');
    text.className = 'mask-shown';
    text.textContent = (m.shown && row[m.shown] != null ? cell(row[m.shown]) : null) ?? DOTS;
    td.append(text);
    if (value === undefined) {
      td.title = `Masked: unlock '${m.lock.id}' to reveal it`;
      return;
    }
    td.jazminMask = { m, value: cell(value), shown: text.textContent, timer: 0 };
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'small reveal';
    button.textContent = 'Reveal';
    button.addEventListener('click', () => (masking.revealed.has(td) ? hide(td) : reveal(td, true)));
    td.append(' ', button);
  }

  /** Shows a masked value; one at a time in its column unless the column reveals whole. */
  function reveal(td, one) {
    const info = td.jazminMask;
    const settings = maskSettings(info.m);
    if (one && settings.reveal !== 'column') for (const other of [...masking.revealed]) if (other.jazminMask.m === info.m) hide(other);
    td.querySelector('.mask-shown').textContent = info.value;
    td.classList.add('revealed');
    info.until = settings.seconds > 0 ? Date.now() + settings.seconds * 1000 : 0;
    masking.revealed.add(td);
    masking.lastInput = Date.now();
    countdown(td);
    if (one) report(info.m, 'value');
    masking.tick ??= setInterval(tick, 1000);
  }

  function hide(td) {
    const info = td.jazminMask;
    td.querySelector('.mask-shown').textContent = info.shown;
    td.classList.remove('revealed');
    td.querySelector('.reveal').textContent = 'Reveal';
    masking.revealed.delete(td);
    if (!masking.revealed.size) {
      clearInterval(masking.tick);
      masking.tick = null;
    }
  }

  function hideRevealed(when = () => true) {
    for (const td of [...masking.revealed]) if (when(maskSettings(td.jazminMask.m))) hide(td);
  }

  function countdown(td) {
    const left = td.jazminMask.until ? Math.max(0, Math.ceil((td.jazminMask.until - Date.now()) / 1000)) : 0;
    td.querySelector('.reveal').textContent = left ? `Hide (${left} s)` : 'Hide';
  }

  /** Once a second while values show: their time, and the time without input. */
  function tick() {
    const now = Date.now();
    for (const td of [...masking.revealed]) {
      const { until, m } = td.jazminMask;
      const idle = maskSettings(m).idleSeconds;
      if ((until && now >= until) || (idle > 0 && now - masking.lastInput >= idle * 1000)) hide(td);
      else countdown(td);
    }
  }

  /** Tells the page that passed the file of a reveal, when it asked to hear of them: the column and lock, never the value or row. */
  function report(m, scope) {
    if (!state.reportReveals || !state.answerTo) return;
    window.parent.postMessage({ type: 'jazmin:revealed', name: state.name, table: state.reader.table, column: m.column, lock: m.lock.id, scope }, state.answerTo);
  }

  for (const type of ['pointerdown', 'keydown', 'wheel', 'touchstart']) addEventListener(type, () => { masking.lastInput = Date.now(); }, { passive: true, capture: true });
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) hideRevealed((s) => s.whenHidden);
  });
  addEventListener('blur', () => hideRevealed((s) => s.whenHidden));
  addEventListener('beforeprint', () => hideRevealed()); // printed and saved as PDF masked

  async function applyFilter(event) {
    event.preventDefault();
    const text = $('jz-filter').value.trim();
    try {
      state.filter = text ? JSON.parse(text) : null;
      state.page = 0;
      await showRows();
    } catch (error) {
      $('jz-data-status').textContent = `Filter: ${error.message}`;
      if (error instanceof JazminBrowser.JazminFileChangedError) problem(error);
    }
  }

  async function showFiles() {
    // A file marked list: false, a page of the document or one of its own files (package.files) is one the document
    // uses (a script, a font): the page still has it.
    const list = (await state.reader.files()).filter((f) => f.actions?.list !== false && !documentFile(f.path));
    $('jz-tab-files').hidden = list.length === 0;
    $('jz-files-status').textContent = list.length ? `${list.length} file${list.length === 1 ? '' : 's'} visible with this key` : '';
    $('jz-files').replaceChildren(...list.map((f) => {
      const li = document.createElement('li');
      const name = document.createElement('span');
      name.className = 'path';
      name.textContent = f.path;
      const size = document.createElement('span');
      size.className = 'hint';
      size.textContent = `${f.type}, ${f.size.toLocaleString()} bytes`;
      li.append(name, size);
      if (f.lock && !f.lock.unlocked) {
        // Locked (spec 6.8.1): a password, an unlock token from the owner's key service, or both open it.
        const locked = document.createElement('span');
        locked.className = 'locked';
        locked.textContent = '\u{1F512} Locked';
        locked.title = `Lock '${f.lock.id}'`;
        const button = document.createElement('button');
        button.type = 'button';
        button.textContent = 'Unlock…';
        button.addEventListener('click', () => unlockFile(f.lock).then(async (done) => {
          if (!done) return;
          await showFiles();
          if (frameReader) await showDocument(frameReader); // the document's page gets the files just unlocked
        }).catch(problem));
        li.append(locked, button);
        return li;
      }
      if (f.actions?.save !== false) { // the file's writer may keep viewers from offering it as a download
        const button = document.createElement('button');
        button.type = 'button';
        button.textContent = 'Download';
        button.addEventListener('click', () => save(f.path.split('/').pop(), state.reader.fileBlob(f.path)).catch(problem));
        li.append(button);
      }
      return li;
    }));
  }

  /**
   * Asks for what a lock needs (its password, an unlock token, or both) and opens it for as long as the file is open.
   * Resolves true once unlocked, false when cancelled; a wrong password or token is shown and asked again.
   */
  function unlockFile(lock) {
    const dialog = $('jz-lock');
    const form = $('jz-lock-form');
    const needsPassword = lock.kind !== 'online';
    const needsToken = lock.kind !== 'password';
    $('jz-lock-title').textContent = `Unlock '${lock.id}'`;
    $('jz-lock-what').textContent = `This lock needs ${needsPassword && needsToken ? 'a password and an unlock token'
      : needsPassword ? 'a password' : 'an unlock token'} as well as your key. Nothing leaves this device.`;
    $('jz-lock-password-row').hidden = !needsPassword;
    $('jz-lock-token-row').hidden = !needsToken;
    $('jz-lock-password').value = '';
    $('jz-lock-token').value = '';
    $('jz-lock-error').textContent = '';
    // The lock's key service (spec 6.8.2), which the file names (signed by its owner in shared files): the person signs
    // in there, in a window of its own, and it posts the token back. Only its answers about this file and lock count.
    const service = needsToken && lock.keyService ? new URL(lock.keyService) : null;
    $('jz-lock-service').hidden = !service;
    $('jz-lock-service').textContent = service ? `Sign in at ${service.host}` : '';
    $('jz-lock-token-hint').textContent = service
      ? `${service.host} gives you the token after you sign in there. Or paste one it gave you.`
      : "The file owner's key service gives it to you, after its own checks (signing in, a code from your authenticator app).";
    let signIn = null;
    return new Promise((resolve) => {
      const finish = (done) => {
        form.removeEventListener('submit', submit);
        $('jz-lock-cancel').removeEventListener('click', cancel);
        $('jz-lock-service').removeEventListener('click', openService);
        removeEventListener('message', answered);
        dialog.removeEventListener('cancel', cancel);
        dialog.close();
        resolve(done);
      };
      const openService = () => {
        const url = new URL(service.href);
        url.searchParams.set('jazmin', 'unlock');
        url.searchParams.set('file', state.reader.fileId);
        url.searchParams.set('lock', lock.id);
        url.searchParams.set('origin', location.origin); // "null" for a viewer opened from disk
        signIn = window.open(url.href, 'jazmin-key-service', 'popup,width=480,height=680');
        $('jz-lock-error').textContent = signIn ? `Sign in at ${service.host} in the window that opened…` : 'The browser blocked the sign-in window: allow pop-ups for this page.';
      };
      const answered = (event) => {
        const m = event.data;
        if (!service || event.origin !== service.origin || !m || m.type !== 'jazmin:file-unlock') return;
        if (m.file !== state.reader.fileId || m.lock !== lock.id || typeof m.token !== 'string') return;
        signIn?.close();
        $('jz-lock-token').value = m.token;
        if (needsPassword && !$('jz-lock-password').value) {
          $('jz-lock-error').textContent = `Signed in at ${service.host}: now the password.`;
          $('jz-lock-password').focus();
        } else {
          form.requestSubmit();
        }
      };
      const cancel = (event) => {
        event.preventDefault();
        finish(false);
      };
      const submit = async (event) => {
        event.preventDefault();
        $('jz-lock-error').textContent = 'Unlocking…';
        try {
          await state.reader.unlock(lock.id, {
            ...(needsPassword ? { password: $('jz-lock-password').value } : {}), ...(needsToken ? { unlockToken: $('jz-lock-token').value } : {}),
          });
          finish(true);
        } catch (error) {
          $('jz-lock-error').textContent = error.message;
        }
      };
      form.addEventListener('submit', submit);
      $('jz-lock-cancel').addEventListener('click', cancel);
      if (service) {
        $('jz-lock-service').addEventListener('click', openService);
        addEventListener('message', answered);
      }
      dialog.addEventListener('cancel', cancel);
      dialog.showModal();
      (needsPassword ? $('jz-lock-password') : $('jz-lock-token')).focus();
    });
  }

  /**
   * Downloads a file the viewer made. Nothing else keeps it: the link's address lets it go after a minute, so a large
   * export's memory is given back.
   */
  async function save(filename, blobOrPromise) {
    const blob = await blobOrPromise;
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = filename;
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 60000);
  }

  // ---- the document: the package's entry page, in a sandbox ----------------------------------------

  /**
   * The sandbox's security policy, from the signed package settings: allowed origins are its only network access, for
   * scripts, styles, images, fonts, audio and video, and requests.
   */
  function policy(settings) {
    // Keep only clean https origins (spec 6.8). The reader already drops anything else, but the policy is built
    // here too, so a stray entry (http, a bare word, '*', or a ';' that would inject a directive) never reaches it.
    const httpsOrigin = (o) => {
      if (typeof o !== 'string') return false;
      try {
        const u = new URL(o);
        return u.protocol === 'https:' && u.origin === o;
      } catch {
        return false;
      }
    };
    const origins = (settings.allowedOrigins || []).filter(httpsOrigin).join(' ');
    const extra = origins ? ` ${origins}` : '';
    return [
      "default-src 'none'",
      `script-src 'unsafe-inline' blob:${settings.allowWasm ? " 'wasm-unsafe-eval'" : ''}${extra}`,
      `style-src 'unsafe-inline' blob:${extra}`,
      `img-src blob: data:${extra}`,
      `font-src blob: data:${extra}`,
      `media-src blob: data:${extra}`,
      'object-src blob:', 'frame-src blob:', 'worker-src blob:',
      `connect-src blob: data:${extra}`,
    ].join('; ');
  }

  let frameReader = null; // the reader the document's queries go to (its own table)

  /** The reader of a table the document names (its own when none), opened once and kept with the viewer's. */
  async function documentTable(name) {
    if (name === null || name === undefined) return frameReader;
    if (!frameReader.tables.includes(name)) throw new Error(`The file has no table '${name}'`);
    if (name === frameReader.table) return frameReader;
    let reader = state.readers.get(name);
    if (!reader) {
      reader = await frameReader.openTable(name);
      state.readers.set(name, reader);
    }
    return reader;
  }

  /** The page tabs (spec 6.8): one per page, in order, when the document has more than one. */
  function showPageTabs() {
    const { pages } = state.pages;
    $('jz-pages').hidden = pages.length < 2;
    $('jz-pages').replaceChildren(...(pages.length < 2 ? [] : pages.map((p) => {
      const button = document.createElement('button');
      button.type = 'button';
      button.textContent = p.title;
      button.dataset.page = p.path;
      if (!state.sealed && (p.online ?? state.docReader.package?.online) === 'required') {
        button.classList.add('needs-online');
        button.title = 'Needs to be online';
      }
      if (p.path === state.pagePath) button.setAttribute('aria-current', 'page');
      button.addEventListener('click', () => {
        if (p.path !== state.pagePath) showDocument(state.docReader, p.path).catch(problem);
      });
      return button;
    })));
  }

  async function showDocument(reader, path = state.pagePath) {
    // A certified document is sealed (spec 6.9.8): shown without the network, whatever its package asks for.
    state.sealed = SHOWN_PUBLISHER.has((await state.publisherFirst)?.status);
    const settings = state.sealed ? { ...reader.package, allowedOrigins: [], online: undefined, asked: reader.package?.online } : reader.package || {};
    const { pages } = state.pages;
    const page = pages.find((p) => p.path === path) ?? pages.find((p) => p.path === settings.entry) ?? pages[0];
    state.pagePath = page.path;
    state.docReader = reader;
    showPageTabs();
    // A page that needs the network says so (spec 6.8); offline, one that can't work without it waits for it, and the
    // other pages still show.
    if (!showOnline(settings, reader, page)) return;
    // A locked file (spec 6.8.1) reaches the page once it is unlocked (Files tab): the document is then shown again.
    const list = (await reader.files()).filter((f) => !f.lock || f.lock.unlocked);
    const files = [];
    for (const f of list) {
      // The page's own buttons (its pages entry) over its file's actions; its PDF settings over the package's.
      const own = f.path === page.path && (page.actions || page.pdf)
        ? { ...f.actions, ...page.actions, ...(page.pdf && page.actions?.pdf !== false && f.actions?.pdf !== false ? { pdf: page.pdf } : {}) }
        : f.actions;
      files.push({ path: f.path, blob: await reader.fileBlob(f.path), actions: own });
    }
    frameReader = reader;
    // The page's own table (its table setting) is the one its queries read when they name none.
    const own = page.table && reader.tables.includes(page.table) ? await documentTable(page.table) : reader;
    frameReader = own;
    const rows = [];
    if (own.rowCount <= ROWS_FOR_TEMPLATES) for await (const row of own.find(null)) rows.push(row);
    const tables = [];
    for (const name of reader.tables.length ? reader.tables : [reader.table]) {
      const t = await documentTable(name);
      tables.push({ name, columns: t.columns, rowCount: t.rowCount });
    }
    const frame = $('jz-frame');
    const message = {
      type: 'jazmin:package', entry: page.path, files, policy: policy(settings), allowedOrigins: settings.allowedOrigins || [],
      metadata: reader.metadata, columns: own.columns, access: reader.access, rowCount: own.rowCount, table: own.table, tables,
      rows: own.rowCount <= ROWS_FOR_TEMPLATES ? rows : null,
      // Pages print with the browser's dialog, which also saves them as PDF. Changes are saved as change files.
      // What this key may change (spec 7.9.1): the document's settings narrowed by the key's limit, so a page that draws
      // its buttons from jazmin.edit offers only those.
      capabilities: ['print', 'pdf', 'edit'], renders: false, edit: (reader.package?.edit && reader.edit) || null,
    };
    const csp = policy(settings).replace(/"/g, '&quot;');
    frame.srcdoc = `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${csp}"></head>`
      + `<body><script>(${JazminSandbox.toString()})();<\/script></body></html>`;
    pendingPackage = message;
  }

  let pendingPackage = null;
  let waitingForNetwork = null; // a document that needs the network, shown when the device is back online

  /**
   * The network note of the page shown (its online, else the package's); false when it needs the network and the
   * device is offline. A document of several pages speaks of the page.
   */
  function showOnline(settings, reader, page) {
    const what = state.pages.pages.length > 1 ? 'page' : 'document';
    if (state.sealed) {
      const asked = page?.online ?? settings.asked;
      $('jz-online').hidden = asked !== 'required' && asked !== 'optional';
      $('jz-online').textContent = `This ${what} asked for the internet. It's shown without it, because its publisher is verified: what it shows can't change.`;
      $('jz-offline').hidden = true;
      $('jz-frame').hidden = false;
      waitingForNetwork = null;
      return true;
    }
    const wanted = page?.online ?? settings.online;
    const online = wanted === 'required' || wanted === 'optional' ? wanted : null;
    $('jz-online').hidden = !online;
    $('jz-online').textContent = online === 'required' ? `This ${what} needs to be online.` : `Parts of this ${what} need to be online.`;
    const offline = online === 'required' && navigator.onLine === false;
    $('jz-offline').hidden = !offline;
    $('jz-frame').hidden = offline;
    $('jz-offline-what').textContent = `This ${what} needs to be online.`;
    waitingForNetwork = offline ? reader : null;
    return !offline;
  }
  addEventListener('online', () => {
    if (waitingForNetwork) showDocument(waitingForNetwork).catch(problem);
  });

  /** Messages from the sandbox: it starts, shows pages, and asks for data. */
  addEventListener('message', async (event) => {
    const frame = $('jz-frame');
    if (event.source !== frame.contentWindow || !event.data) return;
    const m = event.data;
    if (m.type === 'jazmin:bootstrap' && pendingPackage) {
      frame.contentWindow.postMessage(pendingPackage, '*');
      pendingPackage = null;
    } else if (m.type === 'jazmin:shown') {
      // The page went to another of the document's pages (jazmin.navigate): show it as that tab, with its own table,
      // buttons and network note. A page that isn't a tab (a page's own sub-page) leaves the tabs as they are.
      if (m.page !== state.pagePath && state.pages.explicit && state.pages.pages.some((p) => p.path === m.page)) {
        showDocument(state.docReader, m.page).catch(problem);
        return;
      }
      state.lastShown = { page: m.page, title: m.title, text: m.text, actions: m.actions };
      if (m.title) document.title = `${m.title} - JAZMIN viewer`;
    } else if (m.type === 'jazmin:ready') {
      state.lastReady = m;
    } else if (m.type === 'jazmin:error') {
      status(`Document: ${m.message}`);
    } else if (m.type === 'jazmin:saveChanges') {
      try {
        const result = await saveChanges(m.changes);
        frame.contentWindow.postMessage({ type: 'jazmin:result', id: m.id, result }, '*');
      } catch (error) {
        frame.contentWindow.postMessage({ type: 'jazmin:failed', id: m.id, message: error.message || String(error) }, '*');
      }
    } else if (m.type === 'jazmin:query' || m.type === 'jazmin:count') {
      try {
        const table = await documentTable(m.type === 'jazmin:count' ? m.table : m.options && m.options.table);
        const reply = m.type === 'jazmin:count' ? { count: await table.count(m.filter) } : { rows: await queryPage(table, m.filter, m.options) };
        frame.contentWindow.postMessage(Object.assign({ type: 'jazmin:result', id: m.id }, reply), '*');
      } catch (error) {
        frame.contentWindow.postMessage({ type: 'jazmin:failed', id: m.id, message: error.message || String(error) }, '*');
      }
    }
  });

  // ---- changes made in the document: checked, shown, then saved as a change file ------------------------------------

  const valueText = (v) => (v === null || v === undefined ? 'empty' : v instanceof Date ? v.toISOString() : typeof v === 'object' ? JSON.stringify(v) : String(v));

  /** What the person is asked: the changes, a line each (the first 50), and where they go. */
  function confirmChanges(changes, edit, shared) {
    const keyOf = (row) => edit.key.map((k) => valueText(row[k])).join(', ');
    const lines = [
      ...(changes.update || []).map((r) => `Change ${keyOf(r)}: ${Object.keys(r).filter((n) => !edit.key.includes(n)).map((n) => `${n} → ${valueText(r[n])}`).join(', ')}`),
      ...(changes.add || []).map((r) => `Add ${keyOf(r)}`),
      ...(changes.delete || []).map((r) => `Delete ${keyOf(r)}`),
    ];
    const count = (list) => (list || []).length;
    $('jz-changes-summary').textContent = [
      count(changes.update) && `${count(changes.update)} changed`, count(changes.add) && `${count(changes.add)} added`, count(changes.delete) && `${count(changes.delete)} deleted`,
    ].filter(Boolean).join(', ') + ` in ${state.name}.`;
    $('jz-changes-list').replaceChildren(...lines.slice(0, 50).map((text) => Object.assign(document.createElement('li'), { textContent: text })),
      ...(lines.length > 50 ? [Object.assign(document.createElement('li'), { textContent: `and ${lines.length - 50} more` })] : []));
    // A key whose grant limits what it sends back (spec 7.9.1) is told what that is.
    const limited = frameReader?.access?.edit ? frameReader.edit : null;
    const limitNote = limited ? `With your key you can change: ${limited.columns.length ? limited.columns.join(', ') : 'nothing'}.${
      !limited.add && !limited.delete ? " You can't add or delete rows." : !limited.add ? " You can't add rows." : !limited.delete ? " You can't delete rows." : ''} ` : '';
    $('jz-changes-where').textContent = limitNote + (shared
      ? "They're saved as a change file for the file's owner: send it to them. Only the owner can open it, and they apply it to the shared file."
      : "A browser can't change the file itself: they're saved as a change file, which the JAZMIN library (applyChanges) writes into it.");
    const dialog = $('jz-changes');
    return new Promise((resolve) => {
      dialog.addEventListener('close', () => resolve(dialog.returnValue === 'save'), { once: true });
      dialog.returnValue = '';
      dialog.showModal();
    });
  }

  /** The document's changes: checked and made into a change file (the reader's writeChanges), shown, then saved. */
  async function saveChanges(changes) {
    const reader = frameReader;
    const shared = Boolean(reader.access);
    await addOn('writer');
    const blob = await JazminBrowser.writeChanges(reader, changes, shared ? {} : state.options); // checks them first
    if (!(await confirmChanges(changes, reader.package.edit, shared))) throw new Error('The changes were not saved');
    const stamp = new Date().toISOString().slice(0, 19).replace(/[-:T]/g, '');
    const name = `${state.name.replace(/\.jzm$/i, '')}-changes-${stamp}.jzm`;
    await save(name, blob);
    const count = (list) => (list || []).length;
    return { saved: 'change-file', file: name, updated: count(changes.update), added: count(changes.add), deleted: count(changes.delete) };
  }

  /** Exact decimal strings ("-12.50", "3", "0.001") by value: -1, 0 or 1. */
  function compareDecimals(a, b) {
    const parse = (text) => {
      const negative = text.startsWith('-');
      const [whole, fraction = ''] = (negative || text.startsWith('+') ? text.slice(1) : text).split('.');
      return { negative, whole: whole.replace(/^0+/, ''), fraction: fraction.replace(/0+$/, '') };
    };
    const x = parse(a);
    const y = parse(b);
    const zero = (v) => v.whole === '' && v.fraction === '';
    const xn = x.negative && !zero(x);
    const yn = y.negative && !zero(y);
    if (xn !== yn) return xn ? -1 : 1;
    let c = x.whole.length - y.whole.length || (x.whole < y.whole ? -1 : x.whole > y.whole ? 1 : 0);
    if (c === 0) {
      const w = Math.max(x.fraction.length, y.fraction.length);
      const xf = x.fraction.padEnd(w, '0');
      const yf = y.fraction.padEnd(w, '0');
      c = xf < yf ? -1 : xf > yf ? 1 : 0;
    }
    return c === 0 ? 0 : xn ? -Math.sign(c) : Math.sign(c);
  }

  /** A page of rows for a template: { select, orderBy ('col' or '-col'), offset, limit }. */
  async function queryPage(reader, filter, options) {
    const { select, orderBy, offset = 0, limit = 100 } = options || {};
    if (!orderBy) return (await reader.query(filter, { select, offset, limit, total: false })).rows;
    const desc = orderBy.startsWith('-');
    const name = desc ? orderBy.slice(1) : orderBy;
    const column = reader.columns.find((c) => c.name === name);
    if (!column) throw new Error(`orderBy: unknown column '${name}'`);
    const all = [];
    for await (const row of reader.find(filter)) all.push(row);
    const key = (v) => (v instanceof Date ? v.getTime() : v);
    // Decimals are exact strings: compared by value, not as text ("100.00" after "99.00"), as the library does.
    const less = column.type === 'decimal' ? (x, y) => compareDecimals(x, y) < 0 : (x, y) => x < y;
    all.sort((a, b) => {
      const x = key(a[name]);
      const y = key(b[name]);
      const c = x === y ? 0 : x === null || x === undefined ? -1 : y === null || y === undefined ? 1 : less(x, y) ? -1 : less(y, x) ? 1 : 0;
      return desc ? -c : c;
    });
    return all.slice(offset, offset + limit).map((row) => (select ? Object.fromEntries(select.map((s) => [s, row[s]])) : row));
  }

  async function switchTable() {
    const name = $('jz-table').value;
    let reader = state.readers.get(name);
    if (!reader) {
      reader = await state.reader.openTable(name);
      state.readers.set(name, reader);
    }
    state.reader = reader;
    state.filter = null;
    state.page = 0;
    $('jz-filter').value = '';
    await loadMasks(reader);
    await showRows();
    status(describe(reader));
  }

  // ---- the browser reader's add-ons: loaded when first needed ---------------------------------------
  // The page loads the reader's core (jazmin-browser-core.js); export shapes and the writer come from add-ons beside it,
  // loaded the first time they are needed. A copy saved as one HTML file has them all inline.
  const ADD_ONS = { shapes: 'shapeSchema', writer: 'writeChanges', publisher: 'verifyPublisher' }; // add-on -> a function it adds
  const addOnLoads = {};

  /** Loads jazmin-browser-<name>.js (once), unless JazminBrowser already has it (the full script, or a saved copy). */
  function addOn(name) {
    if (typeof JazminBrowser[ADD_ONS[name]] === 'function') return Promise.resolve();
    addOnLoads[name] ??= new Promise((resolve, reject) => {
      const core = document.querySelector('[data-jz-inline="reader"]');
      const script = document.createElement('script');
      script.src = new URL(`jazmin-browser-${name}.js`, core.src || document.baseURI).href;
      script.setAttribute('data-jz-inline', `reader-${name}`); // a saved copy inlines it like the core
      script.onload = () => resolve();
      script.onerror = () => {
        delete addOnLoads[name];
        reject(new Error(`Could not load jazmin-browser-${name}.js`));
      };
      core.after(script); // after the core: in a saved copy the inline scripts run in this order
    });
    return addOnLoads[name];
  }

  /** Runs `fn`; if the reader says it needs an add-on that isn't loaded, loads it and runs `fn` again. */
  async function withAddOn(fn) {
    try {
      return await fn();
    } catch (error) {
      const needed = /needs jazmin-browser-(\w+)\.js/.exec(error?.message ?? '');
      if (!needed || !ADD_ONS[needed[1]]) throw error;
      await addOn(needed[1]);
      return fn();
    }
  }

  // ---- saving as one HTML file ---------------------------------------------------------------------

  /** The viewer's own sources: inline when this page is itself an export, fetched otherwise. */
  async function source(el) {
    if (!el.src && !el.href) return el.textContent;
    const response = await fetch(el.src || el.href);
    if (!response.ok) throw new Error(`Could not read ${el.src || el.href}`);
    return response.text();
  }

  function toBase64(bytes) {
    let out = '';
    for (let i = 0; i < bytes.length; i += 0x8000) out += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
    return btoa(out);
  }

  /** One HTML file holding the viewer and this .jzm: it opens by double-click, offline, and still asks for the key. */
  async function exportHtml() {
    await Promise.all(Object.keys(ADD_ONS).map(addOn)); // the copy opens offline: every add-on goes inline
    const doc = document.documentElement.cloneNode(true);
    for (const el of doc.querySelectorAll('[data-jz-inline]')) {
      const kind = el.getAttribute('data-jz-inline');
      const live = document.querySelector(`[data-jz-inline="${kind}"]`);
      const text = await source(live);
      const replacement = document.createElement(kind === 'css' ? 'style' : 'script');
      replacement.setAttribute('data-jz-inline', kind);
      replacement.textContent = kind === 'css' ? text : text.replace(/<\/script/gi, '<\\/script');
      el.replaceWith(replacement);
    }
    for (const el of doc.querySelectorAll('link[rel="manifest"], link[rel="icon"], #jz-embedded')) el.remove();
    const content = doc.querySelector('#jz-content');
    content.hidden = true; // the copy starts at its own unlock form
    doc.querySelector('#jz-start').hidden = false;
    doc.querySelector('#jz-unlock').hidden = true;
    doc.querySelector('#jz-export').hidden = true;
    doc.querySelector('#jz-reopen').hidden = true;
    doc.querySelector('#jz-frame').removeAttribute('srcdoc');
    for (const id of ['jz-name', 'jz-status', 'jz-error', 'jz-data-status', 'jz-files-status']) doc.querySelector(`#${id}`).textContent = '';
    doc.querySelector('#jz-rows thead').replaceChildren();
    doc.querySelector('#jz-rows tbody').replaceChildren();
    doc.querySelector('#jz-files').replaceChildren();
    const embedded = document.createElement('script');
    embedded.id = 'jz-embedded';
    embedded.type = 'application/octet-stream';
    embedded.dataset.name = state.name;
    embedded.textContent = toBase64(new Uint8Array(await state.blob.arrayBuffer()));
    doc.querySelector('body').prepend(embedded);
    return '<!doctype html>\n' + doc.outerHTML;
  }

  // ---- wiring --------------------------------------------------------------------------------------

  $('jz-input').addEventListener('change', (e) => {
    const file = e.target.files[0];
    if (file) choose(file, file.name, null, pickAgain);
    e.target.value = '';
  });
  const drop = $('jz-drop');
  drop.addEventListener('dragover', (e) => {
    e.preventDefault();
    drop.classList.add('over');
  });
  drop.addEventListener('dragleave', () => drop.classList.remove('over'));
  addEventListener('dragover', (e) => e.preventDefault());
  addEventListener('drop', (e) => {
    e.preventDefault();
    drop.classList.remove('over');
    const file = e.dataTransfer.files[0];
    if (file) choose(file, file.name, null, pickAgain);
  });
  const pickAgain = () => $('jz-input').click(); // a picked or dropped File can't be read afresh: the person picks it again
  $('jz-reopen').addEventListener('click', () => state.reopen?.());
  $('jz-unlock').addEventListener('submit', unlock);
  $('jz-filter-form').addEventListener('submit', applyFilter);
  $('jz-busy-stop').addEventListener('click', () => onBusyStop());
  for (const item of document.querySelectorAll('#jz-export-menu [data-format]')) item.addEventListener('click', () => exportRows(item.dataset.format));
  $('jz-shape-open').addEventListener('click', openShape);
  $('jz-shape-saved').addEventListener('change', () => {
    const saved = state.savedShapes?.find((s) => s.name === $('jz-shape-saved').value);
    if (!saved) return;
    $('jz-shape-text').value = JSON.stringify(saved.shape, null, 2);
    $('jz-shape-text').dispatchEvent(new Event('input'));
  });
  let shapeTyping;
  $('jz-shape-text').addEventListener('input', () => {
    $('jz-shape-output').hidden = true; // a preview or schema of the shape as it was
    $('jz-shape-note').textContent = '';
    shapeChecking();
    clearTimeout(shapeTyping);
    shapeTyping = setTimeout(checkShape, 250);
  });
  $('jz-shape-preview').addEventListener('click', previewShape);
  $('jz-shape-schema').addEventListener('click', shapeSchemaShown);
  $('jz-shape-json').addEventListener('click', () => exportShaped('json'));
  $('jz-shape-xml').addEventListener('click', () => exportShaped('xml'));
  $('jz-shape-close').addEventListener('click', () => $('jz-shape').close());
  $('jz-count-stop').addEventListener('click', () => work.count?.abort());
  // A page that can't be read leaves the page shown as it was, and says why.
  const turnPage = (by) => {
    state.page += by;
    showRows().catch((error) => {
      state.page -= by;
      showStatus();
      problem(error);
    });
  };
  $('jz-prev').addEventListener('click', () => turnPage(-1));
  $('jz-next').addEventListener('click', () => turnPage(1));
  $('jz-table').addEventListener('change', () => switchTable().catch(problem));
  for (const tab of document.querySelectorAll('[role="tab"]')) tab.addEventListener('click', () => selectTab(tab.dataset.tab));
  $('jz-export').addEventListener('click', async () => {
    try {
      const html = await exportHtml();
      await save(state.name.replace(/\.jzm$/i, '') + '.html', new Blob([html], { type: 'text/html' }));
    } catch (error) {
      status(`Save as HTML: ${error.message}`);
    }
  });

  // Installed app: Chrome and Edge open .jzm files with it (manifest file_handlers).
  if ('launchQueue' in window) {
    window.launchQueue.setConsumer(async (params) => {
      const [handle] = params.files || [];
      // The handle reads the file as it is now: Open again needs no picker.
      const again = async () => choose(await handle.getFile(), handle.name, null, again);
      if (handle) await again();
    });
  }
  // Offline use once installed (not for a page opened from disk).
  if ('serviceWorker' in navigator && /^https?:$/.test(location.protocol)) {
    navigator.serviceWorker.register('sw.js').catch(() => {});
  }
  // The page that shows the viewer in an iframe can pass it a file it has (picked, dropped or made):
  // postMessage({ type: 'jazmin:open', file, name }). Only that page: not a document's sandbox below the viewer, and
  // nothing when the viewer isn't in a frame. It hears { type: 'jazmin:status', state, name, message } and no more:
  // the key is typed here and the data stays here. With reportReveals: true it also hears of each masked value or
  // column revealed (spec 7.6.8): { type: 'jazmin:revealed', name, table, column, lock, scope }, never the value. A File stays on disk: the viewer reads the slices it needs.
  // It can also show the rows matching a filter: { type: 'jazmin:filter', filter } (an object or JSON text), as typing
  // it in the Filter box and applying it does.
  addEventListener('message', (event) => {
    const m = event.data;
    if (window.parent === window || event.source !== window.parent || !m) return;
    if (m.type === 'jazmin:filter' && state.reader) {
      $('jz-filter').value = m.filter == null ? '' : typeof m.filter === 'string' ? m.filter : JSON.stringify(m.filter);
      selectTab('data');
      $('jz-filter-form').requestSubmit();
      return;
    }
    if (m.type !== 'jazmin:open' || !(m.file instanceof Blob)) return;
    // A page opened from disk has the origin "null" (Chrome: "file://"), which postMessage can't address.
    const answerTo = /^(null|file:)/.test(event.origin) ? '*' : event.origin;
    state.reportReveals = m.reportReveals === true; // { type: 'jazmin:revealed', name, table, column, lock, scope } on each reveal
    choose(m.file, typeof m.name === 'string' && m.name ? m.name : m.file.name, answerTo);
  });

  // A saved HTML copy carries its .jzm.
  const embedded = document.getElementById('jz-embedded');
  if (embedded) choose(new Blob([JazminBrowser.base64ToBytes(embedded.textContent)]), embedded.dataset.name);

  /** For tests and integrations: open a file, read what is shown, save as HTML. */
  window.JazminViewer = { choose, open, exportHtml, state, selectTab };
})();
