// Browser-grade tabs: closing one tab never closes the window.
export class Tabs {
  constructor(store) {
    this.store = store;
    this.items = [];
    this.activeId = null;
    this.seq = 0;
  }

  open(location, { activate = true, pinned = false } = {}) {
    const tab = {
      id: ++this.seq,
      location,
      history: [location],
      historyIndex: 0,
      layout: 'list',
      pinned,
      locked: false,
    };
    this.items.push(tab);
    if (activate) this.activate(tab.id);
    return tab;
  }

  close(id) {
    const i = this.items.findIndex((t) => t.id === id);
    if (i < 0) return { closed: false };
    if (this.items[i].locked && this.items.length > 1) return { closed: false, reason: 'locked' };
    this.items.splice(i, 1);
    if (this.activeId === id) {
      const next = this.items[Math.min(i, this.items.length - 1)];
      this.activeId = next ? next.id : null;
    }
    return { closed: true, remaining: this.items.length };
  }

  move(from, to) {
    const [tab] = this.items.splice(from, 1);
    this.items.splice(to, 0, tab);
  }

  activate(id) {
    this.activeId = id;
    return this.items.find((t) => t.id === id) || null;
  }
}
