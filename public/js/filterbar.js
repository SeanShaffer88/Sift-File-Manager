// The filter bar: names in this folder, in its subfolders, or anywhere under
// the root, by plain text or by a regular expression.
//
// "This folder" is filtered in the page from the listing it already has. Plain
// text is filtered on the spot. A regular expression is run in a worker
// (filter-worker.js), which is thrown away and replaced when a pattern takes
// longer than SLOW_MS, because a regular expression that is running cannot be
// stopped any other way and the page must never stop answering.
//
// "Subfolders" and "Whole root" ask the server (/api/find), which walks in a
// worker of its own with a deadline. "Whole root" is Sift's root, never the
// whole machine: Sift answers for its root only.
import { icons } from './icons.js';
import { escapeHtml } from './shell.js';
import { PRESETS, toSpec, validateSpec, insertAt, specKey } from './namefilter.js';

const SLOW_MS = 600;
const SCOPES = [
  { id: 'folder', label: 'This folder', title: 'Names in the folder on screen' },
  { id: 'subfolders', label: 'Subfolders', title: 'Names in this folder and every folder below it' },
  { id: 'root', label: 'Whole root', title: 'Names anywhere under the folder Sift manages' },
];

export class FilterBar {
  constructor(app, shell) {
    this.app = app;
    this.shell = shell;
    this.el = null;
    this.open = false;
    this.scope = 'folder';
    this.seq = 0;
    this.worker = null;
    this.workerGen = -1;
    this.gens = new WeakMap();
    this.nextGen = 1;
    this.pending = null; // { id, key, listing, timer }
    this.findSeq = 0;
    this.status = { text: '', kind: '' };
  }

  // ------------------------------------------------------------- the bar
  mount(host) {
    this.el = document.createElement('div');
    this.el.className = 'filterbar hidden';
    this.el.setAttribute('role', 'search');
    this.el.innerHTML = `
      <span class="fb-icon">${icons.filter}</span>
      <input class="fb-input" spellcheck="false" aria-label="Filter names" placeholder="Filter names…" />
      <button class="fb-tog" data-fb="regex" title="Regular expression (Alt+R)" aria-pressed="false">.*</button>
      <button class="fb-tog" data-fb="case" title="Match case (Alt+C)" aria-pressed="false">Aa</button>
      <button class="fb-tog fb-insert" data-fb="insert" title="Insert a common pattern">${icons.plus}<span>Pattern</span></button>
      <div class="seg fb-scope" role="group" aria-label="Where to look">
        ${SCOPES.map((s) => `<button class="pill toggle" data-scope-set="${s.id}" title="${escapeHtml(s.title)}">${escapeHtml(s.label)}</button>`).join('')}
      </div>
      <span class="fb-status" aria-live="polite"></span>
      <button class="iconbtn fb-close" title="Close the filter (Esc)">${icons.x}</button>`;
    host.appendChild(this.el);
    this.input = this.el.querySelector('.fb-input');
    let t;
    this.input.addEventListener('input', () => {
      clearTimeout(t);
      // Plain text in this folder is cheap; anything else waits for a pause.
      const spec = this.readSpec();
      const wait = this.scope === 'folder' && !spec.regex ? 0 : this.scope === 'folder' ? 80 : 260;
      t = setTimeout(() => this.apply(), wait);
      this.validate();
    });
    this.input.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        if (this.input.value) {
          this.input.value = '';
          this.apply();
        } else this.close();
      } else if (e.key === 'Enter' || e.key === 'ArrowDown') {
        e.preventDefault();
        this.shell.focusList?.();
      } else if (e.altKey && e.key.toLowerCase() === 'r') {
        e.preventDefault();
        this.toggle('regex');
      } else if (e.altKey && e.key.toLowerCase() === 'c') {
        e.preventDefault();
        this.toggle('case');
      }
    });
    this.el.querySelector('[data-fb="regex"]').addEventListener('click', () => this.toggle('regex'));
    this.el.querySelector('[data-fb="case"]').addEventListener('click', () => this.toggle('case'));
    this.el.querySelector('[data-fb="insert"]').addEventListener('click', (e) => {
      e.stopPropagation(); // the document's click closes menus
      this.showPresets(e.currentTarget);
    });
    this.el.querySelectorAll('[data-scope-set]').forEach((b) => b.addEventListener('click', () => this.setScope(b.dataset.scopeSet)));
    this.el.querySelector('.fb-close').addEventListener('click', () => this.close());
  }

  /** What the bar says now, as a spec. */
  readSpec() {
    return {
      text: this.input?.value || '',
      regex: this.el?.querySelector('[data-fb="regex"]').classList.contains('on') || false,
      caseSensitive: this.el?.querySelector('[data-fb="case"]').classList.contains('on') || false,
    };
  }

  /** Show the bar with the tab's filter in it, and focus it. */
  show() {
    const tab = this.shell.activeTab();
    const spec = toSpec(tab?.filter);
    this.open = true;
    this.el.classList.remove('hidden');
    this.input.value = spec.text;
    this.setToggle('regex', spec.regex);
    this.setToggle('case', spec.caseSensitive);
    this.scope = tab?.filterScope || 'folder';
    this.paintScope();
    this.validate();
    this.input.focus();
    this.input.select();
  }

  /** Hide the bar and stop filtering. */
  close() {
    this.open = false;
    this.el.classList.add('hidden');
    this.input.value = '';
    this.cancelPending();
    this.cancelFind();
    const tab = this.shell.activeTab();
    const hadFind = !!this.shell.findView;
    this.shell.findView = null;
    if (tab) {
      tab.filterScope = 'folder';
      this.scope = 'folder';
      this.shell.setFilter({ text: '', regex: false, caseSensitive: false });
    } else if (hadFind) this.shell.renderMain();
    this.shell.focusList?.();
  }

  /** The bar follows the tab that is on screen. */
  syncToTab({ refreshed = false } = {}) {
    if (!this.el) return;
    const tab = this.shell.activeTab();
    const spec = toSpec(tab?.filter);
    // A scope below the folder with no find on screen (it was left, or the tab
    // was switched away from) is over.
    if (tab && !this.shell.findView && (tab.filterScope || 'folder') !== 'folder') tab.filterScope = 'folder';
    if (!spec.text && (tab?.filterScope || 'folder') === 'folder') {
      // Nothing to filter here. What the bar said belonged to another folder.
      this.cancelFind();
      this.input.value = '';
      this.scope = 'folder';
      this.paintScope();
      this.setStatus('', '');
      this.validate();
      if (this.open && document.activeElement !== this.input) {
        this.open = false;
        this.el.classList.add('hidden');
      }
      return;
    }
    // The same folder read again with a find on screen: its results may have
    // changed (a file renamed or deleted from them), so it is asked again.
    if (refreshed && this.shell.findView && this.shell.findView.tabId === tab?.id) {
      this.find(this.shell.findView.spec, { quiet: true });
      return;
    }
    this.open = true;
    this.el.classList.remove('hidden');
    this.input.value = spec.text;
    this.setToggle('regex', spec.regex);
    this.setToggle('case', spec.caseSensitive);
    this.scope = tab?.filterScope || 'folder';
    this.paintScope();
  }

  toggle(which) {
    const b = this.el.querySelector(`[data-fb="${which}"]`);
    this.setToggle(which, !b.classList.contains('on'));
    this.validate();
    this.apply();
    this.input.focus();
  }

  setToggle(which, on) {
    const b = this.el.querySelector(`[data-fb="${which}"]`);
    b.classList.toggle('on', !!on);
    b.setAttribute('aria-pressed', on ? 'true' : 'false');
  }

  setScope(scope) {
    if (!SCOPES.some((s) => s.id === scope)) return;
    this.scope = scope;
    const tab = this.shell.activeTab();
    if (tab) tab.filterScope = scope;
    this.paintScope();
    this.apply();
    this.input.focus();
  }

  paintScope() {
    this.el.querySelectorAll('[data-scope-set]').forEach((b) => b.classList.toggle('on', b.dataset.scopeSet === this.scope));
    const where = { folder: 'this folder', subfolders: 'this folder and below', root: 'the whole root' }[this.scope];
    this.input.placeholder = `Filter names in ${where}…`;
  }

  /** Live check of what is typed: a pattern that does not compile is said at once. */
  validate() {
    const v = validateSpec(this.readSpec());
    this.input.classList.toggle('invalid', !v.ok);
    this.input.setAttribute('aria-invalid', v.ok ? 'false' : 'true');
    if (!v.ok) this.setStatus(v.error, 'err');
    else if (this.status.kind === 'err') this.setStatus('', '');
    return v.ok;
  }

  setStatus(text, kind = '') {
    this.status = { text, kind };
    const s = this.el.querySelector('.fb-status');
    s.textContent = text;
    s.className = `fb-status${kind ? ` ${kind}` : ''}`;
  }

  showPresets(anchor) {
    const r = anchor.getBoundingClientRect();
    this.app.openMenu(r.left, r.bottom + 4, PRESETS.map((p) => ({
      label: p.label,
      hint: p.insert,
      icon: 'code',
      run: () => {
        const { value, caret } = insertAt(this.input.value, this.input.selectionStart, this.input.selectionEnd, p.insert, p.cursorBack || 0);
        this.input.value = value;
        if (p.regex) this.setToggle('regex', true);
        this.input.focus();
        this.input.setSelectionRange(caret, caret);
        this.validate();
        this.apply();
      },
    })));
  }

  // ------------------------------------------------------------ applying
  /** Filter with what the bar says, where the bar says. */
  apply() {
    const tab = this.shell.activeTab();
    if (!tab) return;
    const spec = this.readSpec();
    if (!this.validate()) return; // keep what is on screen until it compiles
    tab.filterScope = this.scope;
    if (this.scope === 'folder') {
      this.cancelFind();
      if (this.shell.findView) this.shell.findView = null;
      this.shell.setFilter(spec);
      return;
    }
    // A find below a folder leaves the folder's own list unfiltered.
    if (toSpec(tab.filter).text) {
      tab.filter = { text: '', regex: false, caseSensitive: false };
      this.shell.applySort({ silent: true });
    }
    this.find(spec);
  }

  /** The listing's number, so the worker is sent a folder's names once. */
  genOf(listing) {
    let g = this.gens.get(listing);
    if (!g) {
      g = this.nextGen++;
      this.gens.set(listing, g);
    }
    return g;
  }

  /**
   * Called by the shell when a tab's regex filter has no result for its
   * listing yet (a new folder, a refreshed one, a new pattern).
   */
  requestRegex(tab) {
    const listing = tab.listing;
    const spec = toSpec(tab.filter);
    const key = specKey(spec);
    if (this.pending && this.pending.key === key && this.pending.listing === listing) return;
    this.cancelPending();
    if (!this.worker) {
      this.worker = new Worker(new URL('./filter-worker.js', import.meta.url), { type: 'module', name: 'sift-filter' });
      this.workerGen = -1;
      this.worker.onmessage = (e) => this.onWorker(e.data);
    }
    const gen = this.genOf(listing);
    if (this.workerGen !== gen) {
      this.worker.postMessage({ names: listing.names, gen });
      this.workerGen = gen;
    }
    const id = ++this.seq;
    const order = Uint32Array.from(tab.order || []);
    const t0 = performance.now();
    const timer = setTimeout(() => this.onSlow(id), SLOW_MS);
    this.pending = { id, key, listing, timer, tab, t0 };
    this.setStatus('Matching…', 'busy');
    this.worker.postMessage({ id, gen, order, spec }, [order.buffer]);
  }

  onWorker(m) {
    const p = this.pending;
    if (!p || m.id !== p.id) return;
    clearTimeout(p.timer);
    this.pending = null;
    if (m.error) {
      if (m.error !== 'stale') this.setStatus(m.error, 'err');
      return;
    }
    p.tab.regexMatch = { listing: p.listing, key: p.key, matches: m.matches };
    if (this.shell.activeTab() === p.tab) {
      this.shell.applySort({ silent: true });
      this.shell.renderMain();
    }
  }

  /** The pattern took too long: the worker goes, and a new one is made next time. */
  onSlow(id) {
    if (!this.pending || this.pending.id !== id) return;
    const { tab, listing, key } = this.pending;
    this.pending = null;
    this.worker?.terminate();
    this.worker = null;
    // Nothing matches a pattern that was stopped, rather than everything.
    tab.regexMatch = { listing, key, matches: new Uint32Array(0), stopped: true };
    this.setStatus(`This pattern took longer than ${SLOW_MS / 1000} s on these names and was stopped. Try a simpler one.`, 'err');
    if (this.shell.activeTab() === tab) {
      this.shell.applySort({ silent: true });
      this.shell.renderMain();
    }
  }

  cancelPending() {
    if (!this.pending) return;
    clearTimeout(this.pending.timer);
    // The worker may be in the middle of a long test: replace it.
    this.worker?.terminate();
    this.worker = null;
    this.pending = null;
  }

  /** After the shell filtered a folder: say how many are shown. */
  afterFilter(tab) {
    if (!this.open || this.scope !== 'folder' || this.pending) return;
    const spec = toSpec(tab.filter);
    if (!spec.text) return this.setStatus('', '');
    if (tab.regexMatch?.stopped && tab.regexMatch.listing === tab.listing) return;
    const n = tab.filtered?.length ?? 0;
    const of = tab.order?.length ?? 0;
    this.setStatus(`${n.toLocaleString()} of ${of.toLocaleString()}`, n ? '' : 'none');
  }

  // ------------------------------------------------------------- finding
  /** Stop the find that is running, here and on the server. */
  cancelFind() {
    this.findSeq++;
    this.findAbort?.abort();
    this.findAbort = null;
  }

  async find(spec, { quiet = false } = {}) {
    const tab = this.shell.activeTab();
    const tabId = tab?.id;
    // Only one find at a time: the one before this is stopped, on the server
    // too (it ends the worker when the request goes away).
    this.cancelFind();
    if (!spec.text) {
      this.shell.findView = null;
      this.setStatus('', '');
      this.shell.renderMain();
      return;
    }
    const id = this.findSeq;
    const abort = new AbortController();
    this.findAbort = abort;
    const scope = this.shell.findView?.scope && quiet ? this.shell.findView.scope : this.scope;
    this.shell.findView = { spec, scope, tabId, loading: true, result: this.shell.findView?.result || null };
    if (!quiet) {
      this.setStatus('Looking…', 'busy');
      this.shell.renderMain();
    }
    let result;
    try {
      result = await this.app.api('/api/find', { method: 'POST', body: { scope, folder: tab?.rel || '/', spec }, signal: abort.signal });
    } catch (e) {
      if (id !== this.findSeq) return;
      this.findAbort = null;
      this.shell.findView = { spec, scope, tabId, error: e.message };
      this.setStatus(e.message, 'err');
      this.shell.renderMain();
      return;
    }
    if (id !== this.findSeq || !this.shell.findView) return;
    this.findAbort = null;
    this.shell.findView = { spec, scope, tabId, result };
    const n = result.hits.length;
    const more = result.truncated ? '+' : '';
    const note = result.stuck ? ' · pattern too slow, stopped' : result.timed_out ? ' · stopped at the time limit' : '';
    this.setStatus(`${n.toLocaleString()}${more} found · ${result.took_ms} ms${note}`, result.stuck ? 'err' : n ? '' : 'none');
    this.shell.renderMain();
  }

  /** The panel while a find below a folder is shown. */
  renderFind(host) {
    const fv = this.shell.findView;
    const r = fv.result;
    const where = fv.scope === 'root' ? 'the whole root' : `${escapeHtml(r?.folder || this.shell.activeTab()?.rel || '/')} and below`;
    let body;
    if (fv.error) body = `<div class="empty"><div class="big">The find did not run</div><div class="sub">${escapeHtml(fv.error)}</div></div>`;
    else if (!r) body = `<div class="empty"><div class="big">Looking…</div></div>`;
    else if (!r.hits.length) {
      body = `<div class="empty"><div class="big">No names match</div><div class="sub">${r.stuck ? 'The pattern took too long and was stopped. Try a simpler one.' : `Looked at ${r.scanned.toLocaleString()} names in ${where}.`}</div></div>`;
    } else {
      body = r.hits
        .map((h, i) => `<div class="hit fhit" data-i="${i}" tabindex="-1">
            <div class="htop"><span style="color:var(--text-3)">${h.is_dir ? icons.folder : icons.file}</span><span class="hname">${escapeHtml(h.name)}</span></div>
            <div class="hdir">${escapeHtml(h.parent)}</div>
          </div>`)
        .join('');
      if (r.truncated) body += `<div class="hint" style="padding:10px 12px">Showing the first ${r.hits.length.toLocaleString()}. Narrow the filter to see the rest.</div>`;
    }
    host.innerHTML = `
      <div class="searchview findview">
        <div class="findhead">Names matching <code>${escapeHtml(fv.spec.text)}</code>${fv.spec.regex ? ' (regular expression)' : ''} in ${where}${fv.loading ? ' · looking…' : ''}</div>
        <div class="hits">${body}</div>
      </div>`;
    host.querySelectorAll('.fhit').forEach((el) => {
      const h = r.hits[Number(el.dataset.i)];
      el.addEventListener('click', () => this.openHit(h));
      el.addEventListener('contextmenu', (e) => {
        e.preventDefault();
        this.app.openMenu(e.clientX, e.clientY, [
          { label: h.is_dir ? 'Open' : 'Show in its folder', icon: 'folderOpen', run: () => this.openHit(h) },
          { label: 'Open in new tab', icon: 'plus', run: () => this.shell.newTab(h.is_dir ? h.rel : h.parent) },
          { label: 'Copy path', icon: 'copy', run: () => this.app.copyText(h.rel) },
        ]);
      });
    });
  }

  /** Go to a hit: into a folder, or to a file's folder with the file selected. */
  async openHit(h) {
    this.cancelFind();
    this.shell.findView = null;
    this.scope = 'folder';
    const tab = this.shell.activeTab();
    if (tab) tab.filterScope = 'folder';
    this.input.value = '';
    this.setStatus('', '');
    this.paintScope();
    if (tab) tab.filter = { text: '', regex: false, caseSensitive: false };
    if (h.is_dir) {
      await this.shell.navigate(h.rel);
      return;
    }
    await this.shell.navigate(h.parent);
    this.shell.revealName?.(h.name);
    if (this.app.settings.preview !== false) this.app.showPreview(h.rel, null);
  }
}
