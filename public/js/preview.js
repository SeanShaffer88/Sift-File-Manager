// The preview pane, and Compare.
//
// Text is shown at once, plain, and coloured a moment later (highlight.js),
// a part at a time: the first SHOW_CHARS characters, then more on asking.
// Find marks every match in what is shown and steps through them. A regular
// expression is run in a worker that is replaced if it takes too long.
//
// Any file can be looked at as bytes (Hex), a window at a time from
// /api/bytes; a file with no text is shown that way to begin with.
//
// Compare puts two files side by side, line by line (diff.js), with long runs
// of lines they share folded away.
//
// Nothing here is fetched from anywhere but Sift's own server.
import { icons } from './icons.js';
import { escapeHtml, tagChip } from './shell.js';
import { fmtSize, fmtDate } from './vlist.js';
import { tokenize, renderTokens, languageFor, findInText, escapeText } from './highlight.js';
import { splitLines, diffLines, sideBySide, diffStats, changedSpan, changeStarts, hexRows, hexOffset, parseOffset } from './diff.js';

const SHOW_CHARS = 60_000;
const MORE_CHARS = 120_000;
const HEX_PAGE = 4096;
const FIND_SLOW_MS = 800;
const FOLD_CONTEXT = 3;
const FOLD_MIN = 10;

const IMAGE_RX = /\.(png|jpe?g|gif|webp|bmp|svg|avif|ico)$/i;

export class Previewer {
  constructor(app) {
    this.app = app;
    this.seq = 0;
    this.state = null;
    this.findWorker = null;
    this.findSeq = 0;
    this.compareFirst = null; // a file chosen to be compared with the next
  }

  get host() {
    return document.querySelector('.preview');
  }

  // ------------------------------------------------------------- showing
  /** Show a file in the pane. Later calls win: a slow answer for an earlier file is dropped. */
  async show(path, row, { focus = false, mode = null } = {}) {
    const host = this.host;
    if (!host) return;
    const id = ++this.seq;
    this.app.shell.setPreviewVisible(true);
    host.innerHTML = `<div class="pv-head"><div class="pv-title skeleton" style="height:16px;width:60%"></div></div><div class="pv-body skeleton" style="height:120px"></div>`;
    let d;
    try {
      d = await this.app.api(`/api/file?path=${encodeURIComponent(path)}`);
    } catch (e) {
      if (id !== this.seq) return;
      host.innerHTML = `<div class="pv-head"><div class="pv-title">${escapeHtml(baseName(path))}</div></div><div class="pv-body">Cannot preview: ${escapeHtml(e.message)}</div>`;
      return;
    }
    if (id !== this.seq) return;
    const isImage = IMAGE_RX.test(path);
    const hasText = !d.binary && !d.too_large && typeof d.text === 'string';
    const st = {
      id,
      path,
      name: d.name || baseName(path),
      d,
      isImage,
      hasText,
      lang: languageFor(d.name || path),
      mode: mode || (isImage ? 'image' : hasText ? 'text' : 'hex'),
      shown: SHOW_CHARS,
      tokens: null,
      find: { query: '', regex: false, caseSensitive: false, ranges: [], current: -1, error: '' },
      hexOffset: 0,
    };
    this.state = st;
    this.paint();
    if (focus) host.scrollIntoView({ block: 'nearest' });
  }

  /** The pane for the state as it is now. */
  paint() {
    const st = this.state;
    const host = this.host;
    if (!st || !host) return;
    const d = st.d;
    const s = this.app.settings;
    const modes = [
      ...(st.isImage ? [['image', 'Image']] : []),
      ...(st.hasText ? [['text', 'Text']] : []),
      ['hex', 'Hex'],
    ];
    const size = d.size ?? null;
    host.innerHTML = `
      <div class="pv-head">
        <div class="pv-title">${escapeHtml(st.name)}</div>
        <div class="pv-sub">
          ${size != null ? `<span>${fmtSize(size)}</span>` : ''}
          ${d.mtime ? `<span>${fmtDate(d.mtime)}</span>` : ''}
          ${st.hasText ? `<span>${escapeHtml(st.lang === 'text' ? 'plain text' : st.lang)}</span>` : ''}
        </div>
        <div class="pv-tags">${(d.tags || []).map((t) => tagChip({ ...t, path: t.path })).join('') || `<span class="hint">No tags</span>`}</div>
      </div>
      <div class="pv-tools" role="toolbar" aria-label="Preview">
        <div class="seg" role="group" aria-label="Show as">${modes
          .map(([m, label]) => `<button class="pill toggle${st.mode === m ? ' on' : ''}" data-pv-mode="${m}">${label}</button>`)
          .join('')}</div>
        ${st.mode === 'text'
          ? `<button class="fb-tog${s.preview_highlight !== false ? ' on' : ''}" data-pv="hl" title="Colour the code" aria-pressed="${s.preview_highlight !== false}">${icons.palette}</button>
             <button class="fb-tog${s.preview_wrap !== false ? ' on' : ''}" data-pv="wrap" title="Wrap long lines" aria-pressed="${s.preview_wrap !== false}">↵</button>`
          : ''}
        <span class="spacer"></span>
        <button class="fb-tog" data-pv="compare" title="Compare this file with another">${icons.columns}<span>Compare</span></button>
      </div>
      ${st.mode === 'text' ? this.findBarHtml() : ''}
      <div class="pv-main"></div>`;
    host.querySelectorAll('[data-pv-mode]').forEach((b) => b.addEventListener('click', () => this.setMode(b.dataset.pvMode)));
    host.querySelector('[data-pv="hl"]')?.addEventListener('click', () => {
      this.app.saveSetting('preview_highlight', s.preview_highlight === false);
      this.paint();
    });
    host.querySelector('[data-pv="wrap"]')?.addEventListener('click', () => {
      this.app.saveSetting('preview_wrap', s.preview_wrap === false);
      this.paint();
    });
    host.querySelector('[data-pv="compare"]').addEventListener('click', (e) => {
      e.stopPropagation(); // the document's click closes menus
      const r = e.currentTarget.getBoundingClientRect();
      this.app.openMenu(r.left, r.bottom + 4, this.compareMenuItems(st.path));
    });
    if (st.mode === 'text') this.bindFind();
    const main = host.querySelector('.pv-main');
    if (st.mode === 'image') main.innerHTML = `<div class="pv-body" style="padding:0"><img src="/api/raw?path=${encodeURIComponent(st.path)}" alt="" style="max-width:100%;display:block" /></div>`;
    else if (st.mode === 'hex') this.paintHex(main);
    else this.paintText(main);
  }

  setMode(mode) {
    if (!this.state) return;
    this.state.mode = mode;
    this.paint();
  }

  // ---------------------------------------------------------------- text
  paintText(main) {
    const st = this.state;
    const text = st.d.text || '';
    const wrap = this.app.settings.preview_wrap !== false;
    const colour = this.app.settings.preview_highlight !== false && st.lang !== 'text';
    if (!text) {
      main.innerHTML = `<div class="pv-body"><em>empty file</em></div>`;
      return;
    }
    const shown = Math.min(text.length, st.shown);
    const visible = text.slice(0, shown);
    const marks = st.find.ranges.filter((r) => r[1] <= shown);
    const more = shown < text.length || st.d.truncated;
    const foot = more
      ? `<div class="pv-more">${
          shown < text.length
            ? `<button class="btn ghost" data-pv-more>Show more</button><span class="hint">${shown.toLocaleString()} of ${text.length.toLocaleString()} characters shown</span>`
            : `<span class="hint">The preview stops at ${text.length.toLocaleString()} characters.</span>`
        }</div>`
      : '';
    // Plain at once; coloured when the scanner has been through it, which for
    // a large file is a moment later. The page answers in between.
    const plainTokens = [{ t: visible, c: '' }];
    const body = (tokens) => `<pre class="pv-body pv-code${wrap ? '' : ' nowrap'}">${renderTokens(tokens, marks, st.find.current)}</pre>${foot}`;
    const tokensFor = () => (colour ? sliceTokens(st.tokens, shown) : plainTokens);
    if (!colour || st.tokens) {
      main.innerHTML = body(tokensFor());
    } else {
      main.innerHTML = body(plainTokens);
      const id = st.id;
      setTimeout(() => {
        if (this.state !== st || st.id !== id) return;
        st.tokens = st.tokens || tokenize(text, st.lang);
        if (this.state === st && st.mode === 'text') {
          const scroll = main.querySelector('.pv-code')?.scrollTop || 0;
          main.innerHTML = body(tokensFor());
          const pre = main.querySelector('.pv-code');
          if (pre) pre.scrollTop = scroll;
          this.bindMore(main);
          this.scrollToCurrent();
        }
      }, 0);
    }
    this.bindMore(main);
  }

  bindMore(main) {
    main.querySelector('[data-pv-more]')?.addEventListener('click', () => {
      this.state.shown += MORE_CHARS;
      this.paintText(main);
    });
  }

  findBarHtml() {
    const f = this.state.find;
    const count = f.error ? f.error : f.query ? (f.ranges.length ? `${f.current + 1} of ${f.ranges.length.toLocaleString()}${f.more ? '+' : ''}` : 'no matches') : '';
    return `
      <div class="pv-find" role="search">
        <input class="pv-find-input${f.error ? ' invalid' : ''}" placeholder="Find in this file" spellcheck="false" aria-label="Find in this file" value="${escapeHtml(f.query)}" />
        <button class="fb-tog${f.regex ? ' on' : ''}" data-pvf="regex" title="Regular expression" aria-pressed="${f.regex}">.*</button>
        <button class="fb-tog${f.caseSensitive ? ' on' : ''}" data-pvf="case" title="Match case" aria-pressed="${f.caseSensitive}">Aa</button>
        <button class="iconbtn" data-pvf="prev" title="Previous (Shift+Enter)">${icons.chevronUp}</button>
        <button class="iconbtn" data-pvf="next" title="Next (Enter)">${icons.chevronDown}</button>
        <span class="pv-find-count${f.error ? ' err' : ''}" aria-live="polite">${escapeHtml(count)}</span>
      </div>`;
  }

  bindFind() {
    const host = this.host;
    const input = host.querySelector('.pv-find-input');
    let t;
    input.addEventListener('input', () => {
      clearTimeout(t);
      t = setTimeout(() => this.runFind(input.value), 120);
    });
    input.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') {
        e.preventDefault();
        this.step(e.shiftKey ? -1 : 1);
      } else if (e.key === 'Escape') {
        e.stopPropagation();
        if (input.value) {
          input.value = '';
          this.runFind('');
        } else input.blur();
      }
    });
    host.querySelector('[data-pvf="regex"]').addEventListener('click', () => {
      this.state.find.regex = !this.state.find.regex;
      this.runFind(input.value, { refocus: true });
    });
    host.querySelector('[data-pvf="case"]').addEventListener('click', () => {
      this.state.find.caseSensitive = !this.state.find.caseSensitive;
      this.runFind(input.value, { refocus: true });
    });
    host.querySelector('[data-pvf="prev"]').addEventListener('click', () => this.step(-1));
    host.querySelector('[data-pvf="next"]').addEventListener('click', () => this.step(1));
  }

  /** Find `query` in the whole text. Plain text here; a regular expression in a worker. */
  async runFind(query, { refocus = false } = {}) {
    const st = this.state;
    if (!st || st.mode !== 'text') return;
    const f = st.find;
    f.query = query;
    f.error = '';
    let r;
    if (!query) r = { ranges: [] };
    else if (!f.regex) r = findInText(st.d.text || '', query, { caseSensitive: f.caseSensitive });
    else r = await this.findInWorker(st.d.text || '', query, f.caseSensitive);
    if (this.state !== st || f.query !== query) return;
    f.ranges = r.ranges || [];
    f.more = !!r.more;
    f.error = r.error || '';
    f.current = f.ranges.length ? 0 : -1;
    // A match beyond what is shown makes more of the file shown.
    if (f.current >= 0) st.shown = Math.max(st.shown, f.ranges[0][1]);
    this.repaintTextKeepingFind(refocus);
  }

  findInWorker(text, query, caseSensitive) {
    return new Promise((resolve) => {
      const id = ++this.findSeq;
      if (!this.findWorker) this.findWorker = new Worker(new URL('./textfind-worker.js', import.meta.url), { type: 'module', name: 'sift-textfind' });
      const w = this.findWorker;
      const timer = setTimeout(() => {
        if (id !== this.findSeq) return;
        w.terminate();
        if (this.findWorker === w) this.findWorker = null;
        resolve({ ranges: [], error: `This pattern took longer than ${FIND_SLOW_MS / 1000} s and was stopped` });
      }, FIND_SLOW_MS);
      w.onmessage = (e) => {
        if (e.data.id !== id) return;
        clearTimeout(timer);
        resolve(e.data);
      };
      w.postMessage({ id, text, query, regex: true, caseSensitive });
    });
  }

  step(dir) {
    const st = this.state;
    const f = st?.find;
    if (!f?.ranges.length) return;
    f.current = (f.current + dir + f.ranges.length) % f.ranges.length;
    st.shown = Math.max(st.shown, f.ranges[f.current][1]);
    this.repaintTextKeepingFind(false);
  }

  /** Repaint the text and the find bar's count, and keep typing in the box. */
  repaintTextKeepingFind(refocus) {
    const host = this.host;
    const input = host.querySelector('.pv-find-input');
    const caret = input ? [input.selectionStart, input.selectionEnd] : null;
    const hadFocus = document.activeElement === input || refocus;
    const bar = host.querySelector('.pv-find');
    if (bar) {
      const tmp = document.createElement('div');
      tmp.innerHTML = this.findBarHtml();
      bar.replaceWith(tmp.firstElementChild);
      this.bindFind();
    }
    this.paintText(host.querySelector('.pv-main'));
    this.scrollToCurrent();
    if (hadFocus) {
      const i = host.querySelector('.pv-find-input');
      i.focus();
      if (caret) i.setSelectionRange(caret[0], caret[1]);
    }
  }

  scrollToCurrent() {
    const cur = this.host?.querySelector('mark.cur');
    cur?.scrollIntoView({ block: 'center', inline: 'nearest' });
  }

  /** Ctrl+F while the preview has a text file and the keyboard: find in it. */
  focusFind() {
    const i = this.host?.querySelector('.pv-find-input');
    if (!i) return false;
    i.focus();
    i.select();
    return true;
  }

  // ----------------------------------------------------------------- hex
  async paintHex(main) {
    const st = this.state;
    const id = st.id;
    main.innerHTML = `<div class="pv-hex"><div class="hint" style="padding:12px">Reading…</div></div>`;
    let r;
    try {
      r = await this.app.api(`/api/bytes?path=${encodeURIComponent(st.path)}&offset=${st.hexOffset}&length=${HEX_PAGE}`);
    } catch (e) {
      if (this.state === st && st.id === id) main.innerHTML = `<div class="pv-body">Cannot read it: ${escapeHtml(e.message)}</div>`;
      return;
    }
    if (this.state !== st || st.id !== id || st.mode !== 'hex') return;
    const bytes = Uint8Array.from(atob(r.data), (c) => c.charCodeAt(0));
    const rows = hexRows(bytes, r.offset);
    const last = Math.max(0, Math.floor((r.size - 1) / HEX_PAGE) * HEX_PAGE);
    const body = rows.length
      ? rows
          .map((row) => {
            const hex = row.hex.map((h, i) => (i === 8 ? ` ${h}` : h)).join(' ');
            return `<div class="hx-row"><span class="hx-off">${hexOffset(row.offset)}</span><span class="hx-bytes">${hex}</span><span class="hx-ascii">${escapeText(row.ascii)}</span></div>`;
          })
          .join('')
      : `<div class="hint" style="padding:12px">${r.size ? 'Past the end of the file.' : 'The file is empty.'}</div>`;
    main.innerHTML = `
      <div class="pv-hexnav">
        <button class="iconbtn" data-hx="first" title="Start" ${r.offset === 0 ? 'disabled' : ''}>«</button>
        <button class="iconbtn" data-hx="prev" title="Previous ${HEX_PAGE / 1024} KiB" ${r.offset === 0 ? 'disabled' : ''}>‹</button>
        <span class="hint">${hexOffset(r.offset)}–${hexOffset(Math.max(r.offset, r.offset + r.length - 1))} of ${fmtSize(r.size)}</span>
        <button class="iconbtn" data-hx="next" title="Next ${HEX_PAGE / 1024} KiB" ${r.offset >= last ? 'disabled' : ''}>›</button>
        <button class="iconbtn" data-hx="last" title="End" ${r.offset >= last ? 'disabled' : ''}>»</button>
        <input class="hx-goto" placeholder="Go to offset (0x1F or 31)" spellcheck="false" aria-label="Go to offset" />
      </div>
      <div class="pv-hex" role="table" aria-label="Bytes">${body}</div>`;
    const go = (off) => {
      st.hexOffset = Math.max(0, Math.min(last, Math.floor(off / HEX_PAGE) * HEX_PAGE));
      this.paintHex(main);
    };
    main.querySelector('[data-hx="first"]').addEventListener('click', () => go(0));
    main.querySelector('[data-hx="prev"]').addEventListener('click', () => go(r.offset - HEX_PAGE));
    main.querySelector('[data-hx="next"]').addEventListener('click', () => go(r.offset + HEX_PAGE));
    main.querySelector('[data-hx="last"]').addEventListener('click', () => go(last));
    const gotoInput = main.querySelector('.hx-goto');
    gotoInput.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter') return;
      const off = parseOffset(gotoInput.value);
      if (off == null) return;
      if (Number.isNaN(off) || off >= r.size) {
        gotoInput.classList.add('invalid');
        gotoInput.title = Number.isNaN(off) ? 'Not an offset: try 0x1F, 1Fh or 31' : `Past the end: the file is ${r.size.toLocaleString()} bytes`;
        return;
      }
      go(off);
    });
    gotoInput.addEventListener('input', () => gotoInput.classList.remove('invalid'));
  }

  // ------------------------------------------------------------- compare
  /** Menu items for comparing `path` with another file. */
  compareMenuItems(path) {
    const items = [];
    const other = this.otherPaneSelection();
    if (other && other !== path) items.push({ label: `With ${baseName(other)} (other pane)`, icon: 'panes', run: () => this.compare(path, other) });
    if (this.compareFirst && this.compareFirst !== path) {
      items.push({ label: `With ${baseName(this.compareFirst)}`, icon: 'columns', hint: 'chosen before', run: () => this.compare(this.compareFirst, path) });
    }
    items.push({
      label: 'Choose it, then compare with the next file',
      icon: 'check',
      run: () => {
        this.compareFirst = path;
        this.app.toast('info', 'Chosen for comparing', `${baseName(path)} — now right-click another file and choose Compare with ${baseName(path)}.`);
      },
    });
    return items;
  }

  /** The file selected in the right pane, in dual pane. */
  otherPaneSelection() {
    const s = this.app.shell;
    if (s.layout !== 'dual' || !s._rlist || !s.rightPane?.listing) return null;
    const sel = s._rlist.selectedRowObjects?.() || [];
    const row = sel.find(({ row: r }) => !r.dir)?.row;
    return row ? s.rightPane.listing.prefix + row.name : null;
  }

  /** Open Compare for two files. */
  async compare(leftPath, rightPath) {
    let a;
    let b;
    try {
      [a, b] = await Promise.all([
        this.app.api(`/api/file?path=${encodeURIComponent(leftPath)}`),
        this.app.api(`/api/file?path=${encodeURIComponent(rightPath)}`),
      ]);
    } catch (e) {
      this.app.toast('warn', 'Cannot compare', e.message);
      return;
    }
    for (const [d, p] of [[a, leftPath], [b, rightPath]]) {
      if (d.binary || d.too_large || typeof d.text !== 'string') {
        this.app.toast('warn', 'Cannot compare', `${baseName(p)} has no text to compare${d.too_large ? ' (over 4 MB)' : ''}.`);
        return;
      }
    }
    const la = splitLines(a.text);
    const lb = splitLines(b.text);
    const result = diffLines(la, lb);
    const rows = sideBySide(la, lb, result);
    const stats = diffStats(rows);
    this.compareFirst = null;
    this.showCompare({ leftName: baseName(leftPath), rightName: baseName(rightPath), leftPath, rightPath, rows, stats, result, truncated: a.truncated || b.truncated });
  }

  showCompare(cmp) {
    const app = this.app;
    app.closeOverlay();
    const ov = document.createElement('div');
    ov.className = 'overlay directlook';
    const same = !cmp.stats.changed && !cmp.stats.added && !cmp.stats.deleted;
    const starts = changeStarts(cmp.rows);
    const summary = same
      ? 'The two are the same, line for line.'
      : `${cmp.stats.changed} changed · ${cmp.stats.added} added · ${cmp.stats.deleted} deleted · ${cmp.stats.same} the same${cmp.result.tooDifferent ? ' · too different to line up, shown line against line' : ''}`;
    ov.innerHTML = `
      <div class="dl-card cmp-card" role="dialog" aria-label="Compare">
        <div class="dl-head">
          <div class="dl-title">Compare</div>
          <div class="dl-sub">${escapeHtml(summary)}${cmp.truncated ? ' · the files were longer than the preview reads' : ''}</div>
          <button class="iconbtn" data-cmp="prev" title="Previous change (Shift+F7)" ${starts.length ? '' : 'disabled'}>${icons.chevronUp}</button>
          <button class="iconbtn" data-cmp="next" title="Next change (F7)" ${starts.length ? '' : 'disabled'}>${icons.chevronDown}</button>
          <button class="iconbtn" data-cmp="swap" title="Swap sides">⇄</button>
          <button class="iconbtn" data-x title="Close (Esc)">${icons.x}</button>
        </div>
        <div class="cmp-names"><div title="${escapeHtml(cmp.leftPath)}">${escapeHtml(cmp.leftName)}</div><div title="${escapeHtml(cmp.rightPath)}">${escapeHtml(cmp.rightName)}</div></div>
        <div class="cmp-body" tabindex="0">${compareRowsHtml(cmp.rows)}</div>
      </div>`;
    document.body.appendChild(ov);
    app.overlay = ov;
    const body = ov.querySelector('.cmp-body');
    let at = -1;
    const jump = (dir) => {
      if (!starts.length) return;
      at = (at + dir + starts.length) % starts.length;
      // A change inside a fold opens it first.
      const el = body.querySelector(`[data-r="${starts[at]}"]`) || this.unfoldTo(body, cmp.rows, starts[at]);
      body.querySelectorAll('.cmp-row.focus').forEach((x) => x.classList.remove('focus'));
      el?.classList.add('focus');
      el?.scrollIntoView({ block: 'center' });
    };
    ov.querySelector('[data-cmp="next"]').addEventListener('click', () => jump(1));
    ov.querySelector('[data-cmp="prev"]').addEventListener('click', () => jump(-1));
    ov.querySelector('[data-cmp="swap"]').addEventListener('click', () => this.compare(cmp.rightPath, cmp.leftPath));
    ov.querySelector('[data-x]').addEventListener('click', () => app.closeOverlay());
    ov.addEventListener('mousedown', (e) => {
      if (e.target === ov) app.closeOverlay();
    });
    ov.addEventListener('keydown', (e) => {
      if (e.key === 'F7') {
        e.preventDefault();
        jump(e.shiftKey ? -1 : 1);
      }
    });
    body.addEventListener('click', (e) => {
      const fold = e.target.closest('[data-fold]');
      if (fold) this.unfold(fold, cmp.rows);
    });
    body.focus();
    if (starts.length) jump(1);
  }

  unfold(fold, rows) {
    const [from, to] = fold.dataset.fold.split('-').map(Number);
    const tmp = document.createElement('div');
    tmp.innerHTML = rows.slice(from, to).map((r, i) => rowHtml(r, from + i)).join('');
    fold.replaceWith(...tmp.childNodes);
  }

  unfoldTo(body, rows, index) {
    for (const f of body.querySelectorAll('[data-fold]')) {
      const [from, to] = f.dataset.fold.split('-').map(Number);
      if (index >= from && index < to) {
        this.unfold(f, rows);
        return body.querySelector(`[data-r="${index}"]`);
      }
    }
    return null;
  }

  /** The row menu's entries for comparing, for the files right-clicked. */
  rowMenuItems(paths, row) {
    if (row.dir) return [];
    if (paths.length === 2) return [{ label: 'Compare these two', icon: 'columns', run: () => this.compare(paths[0], paths[1]) }];
    if (paths.length !== 1) return [];
    const p = paths[0];
    const items = [];
    if (this.compareFirst && this.compareFirst !== p) items.push({ label: `Compare with ${baseName(this.compareFirst)}`, icon: 'columns', run: () => this.compare(this.compareFirst, p) });
    const other = this.otherPaneSelection();
    if (other && other !== p) items.push({ label: `Compare with ${baseName(other)} (other pane)`, icon: 'panes', run: () => this.compare(p, other) });
    items.push({
      label: 'Choose for comparing',
      icon: 'check',
      checked: this.compareFirst === p,
      run: () => {
        this.compareFirst = p;
        this.app.toast('info', 'Chosen for comparing', `${baseName(p)} — right-click another file and choose Compare with ${baseName(p)}.`);
      },
    });
    return items;
  }
}

// ------------------------------------------------------------------ helpers
function baseName(p) {
  return String(p).split(/[\\/]/).filter(Boolean).pop() || String(p);
}

/** The first `n` characters of a token list, as tokens. */
export function sliceTokens(tokens, n) {
  const out = [];
  let left = n;
  for (const tk of tokens) {
    if (left <= 0) break;
    if (tk.t.length <= left) out.push(tk);
    else out.push({ t: tk.t.slice(0, left), c: tk.c });
    left -= tk.t.length;
  }
  return out;
}

function sideHtml(side, other, kind) {
  if (!side) return `<span class="cmp-n"></span><span class="cmp-t cmp-empty"></span>`;
  let text = escapeText(side.text);
  if (kind === 'chg' && other) {
    const [p, s] = changedSpan(side.text, other.text);
    const t = side.text;
    text = `${escapeText(t.slice(0, p))}<em>${escapeText(t.slice(p, t.length - s))}</em>${escapeText(t.slice(t.length - s))}`;
  }
  return `<span class="cmp-n">${side.n}</span><span class="cmp-t">${text || ' '}</span>`;
}

function rowHtml(r, i) {
  return `<div class="cmp-row ${r.kind}" data-r="${i}"><div class="cmp-l">${sideHtml(r.left, r.right, r.kind)}</div><div class="cmp-r">${sideHtml(r.right, r.left, r.kind)}</div></div>`;
}

/** Rows, with runs of more than FOLD_MIN shared lines folded down to their edges. */
export function compareRowsHtml(rows) {
  let html = '';
  let i = 0;
  while (i < rows.length) {
    if (rows[i].kind !== 'eq') {
      html += rowHtml(rows[i], i);
      i++;
      continue;
    }
    let j = i;
    while (j < rows.length && rows[j].kind === 'eq') j++;
    const keepHead = i === 0 ? 0 : FOLD_CONTEXT;
    const keepTail = j === rows.length ? 0 : FOLD_CONTEXT;
    if (j - i - keepHead - keepTail >= FOLD_MIN) {
      for (let k = i; k < i + keepHead; k++) html += rowHtml(rows[k], k);
      const from = i + keepHead;
      const to = j - keepTail;
      html += `<button class="cmp-fold" data-fold="${from}-${to}">${(to - from).toLocaleString()} lines the same — show them</button>`;
      for (let k = to; k < j; k++) html += rowHtml(rows[k], k);
    } else for (let k = i; k < j; k++) html += rowHtml(rows[k], k);
    i = j;
  }
  return html || '<div class="hint" style="padding:16px">Both files are empty.</div>';
}
