// Matching names against what a person typed in the filter bar.
//
// One module for the page, the page's filter worker and the server's find
// worker, so that "this folder" and "with subfolders" cannot disagree about
// what matches. Pure: no DOM, no Node.
//
// A spec is { text, regex, caseSensitive }:
//   - plain text matches where the name contains it;
//   - a regular expression is JavaScript's, tested against the name alone.
//
// A regular expression can take very long on some names ("(a+)+$"), and a
// test that is running cannot be stopped from outside. So the page never runs
// one on its own thread: it goes to a worker that is replaced when it takes
// too long, and the server's search runs in a worker with a deadline too.

/** The longest pattern accepted. Names are short; patterns longer than this are mistakes. */
export const MAX_PATTERN = 300;

/**
 * Quick-insert entries for the filter bar's menu. `insert` is put at the
 * cursor; `regex` says whether choosing it turns regular expressions on.
 */
export const PRESETS = [
  { label: 'Digits', insert: '\\d+', regex: true, hint: '123' },
  { label: 'One digit', insert: '\\d', regex: true, hint: '7' },
  { label: 'Letters', insert: '[A-Za-z]+', regex: true, hint: 'abc' },
  { label: 'Any characters', insert: '.*', regex: true, hint: 'anything' },
  { label: 'Starts with', insert: '^', regex: true, hint: '^report' },
  { label: 'Ends with', insert: '$', regex: true, hint: 'draft$' },
  { label: 'Extension', insert: '\\.(md|txt)$', regex: true, hint: '.md or .txt' },
  { label: 'Images', insert: '\\.(png|jpe?g|gif|webp|svg)$', regex: true, hint: '.png .jpg …' },
  { label: 'Date (2026-11-24)', insert: '\\d{4}-\\d{2}-\\d{2}', regex: true, hint: 'YYYY-MM-DD' },
  { label: 'Whole word', insert: '\\b\\b', regex: true, hint: 'put the word between', cursorBack: 2 },
  { label: 'Either of two', insert: '(one|two)', regex: true, hint: 'one or two' },
  { label: 'No extension', insert: '^[^.]+$', regex: true, hint: 'README, Makefile' },
];

/** Normalise whatever was stored or sent into a spec. */
export function toSpec(value) {
  if (typeof value === 'string') return { text: value, regex: false, caseSensitive: false };
  const v = value || {};
  return { text: String(v.text ?? ''), regex: !!v.regex, caseSensitive: !!v.caseSensitive };
}

/** A short string that is the same for the same spec: what a cached result is for. */
export function specKey(spec) {
  const s = toSpec(spec);
  return `${s.regex ? 'r' : 'p'}${s.caseSensitive ? 'C' : 'c'}:${s.text}`;
}

/** True when a spec filters nothing. */
export function isEmptySpec(spec) {
  return !toSpec(spec).text;
}

/**
 * Check a spec without running it on anything.
 * @returns {{ ok: true } | { ok: false, error: string, at?: number }}
 */
export function validateSpec(spec) {
  const s = toSpec(spec);
  if (s.text.length > MAX_PATTERN) return { ok: false, error: `longer than ${MAX_PATTERN} characters` };
  if (!s.regex) return { ok: true };
  try {
    new RegExp(s.text, s.caseSensitive ? '' : 'i');
    return { ok: true };
  } catch (e) {
    return { ok: false, error: plainRegexError(e, s.text) };
  }
}

// The engine's own message names the pattern again and says "Invalid regular
// expression"; what a person needs is the part after the last colon.
function plainRegexError(e, text) {
  const msg = String(e?.message || e);
  const tail = msg.split(': ').pop();
  return tail && tail !== msg ? tail.charAt(0).toUpperCase() + tail.slice(1) : msg.replace(`/${text}/`, '').trim();
}

/**
 * A function that tests one name, or null when the spec is empty.
 * Throws on a pattern that does not compile: validate first.
 */
export function compileSpec(spec) {
  const s = toSpec(spec);
  if (!s.text) return null;
  if (s.regex) {
    const rx = new RegExp(s.text, s.caseSensitive ? '' : 'i');
    return (name) => rx.test(name);
  }
  if (s.caseSensitive) return (name) => name.includes(s.text);
  const q = s.text.toLowerCase();
  return (name) => name.toLowerCase().includes(q);
}

/** The indices in `order` whose name matches. `names[i]` is entry i's name. */
export function matchOrder(names, order, spec) {
  const test = compileSpec(spec);
  if (!test) return order;
  const out = [];
  for (let k = 0; k < order.length; k++) {
    const i = order[k];
    if (test(names[i])) out.push(i);
  }
  return Uint32Array.from(out);
}

/** Put `insert` into `value` at the selection [start, end). Returns the new value and caret. */
export function insertAt(value, start, end, insert, cursorBack = 0) {
  const v = String(value ?? '');
  const a = Math.max(0, Math.min(start ?? v.length, v.length));
  const b = Math.max(a, Math.min(end ?? a, v.length));
  const next = v.slice(0, a) + insert + v.slice(b);
  return { value: next, caret: a + insert.length - cursorBack };
}
