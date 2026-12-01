// Virtualised list.
//
// Only rows inside the viewport (plus a small overscan) exist in the DOM. For
// the 100,000-entry folder this means ~40 nodes instead of 100,000, which is why
// scrolling stays inside the 8 ms frame budget while the folder is huge.
//
// The renderer is hand-written: no framework reconcile pass, no per-row object
// churn. Rows are recycled from a pool and patched in place.
import { iconFor } from './icons.js';
import { perf } from './perf.js';

const OVERSCAN = 6;
const SCROLL_BUDGET = 5; // ms per scroll frame before we yield to the next one
const COLS = ['name', 'size', 'mtime', 'tags'];

export class VirtualList {
  constructor(root, opts) {
    this.root = root;
    this.opts = opts;
    this.rows = [];
    this.order = null;
    this.rowH = 34;
    this.pool = [];
    this.rendered = new Map(); // index -> element
    this.selected = new Set();
    this.anchor = -1;
    this.cursor = -1;
    this.lastRange = '';
    this._onScroll = () => this.paint();
    this._rafPending = false;

    root.innerHTML = `
      <div class="listhead" role="presentation"></div>
      <div class="scroller" tabindex="0">
        <div class="sizer"><div class="rows"></div></div>
      </div>`;
    this.head = root.querySelector('.listhead');
    this.scroller = root.querySelector('.scroller');
    this.sizer = root.querySelector('.sizer');
    this.container = root.querySelector('.rows');
    this.scroller.addEventListener('scroll', this._onScroll, { passive: true });
    this.buildHead();
    this.observeResize();
  }

  observeResize() {
    if (typeof ResizeObserver === 'undefined') return;
    this.ro = new ResizeObserver(() => this.paint(true));
    this.ro.observe(this.scroller);
  }

  buildHead() {
    const cols = this.opts.columns();
    this.head.style.gridTemplateColumns = cols.template;
    this.head.innerHTML = cols.items
      .map(
        (c) =>
          `<div class="hcell ${c.sortable === false ? 'nosort' : ''} ${this.opts.sortKey() === c.key ? 'sorted' : ''}" data-key="${c.key}">${c.label}<span class="arrow">${this.opts.sortDir() > 0 ? '↑' : '↓'}</span></div>`
      )
      .join('');
    this.head.querySelectorAll('.hcell[data-key]').forEach((el) => {
      el.addEventListener('click', () => {
        if (el.classList.contains('nosort')) return;
        this.opts.onSort(el.dataset.key);
      });
    });
  }

  /**
   * Install a listing. Re-installing the *same* listing and order is a no-op
   * beyond a repaint: re-rendering the shell must not tear down and rebuild a
   * list that has not changed, which is what keeps navigation cheap and stops
   * repeated renderMain() calls from costing a frame each.
   */
  setRows(listing, order) {
    const same = listing === this.listing && order === this.order;
    this.listing = listing;
    this.rows = listing; // rows are fetched lazily through listing.get()
    this.order = order || (listing ? Uint32Array.from({ length: listing.n }, (_, i) => i) : new Uint32Array(0));
    if (same) {
      this.paint(false);
      return;
    }
    this.selected.clear();
    this.cursor = -1;
    this.anchor = -1;
    this.lastRange = '';
    this.renderAll(true);
  }

  get count() {
    return this.order ? this.order.length : 0;
  }

  measure() {
    const h = parseFloat(getComputedStyle(this.root).getPropertyValue('--row-h')) || 34;
    this.rowH = h;
  }

  renderAll(resetScroll = false) {
    this.measure();
    this.sizer.style.height = `${this.count * this.rowH}px`;
    if (resetScroll) this.scroller.scrollTop = 0;
    // Clear recycled nodes so a new listing never shows stale text.
    for (const el of this.rendered.values()) el.remove();
    this.rendered.clear();
    this.pool = [];
    this.buildHead();
    this.paint(true);
  }

  /**
   * Refresh already-rendered rows in place, without a layout pass.
   *
   * This is the lazy-metadata landing path. A full `paint(true)` rebuilds every
   * visible row, which is the right cost for a sort but the wrong cost for "twelve
   * sizes just arrived": rebuilding while the user scrolls a 100k folder pushed
   * the p99 frame cost from ~6 ms past the 8 ms budget. Patching only the cells
   * that changed keeps it at the cost of a few textContent writes.
   */
  refreshRendered() {
    if (!this.order || !this.listing) return 0;
    let touched = 0;
    for (const [vi, el] of this.rendered) {
      const row = this.listing.get(this.order[vi]);
      if (!row) continue;
      const sizeEl = el.querySelector('.c-size');
      const sizeText = this.opts.sizeText ? this.opts.sizeText(row) : row.dir ? '—' : fmtSize(row.size);
      if (sizeEl.textContent !== sizeText) {
        sizeEl.textContent = sizeText;
        touched++;
      }
      const mtimeEl = el.querySelector('.c-mtime');
      const mText = row.mtime ? fmtDate(row.mtime) : '—';
      if (mtimeEl.textContent !== mText) {
        mtimeEl.textContent = mText;
        touched++;
      }
    }
    return touched;
  }

  visibleRange() {
    const top = this.scroller.scrollTop;
    const h = this.scroller.clientHeight || 400;
    const first = Math.max(0, Math.floor(top / this.rowH) - OVERSCAN);
    const last = Math.min(this.count, Math.ceil((top + h) / this.rowH) + OVERSCAN);
    return [first, last];
  }

  /**
   * Paint the visible window. Scrolling is *incremental*: rows that are still in
   * range keep their DOM node untouched, so scrolling a 100k folder costs the
   * handful of rows that actually entered the viewport, not the whole window.
   */
  paint(force = false) {
    if (!this.order) return;
    const t0 = performance.now();
    const [first, last] = this.visibleRange();
    let created = 0;
    for (let vi = first; vi < last; vi++) {
      if (!force && this.rendered.has(vi)) continue;
      const row = this.listing.get(this.order[vi]);
      const el = this.patchOrCreate(this.rendered.get(vi), row, vi);
      if (!this.rendered.has(vi)) created++;
      this.rendered.set(vi, el);
      if (created > 0 && performance.now() - t0 > SCROLL_BUDGET && vi + 1 < last) {
        // Out of budget for this frame: finish the rest on the next frame so the
        // scrollbar never stutters behind a queue of DOM work.
        this.offsetNodes();
        this._pendingRange = [vi + 1, last];
        if (!this._pendingRaf) {
          this._pendingRaf = requestAnimationFrame(() => {
            this._pendingRaf = null;
            const [a, b] = this._pendingRange || [0, 0];
            for (let k = a; k < b; k++) {
              if (this.rendered.has(k)) continue;
              const r = this.listing.get(this.order[k]);
              this.rendered.set(k, this.patchOrCreate(null, r, k));
            }
            this.recycleOutside();
          });
        }
        break;
      }
    }
    this.recycleOutside();
    this.offsetNodes();
    const ms = performance.now() - t0;
    perf.work_(ms);
    this.opts.onPaint?.(ms, last - first);
  }

  recycleOutside() {
    const [first, last] = this.visibleRange();
    for (const [vi, el] of this.rendered) {
      if (vi < first || vi >= last) {
        el.remove();
        if (this.pool.length < 80) this.pool.push(el);
        this.rendered.delete(vi);
      }
    }
  }

  offsetNodes() {
    const top = this.visibleRange()[0] * this.rowH;
    this.container.style.transform = `translateY(${top}px)`;
  }

  patchOrCreate(el, row, vi) {
    if (!el) {
      el = this.pool.pop();
      if (!el) {
        el = document.createElement('div');
        el.className = 'row';
        el.setAttribute('role', 'row');
        el.innerHTML = `<div class="c-name"><span class="icon"></span><span class="name"></span><span class="dirarrow">›</span></div><div class="meta c-size"></div><div class="meta c-mtime"></div><div class="tagchips c-tags"></div>`;
        el.addEventListener('click', (e) => this.opts.onClick?.(row, vi, e));
        el.addEventListener('dblclick', (e) => this.opts.onOpen?.(row, vi, e));
        el.addEventListener('contextmenu', (e) => this.opts.onContext?.(row, vi, e));
        el.addEventListener('mouseenter', () => this.opts.onHover?.(row, vi));
      }
      this.container.appendChild(el);
    }
    el.dataset.vi = vi;
    // Bind row by index: the element is recycled, so the handler must read the
    // current binding rather than a captured row.
    el._row = row;
    el._vi = vi;

    const cols = this.opts.columns();
    el.style.gridTemplateColumns = cols.template;

    const isDir = row.dir;
    const cls = ['row'];
    if (isDir) cls.push('dir');
    if (this.selected.has(vi)) cls.push('selected');
    if (row.color) cls.push('tinted');
    el.className = cls.join(' ');
    if (row.color) {
      const c = row.color;
      el.style.setProperty('--tint', hexToRgba(c.color, Math.min(0.34, (c.tint ?? 12) / 100)));
    } else {
      el.style.removeProperty('--tint');
    }

    const iconEl = el.querySelector('.icon');
    if (isDir && row.color) iconEl.style.color = row.color.color;
    else iconEl.style.color = '';
    iconEl.innerHTML = iconFor(row);

    const nameEl = el.querySelector('.name');
    const label = this.opts.labelFor ? this.opts.labelFor(row) : row.name;
    if (nameEl.textContent !== label) nameEl.textContent = label;
    if (this.opts.highlightName && this.opts.highlightName(row)) {
      nameEl.innerHTML = this.opts.highlightName(row);
    }

    const sizeEl = el.querySelector('.c-size');
    const sizeText = this.opts.sizeText ? this.opts.sizeText(row) : isDir ? '—' : fmtSize(row.size);
    if (sizeEl.textContent !== sizeText) sizeEl.textContent = sizeText;

    const mtimeEl = el.querySelector('.c-mtime');
    const mText = row.mtime ? fmtDate(row.mtime) : '—';
    if (mtimeEl.textContent !== mText) mtimeEl.textContent = mText;

    const tagsEl = el.querySelector('.c-tags');
    const sig = row.tags ? row.tags.join(',') : '';
    if (tagsEl._sig !== sig) {
      tagsEl._sig = sig;
      tagsEl.innerHTML = this.opts.tagsHtml ? this.opts.tagsHtml(row) : '';
    }
    this.opts.decorate?.(el, row);
    return el;
  }

  select(vi, { additive = false, range = false } = {}) {
    if (!additive && !range) this.selected.clear();
    if (range && this.anchor >= 0) {
      const [a, b] = [Math.min(this.anchor, vi), Math.max(this.anchor, vi)];
      for (let i = a; i <= b; i++) this.selected.add(i);
    } else {
      this.selected.add(vi);
      this.anchor = vi;
    }
    this.cursor = vi;
    this.repaintSelection();
    this.opts.onSelectionChange?.(this.selectedRowObjects());
  }

  selectAll() {
    for (let i = 0; i < this.count; i++) this.selected.add(i);
    this.repaintSelection();
    this.opts.onSelectionChange?.(this.selectedRowObjects());
  }

  clearSelection() {
    this.selected.clear();
    this.repaintSelection();
    this.opts.onSelectionChange?.([]);
  }

  repaintSelection() {
    for (const [vi, el] of this.rendered) {
      el.classList.toggle('selected', this.selected.has(vi));
    }
  }

  selectedRowObjects() {
    return [...this.selected].sort((a, b) => a - b).map((vi) => ({ vi, row: this.listing.get(this.order[vi]) }));
  }

  cursorRow() {
    return this.cursor >= 0 && this.cursor < this.count ? { vi: this.cursor, row: this.listing.get(this.order[this.cursor]) } : null;
  }

  moveCursor(delta, { extend = false } = {}) {
    const next = Math.max(0, Math.min(this.count - 1, (this.cursor < 0 ? 0 : this.cursor) + delta));
    const row = next * this.rowH;
    const top = this.scroller.scrollTop;
    const h = this.scroller.clientHeight;
    if (row < top) this.scroller.scrollTop = row;
    else if (row + this.rowH > top + h) this.scroller.scrollTop = row + this.rowH - h;
    this.select(next, { additive: extend, range: extend && this.cursor >= 0 });
    if (!extend) this.anchor = next;
  }

  ensureVisible(vi) {
    const row = vi * this.rowH;
    const top = this.scroller.scrollTop;
    const h = this.scroller.clientHeight;
    if (row < top) this.scroller.scrollTop = row;
    else if (row + this.rowH > top + h) this.scroller.scrollTop = row + this.rowH - h;
  }

  /** Resolve the row currently under the mouse/cursor for context menus. */
  rowAt(vi) {
    return vi >= 0 && vi < this.count ? this.listing.get(this.order[vi]) : null;
  }

  pathAt(row) {
    return row.path;
  }
}

export function fmtSize(n) {
  if (n == null) return '—';
  if (n < 1024) return `${n} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = n / 1024;
  let u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u++;
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[u]}`;
}

export function fmtDate(ms) {
  const d = new Date(ms);
  const now = Date.now();
  const diff = now - ms;
  if (diff < 60_000) return 'just now';
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)} min ago`;
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)} h ago`;
  if (diff < 7 * 86_400_000) return `${Math.floor(diff / 86_400_000)} d ago`;
  return d.toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: d.getFullYear() === new Date().getFullYear() ? undefined : 'numeric' });
}

function hexToRgba(hex, alpha) {
  const h = hex.replace('#', '');
  const full = h.length === 3 ? h.split('').map((c) => c + c).join('') : h;
  const r = parseInt(full.slice(0, 2), 16);
  const g = parseInt(full.slice(2, 4), 16);
  const b = parseInt(full.slice(4, 6), 16);
  return `rgba(${r},${g},${b},${alpha.toFixed(3)})`;
}
