// Application shell: tabs, layouts, tree, column view, omnibar, keyboard.
import { icons } from './icons.js';
import { VirtualList, fmtSize, fmtDate } from './vlist.js';
import { decodeListing, sortOrder, KIND } from './decode.js';
import { toSpec, matchOrder, specKey } from './namefilter.js';
import { visitsUnder, timeAgo, placeName } from './places.js';
import { perf } from './perf.js';
import { DENSE_TITLE } from './labels.js';

export const COLS_TEMPLATE_WITH_TAGS = 'minmax(0,1fr) 92px 118px 168px';
export const COLS_TEMPLATE_NO_TAGS = 'minmax(0,1fr) 92px 118px';

const LAYOUTS = ['list', 'columns', 'dual'];

export class Shell {
  constructor(app) {
    this.app = app;
    this.tabs = [];
    this.activeId = null;
    this.seq = 0;
    this.layout = app.settings.layout || 'list';
    this.showTree = true;
    this.sortKey = 'name';
    this.sortDir = 1;
    this.searchMode = null; // null | 'folder' | 'all'
    this.searchQuery = '';
    this.searchResult = null;
    this.searchBusy = false;
    this.previewPath = null;
    this.previewOpen = false;
    this.dualFocus = 'left';
    this.treeCache = new Map();
    this.treeOpen = new Set();
    this.menu = null;
    this.closedTabs = []; // most recently closed last; Ctrl+Shift+T reopens
    this.folderSizes = new Map(); // rel path -> measured bytes (on demand)
    this.gitStatus = new Map(); // entry name -> porcelain code, for the open folder
    this.groupBy = null; // null | 'type' | 'date' | 'size'
  }

  // ---------------------------------------------------------------- startup
  mount(root) {
    root.innerHTML = this.skeleton();
    this.el = {
      tabstrip: root.querySelector('.tabstrip'),
      toolbar: root.querySelector('.toolbar'),
      main: root.querySelector('.main'),
      tree: root.querySelector('.tree'),
      panelL: root.querySelector('.panel-l'),
      panelR: root.querySelector('.panel-r'),
      gutter: root.querySelector('.gutter'),
      status: root.querySelector('.statusbar'),
      toasts: root.querySelector('.toasts'),
      crumbArea: root.querySelector('.crumb-area'),
    };
    this.bindChrome();
    return this;
  }

  skeleton() {
    return `
    <div class="appbar">
      <div class="brand">
        <svg width="19" height="19" viewBox="0 0 24 24" fill="none" aria-hidden="true">
          <path d="M4 6.2A1.6 1.6 0 0 1 5.6 4.6h4.3l1.9 2.3h7.6A1.6 1.6 0 0 1 21 8.5v9.3a1.6 1.6 0 0 1-1.6 1.6H5.6A1.6 1.6 0 0 1 4 17.8Z" stroke="#7c8cff" stroke-width="1.6" fill="rgba(124,140,255,.14)"/>
          <path d="M8 12h6M8 15h4" stroke="#a48bff" stroke-width="1.7" stroke-linecap="round"/>
          <circle cx="16.6" cy="7.4" r="3.2" fill="var(--surf-1)" stroke="#6ee7b7" stroke-width="1.4"/>
          <path d="m15.4 7.4 1 1 1.6-1.7" stroke="#6ee7b7" stroke-width="1.3" stroke-linecap="round"/>
        </svg>
        <span>Sift</span><span class="ver" data-ver></span>
      </div>
      <div class="seg" role="group" aria-label="Layout">
        <button class="iconbtn" data-layout="list" title="List view (Ctrl+1)">${icons.list}</button>
        <button class="iconbtn" data-layout="columns" title="Column view (Ctrl+2)">${icons.columns}</button>
        <button class="iconbtn" data-layout="dual" title="Dual pane (Ctrl+3)">${icons.panes}</button>
      </div>
      <button class="iconbtn" data-act="toggle-tree" title="Toggle tree (Ctrl+B)">${icons.tree}</button>
      <div class="spacer"></div>
      <button class="pill toggle" data-act="palette" title="Command palette (Ctrl+K)">${icons.sparkle}<span>Command palette</span><span class="kbd">Ctrl K</span></button>
      <button class="iconbtn" data-act="undo" title="Undo history (Ctrl+Z)">${icons.undo}</button>
      <button class="iconbtn" data-act="queue" title="Operation queue (Ctrl+J)">${icons.queue}</button>
      <button class="iconbtn" data-act="bench" title="Benchmarks">${icons.cpu}</button>
      <button class="iconbtn" data-act="settings" title="Settings (Ctrl+,)">${icons.gear}</button>
    </div>
    <div class="tabstrip" role="tablist"></div>
    <div class="toolbar">
      <button class="iconbtn" data-act="back" title="Back (Alt+←)">${icons.arrowLeft}</button>
      <button class="iconbtn" data-act="forward" title="Forward (Alt+→)">${icons.arrowRight}</button>
      <button class="iconbtn" data-act="up" title="Up (Alt+↑)">${icons.chevronUp}</button>
      <div class="omnibar">
        <span class="omniicon">${icons.search}</span>
        <div class="crumb-area"></div>
        <input class="omni-input" placeholder="Path, search, or a command —  /  to focus" spellcheck="false" aria-label="Omnibar" />
        <button class="iconbtn omni-hist" data-act="places-menu" title="Recent and pinned folders (Alt+↓)" aria-haspopup="menu">${icons.chevronDown}</button>
        <button class="pill toggle" data-act="semantic-toggle" title="${escapeHtml(DENSE_TITLE)} Click to turn it on or off.">${icons.sparkle}<span>Fuzzy</span></button>
      </div>
      <button class="btn ghost" data-act="new-folder" title="New folder (Ctrl+Shift+N)">${icons.plus}<span>Folder</span></button>
    </div>
    <div class="main mica">
      <div class="tree" role="tree"></div>
      <div class="panel panel-l"></div>
      <div class="gutter"></div>
      <div class="panel panel-r hidden"></div>
      <div class="preview hidden" role="complementary" aria-label="Preview"></div>
    </div>
    <div class="statusbar"></div>
    <div class="toasts"></div>`;
  }

  bindChrome() {
    const r = this.el;
    window.addEventListener('resize', () => this.applyLayoutClasses());
    r.tabstrip.addEventListener('dblclick', (e) => {
      if (e.target.closest('.tab')) return;
      this.newTab(this.activeTab()?.cwd || '/');
    });
    r.toolbar.querySelector('.omni-input').addEventListener('focus', () => this.openOmnibar());
    r.toolbar.querySelector('.omni-input').addEventListener('input', (e) => this.onOmniInput(e.target.value));
    r.toolbar.querySelector('.omni-input').addEventListener('keydown', (e) => this.onOmniKey(e));

    r.main.querySelectorAll('[data-layout]').forEach(() => {});
    document.querySelectorAll('[data-layout]').forEach((b) =>
      b.addEventListener('click', () => this.setLayout(b.dataset.layout))
    );
    document.querySelectorAll('[data-act]').forEach((b) =>
      b.addEventListener('click', () => this.app.command(b.dataset.act))
    );
    this.el.tree.addEventListener('click', (e) => this.onTreeClick(e));
    this.bindGutter();
    this.setLayout(this.layout, { silent: true });
  }

  bindGutter() {
    const g = this.el.gutter;
    let dragging = false;
    g.addEventListener('pointerdown', (e) => {
      dragging = true;
      g.setPointerCapture(e.pointerId);
    });
    g.addEventListener('pointermove', (e) => {
      if (!dragging) return;
      const rect = this.el.main.getBoundingClientRect();
      const left = Math.max(220, Math.min(rect.width - 320, e.clientX - rect.left));
      this.el.main.style.gridTemplateColumns =
        this.showTree && this.layout === 'dual'
          ? `224px ${left}px 6px ${rect.width - left - 234}px`
          : this.layout === 'dual'
            ? `${left}px 6px ${rect.width - left - 6}px`
            : this.el.main.style.gridTemplateColumns;
    });
    g.addEventListener('pointerup', () => (dragging = false));
  }

  // ------------------------------------------------------------------- tabs
  activeTab() {
    return this.tabs.find((t) => t.id === this.activeId) || null;
  }

  newTab(cwd = '/', { activate = true, layout = null } = {}) {
    const t0 = performance.now();
    const tab = {
      id: ++this.seq,
      cwd,
      history: [cwd],
      hi: 0,
      layout: layout || this.layout,
      sortKey: this.sortKey,
      sortDir: this.sortDir,
      scroll: 0,
      pinned: false,
      locked: false,
      color: null,
      title: cwd === '/' ? this.app.rootLabel : cwd.split('/').filter(Boolean).pop(),
      filter: { text: '', regex: false, caseSensitive: false },
      filterScope: 'folder',
      regexMatch: null,
      listing: null,
      order: null,
    };
    this.tabs.push(tab);
    if (activate) this.activate(tab.id);
    else this.paintTabs();
    perf.mark('tab', performance.now() - t0, { kind: 'new' });
    return tab;
  }

  closeTab(id) {
    const i = this.tabs.findIndex((t) => t.id === id);
    if (i < 0) return;
    const tab = this.tabs[i];
    if (tab.locked) {
      this.app.toast('warn', 'Tab is locked', 'Unlock it (Ctrl+Shift+L) to close.');
      return;
    }
    if (this.tabs.length === 1) {
      // Closing the last tab is allowed; the window asks before discarding.
      if (this.app.windowTabsGuard()) return;
    }
    this.tabs.splice(i, 1);
    // Remember it for Ctrl+Shift+T before it goes.
    this.closedTabs.push({ cwd: tab.cwd, layout: tab.layout });
    if (this.closedTabs.length > 20) this.closedTabs.shift();
    if (this.activeId === id) {
      const next = this.tabs[Math.max(0, i - 1)];
      if (next) this.activate(next.id);
      else {
        this.activeId = null;
        this.paintTabs();
        this.newTab('/');
      }
    } else this.paintTabs();
    perf.mark('tab', performance.now(), { kind: 'close' });
  }

  activate(id) {
    this.activeId = id;
    const tab = this.activeTab();
    if (!tab) return;
    this.sortKey = tab.sortKey;
    this.sortDir = tab.sortDir;
    this.layout = tab.layout;
    this.paintTabs();
    this.applyLayoutClasses();
    this.navigate(tab.cwd, { fromTab: true });
  }

  moveTab(from, to) {
    const [t] = this.tabs.splice(from, 1);
    this.tabs.splice(to, 0, t);
    this.paintTabs();
  }

  paintTabs() {
    const strip = this.el.tabstrip;
    const frag = document.createDocumentFragment();
    for (const t of this.tabs) {
      const el = document.createElement('div');
      el.className = `tab${t.id === this.activeId ? ' active' : ''}${t.pinned ? ' pinned' : ''}${t.locked ? ' locked' : ''}`;
      el.draggable = true;
      el.dataset.id = t.id;
      el.setAttribute('role', 'tab');
      el.setAttribute('aria-selected', String(t.id === this.activeId));
      const dot = t.color ? `<span class="tabdot" style="background:${t.color}"></span>` : '';
      const lock = t.locked ? `<span class="tablock">${icons.lock}</span>` : '';
      el.innerHTML = t.pinned
        ? `${dot}${lock}<span class="tablabel sr">${escapeHtml(t.title)}</span>`
        : `${dot}${lock}<span class="tablabel">${escapeHtml(t.title)}</span><button class="tabclose" data-close="${t.id}" aria-label="Close tab">${icons.x}</button>`;
      frag.appendChild(el);
    }
    const add = document.createElement('button');
    add.className = 'tabadd';
    add.innerHTML = icons.plus;
    add.title = 'New tab (Ctrl+T)';
    add.dataset.act2 = 'new-tab';
    frag.appendChild(add);
    strip.replaceChildren(frag);

    strip.querySelectorAll('.tab').forEach((el) => {
      const id = Number(el.dataset.id);
      el.addEventListener('mousedown', (e) => {
        if (e.button === 1) {
          // Middle-click closes exactly this tab, browser-style.
          e.preventDefault();
          this.closeTab(id);
          return;
        }
        if (e.button !== 0) return;
        if (e.target.closest('[data-close]')) {
          e.stopPropagation();
          this.closeTab(id);
          return;
        }
        this.activate(id);
      });
      el.addEventListener('dblclick', () => this.activate(id));
      el.addEventListener('contextmenu', (e) => {
        e.preventDefault();
        this.app.showTabMenu(e, this.tabs.find((t) => t.id === id));
      });
      el.addEventListener('dragstart', (e) => {
        e.dataTransfer.setData('text/sift-tab', String(id));
        el.classList.add('dragging');
      });
      el.addEventListener('dragend', (e) => {
        el.classList.remove('dragging');
        strip.querySelectorAll('.drop-before,.drop-after').forEach((x) => x.classList.remove('drop-before', 'drop-after'));
        // Dragged out of the window entirely: the tab moves to a new window
        // carrying its folder, the way a browser tab tears off.
        const outside = e.clientX <= 0 || e.clientY <= 0 || e.clientX >= window.innerWidth || e.clientY >= window.innerHeight;
        if (outside && (e.clientX !== 0 || e.clientY !== 0)) {
          const t = this.tabs.find((x) => x.id === id);
          if (t && this.tabs.length > 1) {
            window.open(`/?tab=${encodeURIComponent(t.cwd)}`, '_blank');
            this.closeTab(id);
          }
        }
      });
      el.addEventListener('dragover', (e) => {
        e.preventDefault();
        const rect = el.getBoundingClientRect();
        const after = e.clientX > rect.left + rect.width / 2;
        el.classList.toggle('drop-after', after);
        el.classList.toggle('drop-before', !after);
      });
      el.addEventListener('dragleave', () => el.classList.remove('drop-before', 'drop-after'));
      el.addEventListener('drop', (e) => {
        e.preventDefault();
        const fromId = Number(e.dataTransfer.getData('text/sift-tab'));
        const rect = el.getBoundingClientRect();
        const after = e.clientX > rect.left + rect.width / 2;
        const from = this.tabs.findIndex((t) => t.id === fromId);
        let to = this.tabs.findIndex((t) => t.id === id);
        if (from < 0 || to < 0 || from === to) return;
        if (after) to++;
        if (to > from) to--;
        this.moveTab(from, to);
      });
    });
    strip.querySelector('[data-act2="new-tab"]')?.addEventListener('click', () => this.newTab(this.activeTab()?.cwd || '/'));
  }

  // -------------------------------------------------------------- navigation
  async navigate(target, { fromTab = false, push = true, filter = null } = {}) {
    const tab = this.activeTab();
    if (!tab) return;
    if (tab.locked && !fromTab && target !== tab.cwd) {
      if (!tab._warnedLock) {
        tab._warnedLock = true;
        this.app.toast('warn', 'Tab is locked', 'Navigation is held at this root. Ctrl+Shift+L to unlock.');
      }
      return;
    }
    const t0 = performance.now();
    this.searchMode = null;
    const prevDir = tab.cwd;
    this.setBusy(true);
    let payload;
    try {
      payload = await this.app.api(`/api/list?path=${encodeURIComponent(target)}`);
    } catch (e) {
      this.setBusy(false);
      this.app.toast('err', 'Cannot open folder', e.message);
      return;
    }
    if (this.activeId !== tab.id) return; // user switched tabs mid-flight
    const listing = decodeListing(payload);
    // Going somewhere else, or reading the same folder again (after a change
    // to it, or to the tags in it)? Only going somewhere ends a find below a
    // folder or a filter: a refresh must not take either away.
    const moved = listing.dir !== prevDir;
    tab.listing = listing;
    tab.cwd = listing.dir;
    tab.rel = listing.rel;
    if (this.findView && (moved || this.findView.tabId !== tab.id)) this.findView = null;
    if (moved) {
      tab.filterScope = 'folder';
      // As in Explorer, a filter is for the folder it was typed in.
      if (filter == null) tab.filter = { text: '', regex: false, caseSensitive: false };
      tab.regexMatch = null;
    }
    tab.title = listing.rel === '/' ? this.app.rootLabel : listing.rel.split('/').filter(Boolean).pop();
    tab.color = listing.inherited?.color || null;
    tab.breadcrumbs = listing.breadcrumbs;
    if (push && !fromTab) {
      tab.history = tab.history.slice(0, tab.hi + 1);
      tab.history.push(listing.dir);
      tab.hi = tab.history.length - 1;
    }
    if (filter != null) tab.filter = toSpec(filter);
    this.sortKey = tab.sortKey;
    this.sortDir = tab.sortDir;
    this.applySort({ silent: true });
    this.paintTabs();
    this.paintBreadcrumbs(listing);
    this.paintTree(listing);
    this.renderMain();
    // Git status for the open folder, when it sits inside a repository: the
    // codes arrive after the list (git is a child process) and repaint it.
    this.gitStatus = new Map();
    this.app
      .api(`/api/git-status?path=${encodeURIComponent(listing.dir)}`)
      .then((g) => {
        if (this.activeTab() !== tab) return;
        this.gitStatus = new Map(Object.entries(g.entries || {}));
        if (this.gitStatus.size) this.renderMain();
      })
      .catch(() => {});
    this.setBusy(false);
    const ms = performance.now() - t0;
    perf.mark('listing', ms, { n: listing.n });
    this.app.stats.listMs = ms;
    this.app.stats.entries = listing.n;
    this.app.stats.serverMs = listing.tookMs;
    this.app.stats.wallMs = listing.wallMs;
    this.app.updateStatus();
    this.app.onNavigate?.(listing, { moved });
  }

  applySort({ silent = false } = {}) {
    const tab = this.activeTab();
    if (!tab?.listing) return;
    const L = tab.listing;
    tab.order = sortOrder(L, this.sortKey, this.sortDir, true);
    tab.filtered = this.filterTab(tab);
    if (this.groupBy) {
      // Grouping clusters the filtered order by bucket, keeping the current
      // sort inside each bucket; the bucket itself is shown as a chip.
      const buckets = new Map();
      for (const i of tab.filtered) {
        const row = L.get(i);
        const key = this.groupLabel(row);
        if (!buckets.has(key)) buckets.set(key, []);
        buckets.get(key).push(i);
      }
      tab.filtered = [...buckets.values()].flat();
    }
    if (!silent) this.app.filterBar?.afterFilter(tab);
    else queueMicrotask(() => this.app.filterBar?.afterFilter(tab));
  }

  /**
   * The tab's order with its filter applied. Plain text is filtered here. A
   * regular expression is run in the filter bar's worker; until its answer
   * for this listing and this pattern is in, the folder is shown unfiltered,
   * and the answer repaints it.
   */
  filterTab(tab) {
    const L = tab.listing;
    const spec = toSpec(tab.filter);
    if (!spec.text) return tab.order;
    if (!spec.regex) return matchOrder(L.names, tab.order, spec);
    const m = tab.regexMatch;
    if (m && m.listing === L && m.key === specKey(spec)) {
      const keep = new Uint8Array(L.n);
      for (const i of m.matches) keep[i] = 1;
      return tab.order.filter((i) => keep[i] === 1);
    }
    this.app.filterBar?.requestRegex(tab);
    return tab.order;
  }

  /** The grouping bucket for a row, for groupBy = type | date | size. */
  groupLabel(row) {
    if (this.groupBy === 'type') {
      if (row.dir) return 'Folders';
      const ext = (row.name.split('.').pop() || '').toLowerCase();
      if (['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'avif', 'bmp'].includes(ext)) return 'Images';
      if (['mp4', 'webm', 'mkv', 'mov'].includes(ext)) return 'Video';
      if (['mp3', 'wav', 'ogg', 'flac', 'm4a'].includes(ext)) return 'Audio';
      if (['md', 'txt', 'pdf', 'docx', 'odt', 'rtf'].includes(ext)) return 'Documents';
      if (['zip', 'tar', 'gz', '7z', 'rar'].includes(ext)) return 'Archives';
      return 'Other';
    }
    if (this.groupBy === 'date') {
      if (!row.mtime) return 'Unknown date';
      const age = Date.now() - row.mtime;
      const day = 86400000;
      if (age < day) return 'Today';
      if (age < 7 * day) return 'This week';
      if (age < 30 * day) return 'This month';
      return 'Older';
    }
    if (this.groupBy === 'size') {
      if (row.dir) return 'Folders';
      const s = row.size || 0;
      if (s < 100 * 1024) return 'Small';
      if (s < 10 * 1024 * 1024) return 'Medium';
      if (s < 1024 * 1024 * 1024) return 'Large';
      return 'Huge';
    }
    return '';
  }

  setGroupBy(mode) {
    this.groupBy = mode || null;
    this.applySort();
    this.renderMain();
  }

  sortBy(key) {
    const tab = this.activeTab();
    if (!tab) return;
    if (this.sortKey === key) this.sortDir *= -1;
    else {
      this.sortKey = key;
      this.sortDir = key === 'size' || key === 'mtime' ? -1 : 1;
    }
    tab.sortKey = this.sortKey;
    tab.sortDir = this.sortDir;
    this.applySort();
    this.renderMain();
  }

  /** Filter the tab on screen by name: a string, or { text, regex, caseSensitive }. */
  setFilter(spec) {
    const tab = this.activeTab();
    if (!tab) return;
    tab.filter = toSpec(spec);
    this.applySort();
    this.renderMain();
  }

  /** Select the row with this name in the folder on screen, and scroll to it. */
  revealName(name) {
    const tab = this.activeTab();
    const list = this._list;
    if (!tab?.listing || !list) return;
    const order = tab.filtered || tab.order;
    for (let k = 0; k < order.length; k++) {
      if (tab.listing.names[order[k]] === name) {
        list.select(k);
        list.ensureVisible(k);
        return;
      }
    }
  }

  /** Give the keyboard to the list on screen. */
  focusList() {
    const sc = this._list?.scroller;
    if (sc) {
      if (!sc.hasAttribute('tabindex')) sc.setAttribute('tabindex', '-1');
      sc.focus({ preventScroll: true });
    }
  }

  setLayout(layout, { silent = false } = {}) {
    if (!LAYOUTS.includes(layout)) return;
    if (this.layout === 'columns' && layout !== 'columns') {
      // Column view owns panelL entirely; drop its DOM so the list rebuilds.
      this.el.panelL.innerHTML = '';
      delete this._lists?.left;
    }
    this.layout = layout;
    const tab = this.activeTab();
    if (tab) tab.layout = layout;
    document.querySelectorAll('[data-layout]').forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.layout === layout)));
    this.applyLayoutClasses();
    if (!silent) {
      this.renderMain();
      this.app.saveSetting('layout', layout);
    }
  }

  /**
   * Single owner of the main grid. Tree | pane(s) | preview. Keeping this in one
   * function is what stops the classic "three places disagree about the layout"
   * class of bug.
   */
  applyLayoutClasses() {
    const dual = this.layout === 'dual';
    this.el.main.classList.toggle('dual', dual);
    this.el.main.classList.toggle('no-tree', !this.showTree);
    this.el.panelR.classList.toggle('hidden', !dual);
    this.el.gutter.classList.toggle('hidden', !dual);
    const pv = this.previewVisible && window.innerWidth > 1080;
    this.el.main.querySelector('.preview')?.classList.toggle('hidden', !pv);
    const cols = [];
    if (this.showTree) cols.push('224px');
    if (dual) cols.push('minmax(0,1fr)', '6px', 'minmax(0,1fr)');
    else cols.push('minmax(0,1fr)');
    if (pv) cols.push('minmax(300px,360px)');
    this.el.main.style.gridTemplateColumns = cols.join(' ');
  }

  setPreviewVisible(v) {
    this.previewVisible = !!v;
    this.applyLayoutClasses();
  }

  toggleTree() {
    this.showTree = !this.showTree;
    this.applyLayoutClasses();
  }

  // ------------------------------------------------------------------ render
  renderMain() {
    const tab = this.activeTab();
    if (!tab?.listing) return;
    if (this.findView && this.app.filterBar) return this.app.filterBar.renderFind(this.el.panelL);
    if (this.searchMode) return this.renderSearch();
    if (this.layout === 'columns') return this.renderColumns();
    this.paintPaneHead('left');
    this.renderList(this.el.panelL, tab, 'left');
    if (this.layout === 'dual') {
      if (!this.rightPane?.listing) {
        // Open the right pane on the same folder the first time; after that it
        // keeps its own location and history, which is the point of two panes.
        this.rightPane = {
          rel: tab.rel,
          listing: tab.listing,
          order: tab.order,
          filtered: tab.filtered,
          history: [tab.rel],
          hi: 0,
        };
        this.paintPaneHead('right');
      }
      const rp = this.rightPane;
      const rightTab = { listing: rp.listing, order: rp.order, filtered: rp.filtered, rel: rp.rel };
      this.paintPaneHead('right');
      this.renderList(this.el.panelR, rightTab, 'right');
    }
  }

  /** Per-pane navigation header in dual mode: where this pane is, and how to act. */
  paintPaneHead(side) {
    const host = side === 'left' ? this.el.panelL : this.el.panelR;
    const pane = side === 'left' ? this.activeTab() : this.rightPane;
    if (!pane?.listing) return;
    // Only dual pane needs in-pane breadcrumbs; in single-pane mode the omnibar
    // already shows the path and a second copy is just noise.
    if (this.layout !== 'dual') {
      host.querySelector(':scope > .pane-head')?.remove();
      return;
    }
    let head = host.querySelector(':scope > .pane-head');
    if (!head) {
      head = document.createElement('div');
      head.className = 'pane-head';
      host.prepend(head);
    }
    const crumbs = pane.listing.breadcrumbs || [];
    head.innerHTML = `
      <div class="ph-crumbs">${crumbs
        .map(
          (c, i) =>
            `<button class="ph-crumb${i === crumbs.length - 1 ? ' last' : ''}" data-rel="${escapeHtml(c.rel)}" title="${escapeHtml(c.rel)}">${escapeHtml(c.name)}</button>`
        )
        .join('<span class="crumb-sep">›</span>')}</div>
      <button class="ph-act" data-swap="1" title="Swap panes">${icons.panes}</button>`;
    head.querySelectorAll('.ph-crumb').forEach((b) =>
      b.addEventListener('click', () => (side === 'left' ? this.navigate(b.dataset.rel) : this.navigateRight(b.dataset.rel)))
    );
    head.querySelector('[data-swap]')?.addEventListener('click', () => this.swapPanes());
  }

  async navigateRight(rel) {
    const payload = await this.app.api(`/api/list?path=${encodeURIComponent(rel)}&meta=1`);
    const listing = decodeListing(payload);
    const rp = this.rightPane || {};
    this.rightPane = {
      rel: listing.rel,
      listing,
      order: sortOrder(listing, this.sortKey, this.sortDir, true),
      filtered: sortOrder(listing, this.sortKey, this.sortDir, true),
      history: [...(rp.history || []), listing.rel],
      hi: (rp.hi ?? -1) + 1,
    };
    this.renderMain();
    this.app.updateStatus();
  }

  swapPanes() {
    const tab = this.activeTab();
    const rp = this.rightPane;
    if (!rp?.listing) return;
    const left = { rel: tab.rel, listing: tab.listing, order: tab.order, filtered: tab.filtered, history: tab.history, hi: tab.hi };
    tab.rel = rp.rel;
    tab.listing = rp.listing;
    tab.order = rp.order;
    tab.filtered = rp.filtered;
    tab.cwd = rp.listing.dir;
    tab.history = rp.history;
    tab.hi = rp.hi;
    this.rightPane = left;
    this.paintBreadcrumbs(tab.listing);
    this.renderMain();
  }

  /** Column set for a pane, chosen from its real width so nothing gets squashed. */
  columnSpec(host) {
    const w = (host?.clientWidth || window.innerWidth) - 24;
    const anyTags = (this.app.tags || []).length > 0;
    // Only show the tag column where there is something to put in it; an empty
    // column on every folder is noise, not information.
    const listing = this.layout === 'dual' && host === this.el.panelR ? this.rightPane?.listing : this.activeTab()?.listing;
    const hasRowTags = !!(listing?._rowTags && Object.keys(listing._rowTags).length);
    const showTags = anyTags && hasRowTags && w > 620;
    const showMtime = w > 400;
    const showSize = w > 300;
    const parts = ['minmax(0,1fr)'];
    const items = [{ key: 'name', label: 'Name' }];
    if (showSize) {
      parts.push('84px');
      items.push({ key: 'size', label: 'Size' });
    }
    if (showMtime) {
      parts.push('104px');
      items.push({ key: 'mtime', label: 'Modified' });
    }
    if (showTags) {
      parts.push('152px');
      items.push({ key: 'tags', label: 'Tags' });
    }
    return { template: parts.join(' '), items };
  }

  listOptions(host, side = 'left') {
    const tab = this.activeTab();
    const listing = side === 'right' ? this.rightPane?.listing || tab.listing : tab.listing;
    const tagMap = new Map((this.app.tags || []).map((t) => [t.id, t]));
    return {
      listing,
      columns: () => this.columnSpec(host),
      sortKey: () => this.sortKey,
      sortDir: () => this.sortDir,
      onSort: (k) => this.sortBy(k),
      onClick: (row, vi, e) => this.onRowClick(row, vi, e, side),
      onOpen: (row) => this.openRow(row, side),
      onContext: (row, vi, e) => this.app.showRowMenu(e, row, side),
      labelFor: (row) => row.name,
      sizeText: (row) => {
        if (row.dir) {
          const known = this.folderSizes.get((listing.prefix || '') + row.name);
          return known != null ? fmtSize(known) : '—';
        }
        return row.size == null ? '—' : fmtSize(row.size);
      },
      tagsHtml: (row) => {
        const chips = (row.tags || []).map((id) => tagChip(tagMap.get(id))).join('');
        const git = this.gitStatus.get(row.name);
        const gitChip = git ? `<span class="tagchip git" title="Git status ${escapeHtml(git)}">${escapeHtml(git.trim() || '·')}</span>` : '';
        const groupChip = this.groupBy ? `<span class="tagchip group">${escapeHtml(this.groupLabel(row))}</span>` : '';
        // A symbolic link is an entry of its own. Sift renames, moves and
        // deletes the link, and does not go through it to outside this folder.
        const linkChip = row.link ? '<span class="tagchip link" title="A symbolic link. Renaming, moving or deleting it acts on the link, not on what it points at.">link</span>' : '';
        return linkChip + gitChip + groupChip + chips;
      },
      decorate: (el, row) => {
        if (row.dir) el.querySelector('.dirarrow').textContent = '›';
      },
      // Folders too big to stat eagerly arrive with no size/mtime. Fetch them for
      // the rows that actually entered the viewport, once, in one batched call —
      // this is the whole point of skipping the per-entry stat in the first place,
      // and without it the columns for a 100k folder stay blank forever.
      onPaint: this.onPaint.bind(this, side),
    };
  }

  onPaint(side, _ms, _count) {
    const list = this._lists?.[side];
    if (!list?.listing) return;
    if (list.listing.statsIncluded) return; // every row stat-ed eagerly already
    // Scrolling paints every frame, and a fetch per frame is a request storm that
    // starves the same budget it is trying to fill. Coalesce: wait for the scroll
    // to settle, then fetch once for whatever the settled viewport contains.
    clearTimeout(this._statTimer);
    this._statTimer = setTimeout(() => this.fillVisibleStats(side), 90);
    // If the viewport moved past rows we already know, nothing to do.
  }

  fillVisibleStats(side) {
    const list = this._lists?.[side];
    if (!list?.listing || this._statInFlight) return;
    const listing = list.listing;
    if (listing.statsIncluded) return;
    const [first, last] = list.visibleRange();
    const from = Math.max(0, first - 24);
    const to = Math.min(listing.n, last + 48);
    // Read the typed arrays directly: materialising 72 row objects on every paint
    // just to ask "is this one known yet" is work the frame budget pays for.
    const want = [];
    for (let i = from; i < to; i++) {
      const idx = list.order[i];
      if (listing.mtime(idx) == null) want.push(listing.pathOf(idx));
    }
    if (!want.length) return;
    this._statInFlight = true;
    this.app
      .api('/api/stat/many', { method: 'POST', body: { paths: want.slice(0, 400) } })
      .then((r) => {
        if (!r?.stats) return;
        // Navigation may have moved on while this was in flight; patch whatever
        // listing is on screen now rather than a detached one.
        const listNow = this._lists?.[side];
        if (!listNow?.listing) return;
        listNow.listing.fillStats(r.stats);
        // Patch the cells that changed instead of repainting the window: this runs
        // inside the frame budget, while the user may still be scrolling.
        listNow.refreshRendered();
      })
      .catch(() => {})
      .finally(() => {
        this._statInFlight = false;
      });
  }

  renderList(host, tab, side) {
    const opts = this.listOptions(host, side);
    const keepScroll = side === 'left' && this._list ? this._list.scroller.scrollTop : 0;
    if (!this._lists) this._lists = {};
    let list = this._lists[side];
    // If anything else replaced the panel's DOM (column view, search view), the
    // cached list's nodes are detached: rebuild rather than patch orphaned rows.
    if (!list || list.root !== host || !list.container?.isConnected) {
      host.innerHTML = '';
      list = new VirtualList(host, opts);
      this._lists[side] = list;
    } else {
      list.opts = opts;
    }
    const order = tab.filtered || tab.order;
    list.setRows(tab.listing, order);
    if (keepScroll) list.scroller.scrollTop = keepScroll;
    if (side === 'left') this._list = list;
    else this._rlist = list;
    if (!tab.listing.n) {
      const empty = document.createElement('div');
      empty.className = 'empty';
      empty.innerHTML = `<div class="big">This folder is empty</div><div class="sub">Drop files here, or press Ctrl+Shift+N to create a folder. Undo history still has your last operations.</div>`;
      host.querySelector('.scroller').appendChild(empty);
    }
  }

  renderColumns() {
    const tab = this.activeTab();
    const host = this.el.panelL;
    host.innerHTML = '';
    const wrap = document.createElement('div');
    wrap.className = 'colwrap';
    host.appendChild(wrap);

    const build = (relPath, chain) => {
      const col = document.createElement('div');
      col.className = 'col';
      const head = document.createElement('div');
      head.className = 'colhead';
      head.textContent = relPath === '/' ? this.app.rootLabel : relPath.split('/').filter(Boolean).pop();
      col.appendChild(head);
      for (const crumb of chain) {
        const el = document.createElement('div');
        el.className = 'colitem';
        el.innerHTML = `<span class="icon">${icons.folder}</span><span class="cname">${escapeHtml(crumb.name)}</span>`;
        el.addEventListener('click', () => this.navigate(crumb.rel, { push: true }));
        col.appendChild(el);
      }
      for (const vi of tab.filtered || tab.order) {
        const row = tab.listing.get(vi);
        const el = document.createElement('div');
        el.className = `colitem${row.dir ? ' dir' : ''}`;
        const dot = row.color ? `<span class="tdot" style="background:${row.color.color};width:7px;height:7px;border-radius:50%"></span>` : '';
        el.innerHTML = `<span class="icon">${row.dir ? icons.folder : icons.file}</span>${dot}<span class="cname">${escapeHtml(row.name)}</span>${row.dir ? `<span class="chev">${icons.chevronRight}</span>` : ''}`;
        el.addEventListener('click', () => {
          if (row.dir) this.pushColumn(wrap, row.path, row.name);
          else this.app.openFile(row.path);
        });
        el.addEventListener('contextmenu', (e) => this.app.showRowMenu(e, row));
        col.appendChild(el);
      }
      wrap.appendChild(col);
      wrap.scrollLeft = wrap.scrollWidth;
      return col;
    };
    build(tab.rel, tab.listing.breadcrumbs || []);
    this._colTab = tab;
    this._colWrap = wrap;
  }

  async pushColumn(wrap, relPath, name) {
    // Truncate everything to the right of the clicked column, then add one.
    while (wrap.children.length > 1) wrap.removeChild(wrap.lastChild);
    const payload = await this.app.api(`/api/list?path=${encodeURIComponent(relPath)}&meta=1`);
    const listing = decodeListing(payload);
    const tab = this.activeTab();
    tab.cwd = listing.dir;
    tab.rel = listing.rel;
    tab.listing = listing;
    tab.order = sortOrder(listing, this.sortKey, this.sortDir, true);
    tab.filtered = tab.order;
    // A new column is a new folder: no filter, and no find, carry over to it.
    tab.filter = { text: '', regex: false, caseSensitive: false };
    tab.filterScope = 'folder';
    tab.regexMatch = null;
    this.findView = null;
    this.app.filterBar?.syncToTab();
    this.el.panelL.innerHTML = '';
    this.el.panelL.appendChild(wrap);
    const col = document.createElement('div');
    col.className = 'col';
    for (let i = 0; i < listing.n; i++) {
      const row = listing.get(i);
      const el = document.createElement('div');
      el.className = `colitem${row.dir ? ' dir' : ''}`;
      el.innerHTML = `<span class="icon">${row.dir ? icons.folder : icons.file}</span><span class="cname">${escapeHtml(row.name)}</span>`;
      el.addEventListener('click', () => {
        if (row.dir) this.pushColumn(wrap, row.path, row.name);
        else this.app.openFile(row.path);
      });
      el.addEventListener('contextmenu', (e) => this.app.showRowMenu(e, row));
      col.appendChild(el);
    }
    wrap.appendChild(col);
    wrap.scrollLeft = wrap.scrollWidth;
    this.paintBreadcrumbs(listing);
    this.paintTabs();
    this.app.stats.entries = listing.n;
    this.app.updateStatus();
  }

  onRowClick(row, vi, e, side) {
    const list = side === 'right' ? this._rlist : this._list;
    if (e.shiftKey) list.select(vi, { range: true });
    else if (e.metaKey || e.ctrlKey) list.select(vi, { additive: true });
    else list.select(vi);
    if (this.app.settings.preview !== false) this.app.showPreview(row.path, row);
    this.app.updateStatus();
  }

  openRow(row, side = 'left') {
    if (row.dir) {
      if (side === 'right') this.navigateRight(row.path);
      else this.navigate(row.path);
    } else this.app.openFile(row.path);
  }

  // ------------------------------------------------------------------- tree
  async paintTree(listing) {
    if (!this.showTree) return;
    const tree = this.el.tree;
    const spine = (listing.breadcrumbs || []).map((b) => b.rel);
    for (const s of spine) this.treeOpen.add(s);
    const root = { name: this.app.rootLabel, path: '/', rel: '/' };
    // Build into a detached fragment and swap in one go. Rapid navigations can
    // start two paints; without a generation token their awaits interleave and
    // the tree ends up with duplicated branches.
    const gen = (this._treeGen = (this._treeGen || 0) + 1);
    const frag = document.createDocumentFragment();
    await this.renderTreeNode(frag, root, spine, gen);
    if (gen !== this._treeGen) return;
    tree.replaceChildren(frag);
  }

  async renderTreeNode(parent, node, spine, gen) {
    if (gen !== this._treeGen) return;
    const row = document.createElement('div');
    row.className = `tree-node${spine.includes(node.rel) ? ' active' : ''}`;
    row.dataset.rel = node.rel;
    const open = this.treeOpen.has(node.rel);
    row.innerHTML = `<span class="twist ${open ? 'open' : ''}">${node.rel === '/' ? icons.home : icons.chevronRight}</span><span class="tname">${escapeHtml(node.name)}</span>`;
    parent.appendChild(row);
    if (!open) return;
    let kids = this.treeCache.get(node.rel);
    if (!kids) {
      try {
        const r = await this.app.api(`/api/tree?path=${encodeURIComponent(node.rel)}`);
        kids = r.children || [];
        this.treeCache.set(node.rel, kids);
      } catch {
        kids = [];
      }
    }
    if (gen !== this._treeGen) return;
    const box = document.createElement('div');
    box.className = 'tree-children';
    parent.appendChild(box);
    for (const k of kids) await this.renderTreeNode(box, { name: k.name, rel: k.rel, path: k.path }, spine, gen);
  }

  onTreeClick(e) {
    const node = e.target.closest('.tree-node');
    if (!node) return;
    const rel = node.dataset.rel;
    if (e.target.closest('.twist')) {
      if (this.treeOpen.has(rel)) this.treeOpen.delete(rel);
      else this.treeOpen.add(rel);
      const tab = this.activeTab();
      if (tab?.listing) this.paintTree(tab.listing);
      return;
    }
    this.navigate(rel);
  }

  // ------------------------------------------------------------- breadcrumbs
  paintBreadcrumbs(listing) {
    const tab = this.activeTab();
    const area = this.el.crumbArea;
    area.innerHTML = '';
    const crumbs = listing.breadcrumbs || [];
    crumbs.forEach((c, i) => {
      if (i) area.appendChild(this.crumbSeparator(crumbs[i - 1]));
      const el = document.createElement('button');
      el.className = `crumb${i === crumbs.length - 1 ? ' last' : ''}`;
      el.title = `${c.rel} — right-click for its history and subfolders`;
      const color = i === crumbs.length - 1 && listing.inherited ? listing.inherited.color : null;
      el.innerHTML = `${color ? `<span class="crumbdot" style="background:${color}"></span>` : ''}${escapeHtml(c.name)}`;
      el.addEventListener('click', (e) => {
        if (e.ctrlKey || e.metaKey) this.newTab(c.rel);
        else this.navigate(c.rel);
      });
      el.addEventListener('auxclick', (e) => {
        if (e.button === 1) this.newTab(c.rel);
      });
      el.addEventListener('contextmenu', (e) => this.crumbMenu(e, c));
      area.appendChild(el);
    });
    // After the last segment, the folder on screen's own subfolders.
    if (crumbs.length) area.appendChild(this.crumbSeparator(crumbs[crumbs.length - 1], true));
    this.updateTabColor(listing);
  }

  /** A separator that is also a button: the subfolders of the segment before it. */
  crumbSeparator(crumb, trailing = false) {
    const sep = document.createElement('button');
    sep.className = `crumb-sep${trailing ? ' trailing' : ''}`;
    sep.textContent = '›';
    sep.title = `Folders in ${crumb.name || '/'}`;
    sep.setAttribute('aria-haspopup', 'menu');
    sep.addEventListener('click', async (e) => {
      e.stopPropagation();
      const r = sep.getBoundingClientRect();
      this.app.openMenu(r.left - 6, r.bottom + 4, [{ label: 'Loading…', disabled: true }]);
      const items = await this.folderItems(crumb.rel, 0);
      this.app.openMenu(r.left - 6, r.bottom + 4, items);
    });
    return sep;
  }

  /**
   * Menu items for the folders in `rel`. Each opens its folder when clicked,
   * and shows its own folders when pointed at, down to a few levels.
   */
  async folderItems(rel, depth) {
    let out;
    try {
      out = await this.app.api(`/api/tree?path=${encodeURIComponent(rel)}`);
    } catch (e) {
      return [{ label: `Cannot read it: ${e.message}`, disabled: true }];
    }
    const kids = out.children || [];
    if (!kids.length) return [{ label: 'No folders in it', disabled: true }];
    const MAX = 60;
    const items = kids.slice(0, MAX).map((c) => ({
      label: c.name,
      icon: 'folder',
      dot: c.color || null,
      run: () => this.navigate(c.rel),
      submenu: depth < 5 && c.has_children !== false ? () => this.folderItems(c.rel, depth + 1) : null,
    }));
    if (kids.length > MAX) items.push({ label: `${kids.length - MAX} more — open ${placeName(rel, this.app.rootLabel)} to see them`, disabled: true, run: null });
    return items;
  }

  /** Right-click on a breadcrumb: go there, its history, its folders, pin it. */
  crumbMenu(e, crumb) {
    e.preventDefault();
    e.stopPropagation();
    const places = this.app.places;
    const pinned = places?.isPinned(crumb.rel);
    const visits = visitsUnder(places?.recent || [], crumb.rel);
    const showTimes = this.app.settings.show_visit_times !== false;
    this.app.openMenu(e.clientX, e.clientY, [
      { label: `Open ${crumb.name || this.app.rootLabel}`, icon: 'folderOpen', run: () => this.navigate(crumb.rel) },
      { label: 'Open in new tab', icon: 'plus', keys: 'Ctrl click', run: () => this.newTab(crumb.rel) },
      {
        label: 'History here',
        icon: 'clock',
        submenu: () =>
          visits.length
            ? visits.slice(0, 25).map((v) => ({
                label: v.rel === crumb.rel ? `${placeName(v.rel, this.app.rootLabel)} (this folder)` : v.rel.slice(crumb.rel === '/' ? 1 : crumb.rel.length + 1),
                hint: showTimes ? timeAgo(v.at) : '',
                icon: 'clock',
                run: () => this.navigate(v.rel),
              }))
            : [{ label: 'Nothing visited below it yet', disabled: true }],
      },
      { label: 'Folders in it', icon: 'tree', submenu: () => this.folderItems(crumb.rel, 0) },
      { separator: true },
      { label: pinned ? 'Unpin' : 'Pin to recent places', icon: 'pin', checked: pinned, run: () => places?.togglePin(crumb.rel) },
      { label: 'Copy path', icon: 'copy', run: () => this.app.copyText(crumb.rel) },
    ]);
  }

  updateTabColor(listing) {
    const tab = this.activeTab();
    if (!tab) return;
    const color = listing.inherited?.color || null;
    if (tab.color !== color) {
      tab.color = color;
      this.paintTabs();
    }
  }

  // ------------------------------------------------------------------- omni
  openOmnibar() {
    this.app.showPalette(this.el.toolbar.querySelector('.omni-input').value || '');
  }

  onOmniInput() {}

  onOmniKey(e) {
    if (e.key === 'Escape') {
      e.target.value = '';
      e.target.blur();
    }
  }

  setBusy(b) {
    this._busy = b;
    this.app.updateStatus();
  }

  updateStatusBusyInto() {}
}

// ------------------------------------------------------------------ helpers
export function escapeHtml(s) {
  return String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
}

export function tagChip(tag) {
  if (!tag) return '';
  const leaf = tag.path.split('/').pop();
  const depth = tag.path.split('/').length - 1;
  const prefix = depth ? `<span class="tl">${escapeHtml(tag.path.split('/').slice(0, -1).join('/'))}/</span>` : '';
  return `<span class="tagchip" style="--chip:${tag.color}" title="${escapeHtml(tag.path)}">${prefix}${escapeHtml(leaf)}</span>`;
}

export { LAYOUTS, KIND };
