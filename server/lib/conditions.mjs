// Size and date conditions in the name filter, in plain words:
//
//   larger:10mb   smaller:500kb      size, in B, KB, MB, GB, TB (1024s)
//   newer:7d      older:1y           age: h, d, w, m (30 days), y (365 days)
//   after:2026-11-01  before:2026-12-01   a date, local midnight
//
// They mix with the name pattern ("invoice larger:1mb newer:30d"), and every
// condition must hold. What is not a condition is the name pattern, left as
// it was typed. A condition that does not read ("larger:lots") is said, and
// nothing is filtered by it.
//
// Pure: `now` is given, so the tests do not depend on the clock.

const UNITS = { b: 1, k: 1024, kb: 1024, m: 1024 ** 2, mb: 1024 ** 2, g: 1024 ** 3, gb: 1024 ** 3, t: 1024 ** 4, tb: 1024 ** 4 };
const AGES = { h: 3600e3, d: 86400e3, w: 7 * 86400e3, m: 30 * 86400e3, y: 365 * 86400e3 };
const WORDS = ['larger', 'smaller', 'newer', 'older', 'after', 'before'];
const TOKEN = new RegExp(`(?:^|\\s)(${WORDS.join('|')}):(\\S*)`, 'gi');

/** Bytes from "10mb", "1.5 g", "300". NaN when it does not read. */
export function parseSize(text) {
  const m = /^(\d+(?:\.\d+)?)\s*([a-z]*)$/i.exec(String(text).trim());
  if (!m) return NaN;
  const unit = m[2].toLowerCase() || 'b';
  return unit in UNITS ? Math.round(Number(m[1]) * UNITS[unit]) : NaN;
}

/** Milliseconds from "7d", "12h", "2w", "3m", "1y". NaN when it does not read. */
export function parseAge(text) {
  const m = /^(\d+(?:\.\d+)?)\s*([hdwmy])$/i.exec(String(text).trim());
  return m ? Number(m[1]) * AGES[m[2].toLowerCase()] : NaN;
}

/** Local midnight of "2026-11-01" (or "2026-11", the 1st). NaN when it does not read. */
export function parseDay(text) {
  const m = /^(\d{4})-(\d{1,2})(?:-(\d{1,2}))?$/.exec(String(text).trim());
  if (!m) return NaN;
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3] || 1));
  return d.getMonth() === Number(m[2]) - 1 ? d.getTime() : NaN;
}

/**
 * Split a filter into its name pattern and its conditions.
 * @returns {{ name: string, conds: Array<{ kind, value, text }>, errors: string[], needsSize: boolean, needsTime: boolean }}
 */
export function parseConditions(query, { now = Date.now() } = {}) {
  const q = String(query ?? '');
  const conds = [];
  const errors = [];
  const name = q
    .replace(TOKEN, (whole, word, arg) => {
      const kind = word.toLowerCase();
      const text = `${kind}:${arg}`;
      let value = NaN;
      if (kind === 'larger' || kind === 'smaller') value = parseSize(arg);
      else if (kind === 'newer' || kind === 'older') value = now - parseAge(arg);
      else value = parseDay(arg);
      if (!arg || Number.isNaN(value)) {
        errors.push(
          kind === 'larger' || kind === 'smaller'
            ? `${text} is not a size: try ${kind}:10mb`
            : kind === 'newer' || kind === 'older'
              ? `${text} is not an age: try ${kind}:7d (h, d, w, m or y)`
              : `${text} is not a date: try ${kind}:2026-11-01`
        );
      } else conds.push({ kind, value, text });
      return ' ';
    })
    .replace(/\s+/g, ' ')
    .trim();
  return {
    name,
    conds,
    errors,
    needsSize: conds.some((c) => c.kind === 'larger' || c.kind === 'smaller'),
    needsTime: conds.some((c) => c.kind !== 'larger' && c.kind !== 'smaller'),
  };
}

/**
 * Whether an entry with `size` (bytes, or null for a folder) and `mtime`
 * (ms) meets every condition. A folder has no size, so a size condition
 * leaves folders out.
 */
export function meets(conds, { size, mtime }) {
  for (const c of conds) {
    switch (c.kind) {
      case 'larger':
        if (size == null || !(size > c.value)) return false;
        break;
      case 'smaller':
        if (size == null || !(size < c.value)) return false;
        break;
      case 'newer':
      case 'after':
        if (!(mtime >= c.value)) return false;
        break;
      case 'older':
      case 'before':
        if (!(mtime < c.value)) return false;
        break;
      default:
        return false;
    }
  }
  return true;
}

/** What the filter's help says, and what its menu inserts. */
export const CONDITION_SNIPPETS = [
  { label: 'Larger than 10 MB', pattern: ' larger:10mb', condition: true, hint: 'size: B, KB, MB, GB' },
  { label: 'Smaller than 100 KB', pattern: ' smaller:100kb', condition: true, hint: 'size: B, KB, MB, GB' },
  { label: 'Changed in the last 7 days', pattern: ' newer:7d', condition: true, hint: 'h, d, w, m or y' },
  { label: 'Not changed for a year', pattern: ' older:1y', condition: true, hint: 'h, d, w, m or y' },
  { label: 'Changed after a date', pattern: ' after:2026-01-01', condition: true, hint: 'YYYY-MM-DD' },
  { label: 'Changed before a date', pattern: ' before:2026-01-01', condition: true, hint: 'YYYY-MM-DD' },
];
