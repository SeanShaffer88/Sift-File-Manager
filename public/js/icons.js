// Icons: inline SVG, 17px grid, 1.5px strokes. Inline (not a sprite fetch)
// because they are needed on the first paint of the first row.
const P = (d, extra = '') =>
  `<svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" ${extra}>${d}</svg>`;

export const icons = {
  folder: P('<path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4.2l1.8 2.2h8.9A1.5 1.5 0 0 1 21 9.7v8.3a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18Z"/>'),
  folderOpen: P('<path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4.2l1.8 2.2h8.9A1.5 1.5 0 0 1 21 9.7v1.3"/><path d="M3 18.5 5.2 11h16.1l-2.2 7.5a1.5 1.5 0 0 1-1.4 1H3Z"/>'),
  file: P('<path d="M14 3H7a1.5 1.5 0 0 0-1.5 1.5v15A1.5 1.5 0 0 0 7 21h10a1.5 1.5 0 0 0 1.5-1.5V7.5Z"/><path d="M14 3v4.5h4.5"/>'),
  code: P('<path d="M14 3H7a1.5 1.5 0 0 0-1.5 1.5v15A1.5 1.5 0 0 0 7 21h10a1.5 1.5 0 0 0 1.5-1.5V7.5Z"/><path d="M14 3v4.5h4.5"/><path d="m10 12-1.5 2L10 16M14 12l1.5 2L14 16"/>'),
  doc: P('<path d="M14 3H7a1.5 1.5 0 0 0-1.5 1.5v15A1.5 1.5 0 0 0 7 21h10a1.5 1.5 0 0 0 1.5-1.5V7.5Z"/><path d="M14 3v4.5h4.5"/><path d="M9 12h6M9 15h6M9 18h4"/>'),
  rich: P('<path d="M14 3H7a1.5 1.5 0 0 0-1.5 1.5v15A1.5 1.5 0 0 0 7 21h10a1.5 1.5 0 0 0 1.5-1.5V7.5Z"/><path d="M14 3v4.5h4.5"/><path d="M9 13h3v3H9zM14 16h2"/>'),
  image: P('<rect x="4" y="5" width="16" height="14" rx="2"/><circle cx="9" cy="10" r="1.4"/><path d="m5 17 4.2-4.3 3 2.8 3-3.4L20 17"/>'),
  archive: P('<rect x="4" y="4" width="16" height="16" rx="2"/><path d="M11 4v16M13 4v3M13 9v2M13 13v2"/>'),
  search: P('<circle cx="11" cy="11" r="6.2"/><path d="m16 16 4 4"/>'),
  filter: P('<path d="M4 6h16M7 12h10M10 18h4"/>'),
  tag: P('<path d="M3.8 13.2V5.4A1.6 1.6 0 0 1 5.4 3.8h7.8L21 11.6 13.4 19.2Z"/><circle cx="8" cy="8" r="1.3"/>'),
  palette: P('<path d="M12 3a9 9 0 1 0 0 18c1.7 0 2-1.2 1.2-2.1-.9-1 .1-2.4 1.4-2.4H18a3 3 0 0 0 3-3A9 9 0 0 0 12 3Z"/><circle cx="8" cy="10" r="1.2"/><circle cx="12" cy="7.5" r="1.2"/><circle cx="16" cy="10" r="1.2"/>'),
  columns: P('<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16M15 4v16"/>'),
  list: P('<path d="M4 6h16M4 12h16M4 18h16"/>'),
  panes: P('<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M12 4v16"/>'),
  tree: P('<rect x="3" y="4" width="6" height="5" rx="1"/><rect x="3" y="15" width="6" height="5" rx="1"/><rect x="14" y="9" width="7" height="6" rx="1"/><path d="M9 6.5h2.5v5H14M9 17.5h2.5v-3"/>'),
  gear: P('<circle cx="12" cy="12" r="3.1"/><path d="M19.4 14.5a1.6 1.6 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.6 1.6 0 0 0-1.8-.3 1.6 1.6 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.6 1.6 0 0 0-1-1.5 1.6 1.6 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.6 1.6 0 0 0 .3-1.8 1.6 1.6 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.6 1.6 0 0 0 1.5-1 1.6 1.6 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.6 1.6 0 0 0 1.8.3H9a1.6 1.6 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.6 1.6 0 0 0 1 1.5 1.6 1.6 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.6 1.6 0 0 0-.3 1.8V9a1.6 1.6 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.6 1.6 0 0 0-1.5 1Z"/>'),
  queue: P('<rect x="3" y="5" width="18" height="4" rx="1.4"/><rect x="3" y="13" width="18" height="4" rx="1.4"/><path d="M7 19h6"/>'),
  undo: P('<path d="M4 9h9.5a5.5 5.5 0 1 1 0 11H7"/><path d="m4 9 4-4M4 9l4 4"/>'),
  plus: P('<path d="M12 5v14M5 12h14"/>'),
  x: P('<path d="M6 6l12 12M18 6 6 18"/>'),
  chevronRight: P('<path d="m9 5 7 7-7 7"/>'),
  chevronDown: P('<path d="m5 9 7 7 7-7"/>'),
  chevronUp: P('<path d="m5 15 7-7 7 7"/>'),
  arrowLeft: P('<path d="M20 12H5"/><path d="m11 6-6 6 6 6"/>'),
  arrowRight: P('<path d="M4 12h15"/><path d="m13 6 6 6-6 6"/>'),
  refresh: P('<path d="M20 11a8 8 0 1 0-2.3 6.3"/><path d="M20 5v6h-6"/>'),
  lock: P('<rect x="5" y="10" width="14" height="10" rx="2"/><path d="M8.5 10V7.5a3.5 3.5 0 0 1 7 0V10"/>'),
  pin: P('<path d="M12 3v6M8 9h8l-1.5 4.5L12 21l-2.5-7.5Z"/>'),
  trash: P('<path d="M4 7h16M9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"/><path d="M6 7v12.5A1.5 1.5 0 0 0 7.5 21h9a1.5 1.5 0 0 0 1.5-1.5V7"/><path d="M10 11v6M14 11v6"/>'),
  copy: P('<rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>'),
  move: P('<path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4.2l1.8 2.2H18A1.5 1.5 0 0 1 19.5 9.7v8.3A1.5 1.5 0 0 1 18 19.5H4.5A1.5 1.5 0 0 1 3 18Z"/><path d="M8 13.5h7m-2.5-2.5 2.5 2.5-2.5 2.5"/>'),
  pencil: P('<path d="M4 20h4L20 8a2.1 2.1 0 0 0-3-3L5 17Z"/><path d="M14.5 6.5 17.5 9.5"/>'),
  check: P('<path d="m5 13 4.5 4.5L19 7"/>'),
  alert: P('<path d="M12 4 3 20h18Z"/><path d="M12 10v4M12 17h.01"/>'),
  info: P('<circle cx="12" cy="12" r="8.5"/><path d="M12 11v5M12 8h.01"/>'),
  sparkle: P('<path d="M12 3l1.6 4.6L18 9.2l-4.4 1.6L12 15.4l-1.6-4.6L6 9.2l4.4-1.6Z"/><path d="M18.5 15.5l.8 2.2 2.2.8-2.2.8-.8 2.2-.8-2.2-2.2-.8 2.2-.8Z"/>'),
  shield: P('<path d="M12 3 5 6v5.5c0 4.4 3 7.9 7 9.5 4-1.6 7-5.1 7-9.5V6Z"/><path d="m9 12 2 2 4-4"/>'),
  db: P('<ellipse cx="12" cy="6" rx="7.5" ry="3"/><path d="M4.5 6v6c0 1.7 3.4 3 7.5 3s7.5-1.3 7.5-3V6"/><path d="M4.5 12v6c0 1.7 3.4 3 7.5 3s7.5-1.3 7.5-3v-6"/>'),
  cpu: P('<rect x="6" y="6" width="12" height="12" rx="2"/><path d="M9 3v3M15 3v3M9 18v3M15 18v3M3 9h3M3 15h3M18 9h3M18 15h3"/>'),
  clock: P('<circle cx="12" cy="12" r="8.5"/><path d="M12 8v4.5l3 1.8"/>'),
  eye: P('<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12Z"/><circle cx="12" cy="12" r="2.6"/>'),
  home: P('<path d="M4 11 12 4l8 7v8.5a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 19.5Z"/>'),
  sortAsc: P('<path d="M12 19V5m-5 5 5-5 5 5"/>'),
  sortDesc: P('<path d="M12 5v14m5-5-5 5-5-5"/>'),
};

const EXT_ICON = {
  code: 'code',
  doc: 'doc',
  rich: 'rich',
  image: 'image',
  archive: 'archive',
  file: 'file',
  other: 'file',
};

export function iconFor(row) {
  if (row.dir) return icons.folder;
  return icons[EXT_ICON[['file', 'dir', 'code', 'doc', 'rich', 'image', 'archive', 'other'][row.kind]] || 'file'];
}

export function icon(name) {
  return icons[name] || icons.file;
}
