// Places a person goes back to: the folders visited lately, and the ones
// pinned. Kept in Sift's settings (recent_folders, pinned_paths), so they are
// the same in every browser on this machine, and pure here so they can be
// tested without a page.
//
// Paths are Sift's root-relative ones ("/Clients/Acme").

/** How many recent folders are kept. */
export const MAX_RECENT = 40;
/** How many folders can be pinned. */
export const MAX_PINS = 30;

/** A clean list of recent visits: newest first, one per folder. */
export function normaliseRecent(list) {
  const seen = new Set();
  const out = [];
  for (const v of Array.isArray(list) ? list : []) {
    const rel = typeof v?.rel === 'string' ? v.rel : null;
    const at = Number(v?.at);
    if (!rel || !rel.startsWith('/') || !Number.isFinite(at) || seen.has(rel)) continue;
    seen.add(rel);
    out.push({ rel, at });
  }
  return out.sort((a, b) => b.at - a.at).slice(0, MAX_RECENT);
}

/** The list after a visit to `rel` at `at`: it moves to the top, once. */
export function recordVisit(list, rel, at) {
  const rest = normaliseRecent(list).filter((v) => v.rel !== rel);
  return normaliseRecent([{ rel, at }, ...rest]);
}

/** Visits at or below `rel`, newest first: the history of one branch of the tree. */
export function visitsUnder(list, rel) {
  const base = rel === '/' ? '/' : `${rel}/`;
  return normaliseRecent(list).filter((v) => v.rel === rel || rel === '/' || v.rel.startsWith(base));
}

/** A clean list of pins, in the order they were pinned. */
export function normalisePins(list) {
  const out = [];
  for (const p of Array.isArray(list) ? list : []) {
    if (typeof p === 'string' && p.startsWith('/') && !out.includes(p)) out.push(p);
  }
  return out.slice(0, MAX_PINS);
}

/** Pin `rel`, or unpin it when it is pinned. */
export function togglePin(list, rel) {
  const pins = normalisePins(list);
  return pins.includes(rel) ? pins.filter((p) => p !== rel) : normalisePins([...pins, rel]);
}

/** "just now", "5 min ago", "3 h ago", "yesterday", "4 days ago", or a date. */
export function timeAgo(at, now = Date.now()) {
  const s = Math.max(0, Math.round((now - at) / 1000));
  if (s < 45) return 'just now';
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min ago`;
  const h = Math.round(m / 60);
  if (h < 24) return `${h} h ago`;
  const d = Math.round(h / 24);
  if (d === 1) return 'yesterday';
  if (d < 7) return `${d} days ago`;
  const date = new Date(at);
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`;
}

/** The last part of a root-relative path, or the root's own label. */
export function placeName(rel, rootLabel = 'Root') {
  if (!rel || rel === '/') return rootLabel;
  return rel.split('/').filter(Boolean).pop();
}
